//! Polled I²S1 transmit proof with the pad routes disconnected.
#![cfg(target_os = "none")]

const CRU: usize = 0x4018_0000;
const GRF: usize = 0x5001_0000;
const CLKSEL3: usize = CRU + 0x20;
const FRACDIV1: usize = CRU + 0x54;
const CLKGATE1: usize = CRU + 0x84;
const CLOCK_SELECT_MASK: u32 = 0x937f;
const CLOCK_GATE_MASK: u32 = 0xf;

const I2S1: usize = 0x4003_0000;
const TXCR: usize = I2S1;
const CKR: usize = I2S1 + 0x08;
const FIFOLR: usize = I2S1 + 0x0c;
const DMACR: usize = I2S1 + 0x10;
const INTCR: usize = I2S1 + 0x14;
const INTSR: usize = I2S1 + 0x18;
const XFER: usize = I2S1 + 0x1c;
const CLR: usize = I2S1 + 0x20;
// The detailed register description and the stock DMA destination agree.
const TXDR: usize = I2S1 + 0x24;
const FIFO_WORDS: u32 = 32;
const TX_LEVEL: u32 = 0x3f;
const FIFO_LEVELS: u32 = (0x3f << 24) | TX_LEVEL;
const DMA_ENABLES: u32 = (1 << 24) | (1 << 8);
const IRQ_ENABLES: u32 = (3 << 16) | 3;
const TX_UNDERRUN: u32 = 1 << 1;
const CLEAR_TX_UNDERRUN: u32 = 1 << 2;

const SYST_CSR: usize = 0xe000_e010;
const SYST_RVR: usize = SYST_CSR + 4;
const SYST_CVR: usize = SYST_CSR + 8;
const SYST_PERIOD: u32 = 1 << 24;
const COUNTFLAG: u32 = 1 << 16;

const CONFIG_POLLS: u32 = 20_000;
const STREAM_POLLS: u32 = 65_536;
const TONE_FRAMES: usize = 480;
const TAIL_FRAMES: usize = 16;

// Round sin(2πn/48) × 2²⁴ to the nearest integer for signed 32-bit slots.
const SINE: [i32; 48] = [
    0, 2189866, 4342263, 6420363, 8388608, 10213322, 11863283, 13310260, 14529495, 15500126,
    16205546, 16633685, 16777216, 16633685, 16205546, 15500126, 14529495, 13310260, 11863283,
    10213322, 8388608, 6420363, 4342263, 2189866, 0, -2189866, -4342263, -6420363, -8388608,
    -10213322, -11863283, -13310260, -14529495, -15500126, -16205546, -16633685, -16777216,
    -16633685, -16205546, -15500126, -14529495, -13310260, -11863283, -10213322, -8388608,
    -6420363, -4342263, -2189866,
];

fn read(address: usize) -> u32 {
    // SAFETY: callers use aligned, documented MMIO addresses after the clock guard
    // for I²S1. Hello runs privileged with interrupts masked.
    unsafe { (address as *const u32).read_volatile() }
}

fn write(address: usize, value: u32) {
    // SAFETY: callers use aligned writable registers with documented masks.
    unsafe { (address as *mut u32).write_volatile(value) }
}

fn masked_write(address: usize, mask: u32, value: u32) {
    write(address, (mask << 16) | (value & mask));
}

fn clock_guard() -> bool {
    // HW 1.0.0 loader snapshot in docs/audio-hardware.md: 48 MHz core, 24 MHz APB.
    let mismatch = u32::from(read(CRU) as u16 ^ 0x4020)
        | u32::from(read(CRU + 4) as u16 ^ 0x9501)
        | (read(CRU + 8) ^ 1)
        | u32::from(read(CRU + 0x10) as u16 ^ 1)
        | u32::from(read(CRU + 0x14) as u16 ^ 0x0330)
        | u32::from(read(CRU + 0x18) as u16 ^ 0x0100)
        | u32::from(read(CRU + 0xa0) as u16)
        | u32::from(read(CRU + 0xc4) as u16)
        | (read(CRU + 0xc0) & (1 << 4));
    mismatch == 0
}

fn mux_guard() -> bool {
    let gpio1a = read(GRF + 0x20);
    let gpio0a = read(GRF);
    // Guard A and B independently. The TRM interface table and register
    // description disagree about IOMUX_CON bit 13.
    gpio1a & 0xff == 0 && (gpio1a >> 8) & 3 != 1 && (0..5).all(|pin| (gpio0a >> (pin * 2)) & 3 != 2)
}

fn idle() -> bool {
    let busy = (read(XFER) & 7)
        | (read(CLR) & 3)
        | (read(FIFOLR) & FIFO_LEVELS)
        | (read(DMACR) & DMA_ENABLES)
        | (read(INTCR) & IRQ_ENABLES);
    busy == 0
}

fn clear_tx() -> bool {
    write(CLR, 1);
    let cleared = (0..CONFIG_POLLS).any(|_| read(CLR) & 3 == 0 && read(FIFOLR) & TX_LEVEL == 0);
    write(INTCR, CLEAR_TX_UNDERRUN);
    cleared && read(INTSR) & TX_UNDERRUN == 0
}

fn clocks_match(select: u32, fraction: u32, gates: u32) -> bool {
    let mismatch = ((read(CLKSEL3) & CLOCK_SELECT_MASK) ^ select)
        | (read(FRACDIV1) ^ fraction)
        | ((read(CLKGATE1) & CLOCK_GATE_MASK) ^ gates);
    mismatch == 0
}

fn configure() -> bool {
    write(CKR, 0x0003_3f3f);
    write(TXCR, 0x401f);
    let mismatch = (read(CKR) ^ 0x0003_3f3f) | (read(TXCR) ^ 0x401f);
    mismatch == 0 && clear_tx()
}

fn stereo(sample: i32) {
    write(TXDR, sample as u32);
    write(TXDR, sample as u32);
}

fn feed_and_drain() -> Result<u32, u8> {
    let mut frames = 0;
    for _ in 0..STREAM_POLLS {
        if read(INTSR) & TX_UNDERRUN != 0 {
            return Err(6);
        }

        let words = read(FIFOLR) & TX_LEVEL;
        if words > FIFO_WORDS {
            return Err(5);
        }
        if frames == TONE_FRAMES + TAIL_FRAMES {
            if words == 0 {
                if read(INTSR) & TX_UNDERRUN != 0 {
                    return Err(6);
                }
                let remaining = read(SYST_CVR);
                let wrapped = read(SYST_CSR) & COUNTFLAG != 0;
                if wrapped || remaining == 0 || remaining >= SYST_PERIOD {
                    return Err(7);
                }
                let ticks = SYST_PERIOD - remaining;
                return if (486_400..=537_600).contains(&ticks) {
                    Ok(ticks)
                } else {
                    Err(7)
                };
            }
        } else {
            if words == 0 {
                return Err(6);
            }
            if words <= FIFO_WORDS - 2 {
                let sample = if frames < TONE_FRAMES {
                    SINE[frames % SINE.len()]
                } else {
                    0
                };
                stereo(sample);
                frames += 1;
            }
        }
    }
    Err(5)
}

fn transfer() -> Result<u32, u8> {
    for _ in 0..FIFO_WORDS / 2 {
        stereo(0);
    }
    if !(0..CONFIG_POLLS).any(|_| read(FIFOLR) & TX_LEVEL == FIFO_WORDS) {
        return Err(4);
    }

    write(SYST_CSR, 0);
    write(SYST_RVR, SYST_PERIOD - 1);
    write(SYST_CVR, 0);
    write(SYST_CSR, 5);
    write(XFER, 1);
    let result = feed_and_drain();
    write(XFER, 0);
    write(SYST_CSR, 0);
    result
}

/// Returns the diagnostic status and the core-cycle count on success.
pub fn run() -> (u8, u32) {
    if !clock_guard() {
        return (1, 0);
    }
    if !mux_guard() {
        return (2, 0);
    }
    if !idle() {
        return (3, 0);
    }

    let select = read(CLKSEL3) & CLOCK_SELECT_MASK;
    let fraction = read(FRACDIV1);
    let gates = read(CLKGATE1) & CLOCK_GATE_MASK;

    // Run the internal clock and gate the separate pad MCLK branch.
    // 48 MHz / 1 × 32 / 125 = 12.288 MHz, then CKR divides by 4 × 64.
    masked_write(CLKGATE1, CLOCK_GATE_MASK, 4);
    write(FRACDIV1, 0x0020_007d);
    masked_write(CLKSEL3, CLOCK_SELECT_MASK, 0x0100);
    let clock_configured = clocks_match(0x0100, 0x0020_007d, 4);

    let mut result = Err(4);
    if clock_configured {
        if configure() {
            result = transfer();
        }
        let stopped = (0..CONFIG_POLLS).any(|_| read(XFER) & 7 == 0);
        if !stopped || !clear_tx() {
            result = Err(8);
        }
    }

    masked_write(CLKSEL3, CLOCK_SELECT_MASK, select);
    write(FRACDIV1, fraction);
    masked_write(CLKGATE1, CLOCK_GATE_MASK, gates);
    if !clocks_match(select, fraction, gates) {
        return (8, 0);
    }

    match result {
        Ok(ticks) => (0, ticks),
        Err(status) => (status, 0),
    }
}
