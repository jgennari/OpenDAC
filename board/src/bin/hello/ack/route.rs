//! Muted PCM on I²S1A during the codec status read.
#![cfg(target_os = "none")]

use echolab_board::registers::{GPIO_SWPORT_DDR_OFFSET, GPIO1_BASE};

const CRU: usize = 0x4018_0000;
const CLKSEL3: usize = CRU + 0x20;
const FRACDIV1: usize = CRU + 0x54;
const CLKGATE1: usize = CRU + 0x84;
const CLOCK_SELECT_MASK: u32 = 0x937f;
const CLOCK_GATE_MASK: u32 = 0xf;

const GPIO0A: usize = 0x5001_0000;
const GPIO1A: usize = 0x5001_0020;
const IOMUX_CON: usize = 0x5001_00bc;
const GPIO1_DDR: usize = (GPIO1_BASE + GPIO_SWPORT_DDR_OFFSET) as usize;
const TX_PAD_MASK: u32 = 0x00fc;
const TX_PAD_FUNCTIONS: u32 = 0x0054;

const I2S1: usize = 0x4003_0000;
const TXCR: usize = I2S1;
const CKR: usize = I2S1 + 0x08;
const FIFOLR: usize = I2S1 + 0x0c;
const DMACR: usize = I2S1 + 0x10;
const INTCR: usize = I2S1 + 0x14;
const INTSR: usize = I2S1 + 0x18;
const XFER: usize = I2S1 + 0x1c;
const CLR: usize = I2S1 + 0x20;
const TXDR: usize = I2S1 + 0x24;

const FIFO_WORDS: u32 = 32;
const TX_LEVEL: u32 = 0x3f;
const FIFO_LEVELS: u32 = (0x3f << 24) | TX_LEVEL;
const DMA_ENABLES: u32 = (1 << 24) | (1 << 8);
const IRQ_ENABLES: u32 = (3 << 16) | 3;
const TX_UNDERRUN: u32 = 1 << 1;
const CLEAR_TX_UNDERRUN: u32 = 1 << 2;
const POLLS: u32 = 20_000;

const CLOCK: u8 = 30;
const MUX: u8 = 31;
const BUSY: u8 = 32;
pub(super) const CONFIG: u8 = 33;
const STALL: u8 = 34;
const UNDERRUN: u8 = 35;
const RESTORE: u8 = 36;

fn read(address: usize) -> u32 {
    // SAFETY: callers use aligned MMIO registers. I²S1 reads follow the
    // loader clock guard, and Hello runs privileged with interrupts masked.
    unsafe { (address as *const u32).read_volatile() }
}

fn write(address: usize, value: u32) {
    // SAFETY: callers use aligned, writable MMIO registers with documented masks.
    unsafe { (address as *mut u32).write_volatile(value) }
}

fn masked_write(address: usize, mask: u32, value: u32) {
    write(address, (mask << 16) | (value & mask));
}

fn clock_guard() -> bool {
    let mismatch = u32::from(read(CRU) as u16 ^ 0x4020)
        | u32::from(read(CRU + 4) as u16 ^ 0x9501)
        | (read(CRU + 8) ^ 1)
        | u32::from(read(CRU + 0x10) as u16 ^ 1)
        | u32::from(read(CRU + 0x14) as u16 ^ 0x0330)
        | u32::from(read(CRU + 0x18) as u16 ^ 0x0100)
        | u32::from(read(CRU + 0xa0) as u16)
        // The menu may hold SDMMC0 in reset after card removal. That
        // bit is independent of the audio clocks and all other resets.
        | (u32::from(read(CRU + 0xc4) as u16) & if cfg!(feature="live-menu"){!2}else{u32::MAX})
        | (read(CRU + 0xc0) & (1 << 4));
    mismatch == 0
}

fn mux_guard() -> bool {
    let gpio1a = read(GPIO1A);
    let gpio0a = read(GPIO0A);
    let route = read(IOMUX_CON);
    let direction = read(GPIO1_DDR);

    gpio1a & 0xff == 0
        && (gpio1a >> 8) & 3 != 1
        && (0..5).all(|pin| (gpio0a >> (pin * 2)) & 3 != 2)
        && route & (1 << 13) == 0
        && direction & 0xf == 0
}

fn idle() -> bool {
    let busy = (read(XFER) & 7)
        | (read(CLR) & 3)
        | (read(FIFOLR) & FIFO_LEVELS)
        | (read(DMACR) & DMA_ENABLES)
        | (read(INTCR) & IRQ_ENABLES);
    busy == 0
}

struct Clocks {
    select: u32,
    fraction: u32,
    gates: u32,
}

impl Clocks {
    fn read() -> Self {
        Self {
            select: read(CLKSEL3) & CLOCK_SELECT_MASK,
            fraction: read(FRACDIV1),
            gates: read(CLKGATE1) & CLOCK_GATE_MASK,
        }
    }

    fn matches(&self) -> bool {
        let observed = Self::read();
        (observed.select ^ self.select)
            | (observed.fraction ^ self.fraction)
            | (observed.gates ^ self.gates)
            == 0
    }
}

fn level() -> u32 {
    read(FIFOLR) & TX_LEVEL
}

fn clear_tx() -> bool {
    write(CLR, 1);
    let cleared = (0..POLLS).any(|_| read(CLR) & 3 == 0 && level() == 0);
    write(INTCR, CLEAR_TX_UNDERRUN);
    let underrun = read(INTSR) & TX_UNDERRUN != 0;
    cleared && !underrun
}

fn zero_pair() {
    write(TXDR, 0);
    write(TXDR, 0);
}

fn active_level() -> Result<u32, u8> {
    let underrun = read(INTSR) & TX_UNDERRUN != 0;
    let words = level();
    if underrun || words == 0 {
        Err(UNDERRUN)
    } else if words > FIFO_WORDS {
        Err(STALL)
    } else {
        Ok(words)
    }
}

/// Call at every I²C delay in the active sample window and propagate errors.
pub(super) fn service() -> Result<(), u8> {
    let room = FIFO_WORDS - active_level()?;
    for _ in 0..(room / 2).min(4) {
        zero_pair();
    }
    Ok(())
}

/// One 1 kHz cycle at 48 kHz. Signed peak 2^20 in a 32-bit slot (~-66 dBFS).
#[cfg(any(
    not(feature = "live-stream"),
    all(feature = "live-tone", not(feature = "live-menu"))
))]
const SINE: [i32; 48] = [
    0, 136867, 271391, 401273, 524288, 638333, 741455, 831891, 908093, 968758, 1012847, 1039605,
    1048576, 1039605, 1012847, 968758, 908093, 831891, 741455, 638333, 524288, 401273, 271391,
    136867, 0, -136867, -271391, -401273, -524288, -638333, -741455, -831891, -908093, -968758,
    -1012847, -1039605, -1048576, -1039605, -1012847, -968758, -908093, -831891, -741455, -638333,
    -524288, -401273, -271391, -136867,
];

/// Scope only. 2 s at 48 kHz, with a 512-frame envelope at each
/// end. Peak 2^29 in a signed 32-bit slot. Flush a FIFO of zeros.
#[cfg(all(feature = "live-tone", not(feature = "live-menu")))]
pub(super) fn scope_burst() -> Result<(), u8> {
    const FRAMES: usize = 96_000;
    let mut n = 0usize;
    for _ in 0..800_000 {
        let room = FIFO_WORDS - active_level()?;
        for _ in 0..(room / 2).min(4) {
            let scale = n.min(FRAMES.saturating_sub(n)).min(512);
            let word = (SINE[n % SINE.len()] * scale as i32) as u32;
            write(TXDR, word);
            write(TXDR, word);
            n += 1;
        }
        super::target::delay();
        if n >= FRAMES + FIFO_WORDS as usize / 2 {
            return Ok(());
        }
    }
    Err(STALL)
}

/// Queue stereo slots at the guarded 48 kHz clock and drain with silence.
#[cfg(feature = "live-menu")]
pub(super) fn tool_burst(playback: &mut super::ToolPlayback<'_>) -> Result<(), u8> {
    let Some(generator) = playback.generator.as_mut() else {
        while !(playback.poll)(1) {
            super::target::delay();
        }
        return Ok(());
    };
    const STOP_FADE: u32 = 64;
    // Even full-scale PCM16 stays within the old scope path's 2^29 limit.
    const SLOT_SHIFT: u32 = 14;
    let mut end = playback.frames;
    let mut queued = 0;
    let mut next_poll = 1;
    let mut stalled = 0;
    let mut last = [0; 2];
    let mut fade = 0;
    loop {
        let room = FIFO_WORDS - active_level()?;
        let count = (room / 2).min(4).min(end + fade + FIFO_WORDS / 2 - queued);
        if count == 0 {
            stalled += 1;
            if stalled == POLLS {
                return Err(STALL);
            }
        } else {
            stalled = 0;
        }

        let mut samples = [[0; 2]; 4];
        let source = count.min(end - playback.sent);
        if source != 0 {
            generator.render(&mut samples[..source as usize]);
        }
        for (index, pair) in samples[..count as usize].iter().enumerate() {
            let slots = if index < source as usize {
                last = pair.map(|sample| i32::from(sample) << SLOT_SHIFT);
                playback.sent += 1;
                last
            } else if queued < end + fade {
                let gain = (end + fade - queued - 1) as i32;
                last.map(|slot| (slot >> 6) * gain)
            } else {
                [0; 2]
            };
            write(TXDR, slots[0] as u32);
            write(TXDR, slots[1] as u32);
            queued += 1;
        }
        if queued >= next_poll {
            // Refill the FIFO before servicing input, including during Stop.
            if (playback.poll)(playback.sent) && playback.sent < end {
                fade = (end - playback.sent).min(STOP_FADE);
                end = playback.sent;
            }
            next_poll = queued + 8;
        }
        // Preserve the service interval through the first remute transaction.
        super::target::delay();
        if queued >= end + fade + FIFO_WORDS / 2 {
            return Ok(());
        }
    }
}

/// Between status reads, queue ten cycles followed by a full FIFO of silence.
/// Bound the wait even if the serial clock stalls with a nonempty FIFO.
#[cfg(not(feature = "live-stream"))]
pub(super) fn muted_burst() -> Result<(), u8> {
    const FRAMES: usize = 10 * SINE.len();
    let mut frame = 0;
    for _ in 0..4096 {
        let room = FIFO_WORDS - active_level()?;
        for _ in 0..(room / 2).min(4) {
            let word = if frame < FRAMES {
                SINE[frame % SINE.len()] as u32
            } else {
                0
            };
            write(TXDR, word);
            write(TXDR, word);
            frame += 1;
        }
        super::target::delay();
        if frame >= FRAMES + FIFO_WORDS as usize / 2 {
            return Ok(());
        }
    }
    Err(STALL)
}

#[cfg(feature = "live-buffer64")]
fn buffered_tx(run: &mut dyn super::buffered::Feed) -> Result<(), u8> {
    for _ in 0..40_960 * 30 {
        let words = active_level()?;
        let done = run.service(words, &mut |[l, r]| {
            write(TXDR, l as u32);
            write(TXDR, r as u32);
        })?;
        super::target::delay();
        if done {
            return Ok(());
        }
    }
    Err(STALL)
}

/// Queue faded PCM and a full FIFO of silence between the status reads.
#[cfg(all(feature = "live-stream", not(feature = "live-menu")))]
pub(super) fn muted_burst(
    #[cfg(feature = "live-sustain")] mut poll: super::Poll<'_>,
) -> Result<(), u8> {
    use echolab::{SAMPLE_RATE, signal::Signal};
    use echolab_board::stream::{FADE_FRAMES, Pcm};
    #[cfg(feature = "live-buffer64")]
    if let Some(run) = poll.take() {
        return buffered_tx(run);
    }
    let periods = 1;
    #[cfg(feature = "live-sustain")]
    let periods = if poll.is_some() { 30 } else { periods };
    let frames = periods * SAMPLE_RATE / 10;
    #[cfg(all(feature = "live-sustain", not(feature = "live-buffer64")))]
    let mut frames = frames;
    #[cfg(all(feature = "live-sustain", not(feature = "live-buffer64")))]
    let mut next_poll = 1;

    let mut pcm = Pcm::new();
    if !pcm.start(Signal::Sine(1000)) {
        return Err(CONFIG);
    }
    let mut frame = 0;
    for _ in 0..40_960 * periods {
        let room = FIFO_WORDS - active_level()?;
        let total = frames + FIFO_WORDS / 2;
        for _ in 0..(room / 2).min(4).min(total - frame) {
            if frame == frames - FADE_FRAMES {
                pcm.stop();
            }
            let slots = if frame < frames {
                let samples = pcm.next_frame().ok_or(CONFIG)?;
                samples.map(|sample| (i32::from(sample) * 512) as u32)
            } else {
                [0; 2]
            };
            write(TXDR, slots[0]);
            write(TXDR, slots[1]);
            frame += 1;
        }
        #[cfg(all(feature = "live-sustain", not(feature = "live-buffer64")))]
        if let Some(poll) = poll.as_deref_mut() {
            let audio = frame.min(frames);
            if audio >= next_poll {
                // Poll after refilling the FIFO to leave room for USB service.
                if poll(audio) && audio < frames - FADE_FRAMES {
                    frames = audio + FADE_FRAMES;
                }
                next_poll = if audio < frames {
                    (audio + 8).min(frames)
                } else {
                    frames + 1
                };
            }
        }
        super::target::delay();
        if frame == frames + FIFO_WORDS / 2 {
            return Ok(());
        }
    }
    Err(STALL)
}

// Exactly the PCM proof emitted by Pcm for its 100 ms, 1 kHz startup
// window. Use the fixed waveform for this startup check.
#[cfg(feature = "live-menu")]
pub(super) fn muted_burst(_: super::Poll<'_>) -> Result<(), u8> {
    const HALF_CYCLE: [i16; 24] = [
        0, 421, 855, 1254, 1633, 2000, 2317, 2596, 2841, 3028, 3164, 3250, 3277, 3250, 3164, 3028,
        2841, 2596, 2317, 2000, 1633, 1254, 855, 421,
    ];
    const FRAMES: u32 = 4800;
    const TOTAL: u32 = FRAMES + FIFO_WORDS / 2;
    const FADE: i32 = 480;
    let mut frame = 0;
    for _ in 0..40_960 {
        let room = FIFO_WORDS - active_level()?;
        for _ in 0..(room / 2).min(4).min(TOTAL - frame) {
            let word = if frame < FRAMES {
                let phase = frame as usize % 48;
                let sample = i32::from(HALF_CYCLE[phase % 24]);
                let sample = if phase < 24 { sample } else { -sample };
                let fade_in = (frame as i32).min(FADE);
                let fade_out = ((FRAMES - 1 - frame) as i32).min(FADE);
                (((sample * fade_in / FADE) / 8) * fade_out / FADE * 512) as u32
            } else {
                0
            };
            write(TXDR, word);
            write(TXDR, word);
            frame += 1;
        }
        super::target::delay();
        if frame == TOTAL {
            return Ok(());
        }
    }
    Err(STALL)
}

fn configure_tx() -> bool {
    write(CKR, 0x0003_3f3f);
    write(TXCR, 0x401f);
    let mismatch = (read(CKR) ^ 0x0003_3f3f) | (read(TXCR) ^ 0x401f);
    if mismatch != 0 || !clear_tx() {
        return false;
    }
    for _ in 0..FIFO_WORDS / 2 {
        zero_pair();
    }
    (0..POLLS).any(|_| level() == FIFO_WORDS)
}

fn start_tx() -> Result<(), u8> {
    write(XFER, 1);
    for _ in 0..POLLS {
        if read(XFER) & 7 == 1 && active_level()? < FIFO_WORDS {
            return Ok(());
        }
    }
    Err(STALL)
}

fn run_sample(sample: impl FnOnce() -> Result<[u8; 4], u8>) -> Result<[u8; 4], u8> {
    let configured = configure_tx();
    let mut result = Err(CONFIG);
    if configured {
        masked_write(GPIO1A, TX_PAD_MASK, TX_PAD_FUNCTIONS);
        if read(GPIO1A) & TX_PAD_MASK == TX_PAD_FUNCTIONS {
            result = start_tx().and_then(|()| sample());
        }
    }

    write(XFER, 0);
    let mut pads_restored = true;
    if configured {
        // The mux guard established GPIO function zero on all three pads.
        masked_write(GPIO1A, TX_PAD_MASK, 0);
        pads_restored = read(GPIO1A) & TX_PAD_MASK == 0;
    }

    let stopped = (0..POLLS).any(|_| read(XFER) & 7 == 0);
    if !stopped {
        return Err(RESTORE);
    }
    // Check for a fault since the last I²C delay before clearing the evidence.
    let result = result.and_then(|bytes| active_level().map(|_| bytes));
    let cleared = clear_tx();
    if pads_restored && cleared {
        result
    } else {
        Err(RESTORE)
    }
}

/// Run the codec status sample with LRCK, SCLK and muted PCM on I²S1A.
pub(super) fn with_tx(sample: impl FnOnce() -> Result<[u8; 4], u8>) -> Result<[u8; 4], u8> {
    if !clock_guard() {
        return Err(CLOCK);
    }
    if !mux_guard() {
        return Err(MUX);
    }
    if !idle() {
        return Err(BUSY);
    }

    let saved = Clocks::read();
    // 48 MHz × 32 / 125 = 12.288 MHz internally. Gate the MCLK pad branch.
    let operating = Clocks {
        select: 0x0100,
        fraction: 0x0020_007d,
        gates: 4,
    };
    masked_write(CLKGATE1, CLOCK_GATE_MASK, operating.gates);
    write(FRACDIV1, operating.fraction);
    masked_write(CLKSEL3, CLOCK_SELECT_MASK, operating.select);

    let result = if operating.matches() {
        run_sample(sample)
    } else {
        Err(CONFIG)
    };
    masked_write(CLKSEL3, CLOCK_SELECT_MASK, saved.select);
    write(FRACDIV1, saved.fraction);
    masked_write(CLKGATE1, CLOCK_GATE_MASK, saved.gates);
    if saved.matches() {
        result
    } else {
        Err(RESTORE)
    }
}

#[cfg(feature = "live-menu")]
#[inline(never)]
pub fn feed_music(mut next: impl FnMut() -> [i16; 2]) -> Result<u32, u8> {
    let words = active_level()?;
    for _ in 0..(FIFO_WORDS - words) / 2 {
        let pair = next();
        for sample in pair {
            write(TXDR, (i32::from(sample) << 14) as u32);
        }
    }
    Ok(words)
}
