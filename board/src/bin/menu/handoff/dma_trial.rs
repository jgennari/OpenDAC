//! Bounded, disconnected-pad direct and finite LLP TX trials.
use core::cell::Cell;

use echolab::live::Report;
use echolab_board::{
    codec::native::{ClockError, Format},
    core_start,
    i2s::dma::{BLOCK_FRAMES, Buffers, Error, Playback, Rate, State},
    panel_bus::Registers,
};

#[path = "dma_trial/linked.rs"]
mod linked;

const CRU: u32 = 0x4018_0000;
const GRF: u32 = 0x5001_0000;
const I2S: u32 = 0x4003_0000;
const DMA: u32 = 0x6000_0000;
const FIFO: u32 = I2S + 0x0c;
const DMACR: u32 = I2S + 0x10;
const INTSR: u32 = I2S + 0x18;
const XFER: u32 = I2S + 0x1c;
const RAW_TFR: u32 = DMA + 0x2c0;
const RAW_BLOCK: u32 = DMA + 0x2c8;
const RAW_ERR: u32 = DMA + 0x2e0;
const CH_EN: u32 = DMA + 0x3a0;
const CH5: u32 = 1 << 5;
const CH5_SAR: u32 = DMA + 5 * 0x58;
const CH5_CFG: u32 = DMA + 5 * 0x58 + 0x40;
const CH5_LLP: u32 = DMA + 5 * 0x58 + 0x10;
const CH5_CTL_H: u32 = DMA + 5 * 0x58 + 0x1c;
const SYSTICK: u32 = 0xe000_e018;
const VTOR: u32 = 0xe000_ed08;
const MONITOR_VECTORS: u32 = 0x0305_0000;
const TICK_MASK: u32 = 0xff_ffff;
const CORE_HZ: u32 = 48_000_000;
const MAX_POLLS: usize = 65_536;
const TX_LIMIT: u32 = CORE_HZ / 50;
const HALT_LIMIT: u32 = CORE_HZ / 250;

// Dedicated within the 64 KiB monitor's idle scratch, after the stack and
// below the handoff state at 0x03007000 and CAL marker at 0x03007fe0.
const LOW: u32 = 0x0300_5000;
const POOL: u32 = LOW + 32;
const HIGH: u32 = POOL + size_of::<Buffers>() as u32;
const _: () = assert!(HIGH == 0x0300_6e20 && HIGH + 32 <= 0x0300_7000);
const CANARY: u32 = 0x5a3c_f081;

const IDLE: u32 = 1;
const REPEATED: u32 = 2;
const BLOCKED: u32 = 3;
const CAL_HANDOFF: u32 = 4;
const PADS: u32 = 5;
const BUSY: u32 = 6;
const ROUTE: u32 = 7;
const MEMORY: u32 = 8;
const LIMIT: u32 = 9;
const EVIDENCE: u32 = 10;
const BAD_GUARD: u32 = 1 << 31;
const BAD_PAYLOAD: u32 = 1 << 30;
const BAD_DESCRIPTOR: u32 = 1 << 29;
const BAD_MEMORY: u32 = BAD_GUARD | BAD_PAYLOAD | BAD_DESCRIPTOR;

#[derive(Clone, Copy, Default)]
struct ResultWords {
    status: u32,
    cleanup: u32,
    rate: u32,
    frames: u32,
    ticks: u32,
    prefill: u32,
    peak_fifo: u32,
    completions: u32,
    raw_error: u32,
    tx_status: u32,
    final_fifo: u32,
    final_enable: u32,
    flags: u32,
    detail: u32,
}

impl ResultWords {
    fn words(self) -> [u32; 14] {
        [
            self.status,
            self.cleanup,
            self.rate,
            self.frames,
            self.ticks,
            self.prefill,
            self.peak_fifo,
            self.completions,
            self.raw_error,
            self.tx_status,
            self.final_fifo,
            self.final_enable,
            self.flags,
            self.detail,
        ]
    }
}

pub(super) struct Trial {
    attempts: Cell<u8>,
    last: Cell<ResultWords>,
    last_linked: Cell<ResultWords>,
    snapshots: Snapshots,
}

#[derive(Default)]
struct Snapshots {
    deadline: Cell<[u32; 12]>,
    halt: Cell<[u32; 12]>,
}

impl Snapshots {
    #[inline(never)]
    fn capture(slot: &Cell<[u32; 12]>, rate: Rate) {
        // Bypass Port's evidence accounting. None of these reads acknowledge
        // events or consume FIFO data.
        slot.set([
            rate.hz(),
            read(RAW_TFR),
            read(RAW_BLOCK),
            read(RAW_ERR),
            read(CH_EN),
            read(CH5_CFG),
            read(CH5_LLP),
            read(CH5_SAR),
            read(CH5_CTL_H),
            read(XFER),
            read(DMACR),
            read(FIFO),
        ]);
    }

    #[inline(never)]
    fn reply(&self, request: &Report, selector: u8) -> Option<Report> {
        if request[4..8] != [0; 4] {
            return None;
        }
        let (magic, slot) = if selector == 0x44 {
            (b"TXLD", &self.deadline)
        } else {
            (b"TXLH", &self.halt)
        };
        let mut reply = [0; 64];
        reply[..4].copy_from_slice(&request[..4]);
        reply[1] = 0x96;
        reply[4..8].copy_from_slice(magic);
        for (dst, word) in reply[8..].chunks_exact_mut(4).zip(slot.get()) {
            dst.copy_from_slice(&word.to_le_bytes());
        }
        Some(reply)
    }
}

impl Trial {
    pub(super) fn new() -> Self {
        let idle = ResultWords {
            status: IDLE,
            ..ResultWords::default()
        };
        Self {
            attempts: Cell::new(0),
            last: Cell::new(idle),
            last_linked: Cell::new(idle),
            snapshots: Snapshots::default(),
        }
    }

    pub(super) fn attempted(&self) -> bool {
        self.attempts.get() != 0
    }

    pub(super) fn quarantined(&self) -> bool {
        [self.last.get(), self.last_linked.get()]
            .iter()
            .any(|result| result.cleanup >= 2 || result.detail & BAD_MEMORY != 0)
    }

    #[inline(never)]
    pub(super) fn reply(&self, request: &Report, blocked: bool) -> Option<Report> {
        if request[..2] != [1, 0x16] || request[9..].iter().any(|&byte| byte != 0) {
            return None;
        }
        let linked = match request[8] {
            0 => false,
            0x4c => true,
            selector @ (0x44 | 0x48) => return self.snapshots.reply(request, selector),
            _ => return None,
        };
        let last = if linked {
            &self.last_linked
        } else {
            &self.last
        };
        let hz = u32::from_le_bytes(request[4..8].try_into().ok()?);
        let result = if hz == 0 {
            last.get()
        } else {
            let format = Format::from_hz(hz)?;
            let (bit, rate) = match format {
                Format::Hz44100 | Format::Hz48000 => return None,
                Format::Hz88200 => (1, Rate::Hz88200),
                Format::Hz96000 => (2, Rate::Hz96000),
            };
            let bit = bit << if linked { 2 } else { 0 };
            let mut result = ResultWords {
                rate: hz,
                ..ResultWords::default()
            };
            if blocked {
                result.status = BLOCKED;
                result.cleanup = self.last.get().cleanup.max(self.last_linked.get().cleanup);
                result.detail =
                    (self.last.get().detail | self.last_linked.get().detail) & BAD_MEMORY;
            } else if self.attempts.get() & bit != 0 {
                result.status = REPEATED;
            } else {
                self.attempts.set(self.attempts.get() | bit);
                if linked {
                    self.snapshots.deadline.set([0; 12]);
                    self.snapshots.halt.set([0; 12]);
                }
                run(format, rate, linked, &mut result, &self.snapshots);
                last.set(result);
            }
            result
        };
        let mut reply = *request;
        reply[1] = 0x96;
        reply[4..8].copy_from_slice(if linked { b"TXL2" } else { b"TXD1" });
        for (dst, word) in reply[8..].chunks_exact_mut(4).zip(result.words()) {
            dst.copy_from_slice(&word.to_le_bytes());
        }
        Some(reply)
    }
}

fn read(address: u32) -> u32 {
    // SAFETY: callers use aligned, documented registers after clock checks,
    // or the reserved guard and buffer words after validating the RAM path.
    unsafe { (address as *const u32).read_volatile() }
}

fn write(address: u32, value: u32) {
    // SAFETY: callers use supported register masks and exclusive SRAM.
    unsafe { (address as *mut u32).write_volatile(value) }
}

fn ticks_since(start: u32) -> u32 {
    start.wrapping_sub(read(SYSTICK)) & TICK_MASK
}

#[derive(Default)]
struct Port {
    linked: bool,
    arms: u32,
    gap_ticks: u32,
    started_at: Option<u32>,
    emptied_at: Option<u32>,
    prefill: u32,
    peak: u32,
    completions: u32,
    errors: u32,
    interrupts: u32,
    terminal_status_pending: bool,
}

fn linked_terminal_witness() -> bool {
    if (read(CH_EN) & 0x3f) | read(CH5_LLP) != 0 {
        return false;
    }
    let config = read(CH5_CFG);
    match config & ((1 << 9) | (1 << 8)) {
        0 => {
            (read(XFER) & 7 == 1)
                & (read(RAW_BLOCK) & CH5 != 0)
                & (read(CH5_SAR) == linked::DESCRIPTORS)
                & (read(CH5_CTL_H) & 0xfff == (BLOCK_FRAMES * 2) as u32)
        }
        0x200 | 0x300 => true,
        _ => false,
    }
}

impl Registers for Port {
    #[inline(never)]
    fn read(&mut self, address: u32) -> u32 {
        let value = read(address);
        match address {
            FIFO => {
                let words = value & 0x3f;
                self.peak = self.peak.max(words);
                if self.completions == if self.linked { 1 } else { 2 }
                    && words == 0
                    && self.emptied_at.is_none()
                {
                    self.emptied_at = Some(read(SYSTICK));
                }
            }
            RAW_ERR => self.errors |= value,
            INTSR
                if self.started_at.is_some()
                    && (self.terminal_status_pending
                        || self.completions < if self.linked { 1 } else { 2 }) =>
            {
                self.interrupts |= value;
                self.terminal_status_pending = false;
            }
            _ => {}
        }
        value
    }

    fn write(&mut self, address: u32, value: u32) {
        let starting = address == XFER && value == 1 && self.started_at.is_none();
        if starting {
            self.prefill = self.read(FIFO) & 0x3f;
            self.started_at = Some(read(SYSTICK));
        }
        if address == CH_EN && value == (CH5 << 8) | CH5 {
            self.arms += 1;
        }
        // The controller clears events at submit, retirement, and cleanup.
        // Require all terminal conditions for the linked witness.
        if address == DMA + 0x338
            && value == CH5
            && read(RAW_TFR) & CH5 != 0
            && read(CH_EN) & CH5 == 0
            && read(RAW_ERR) & CH5 == 0
            && (!self.linked || linked_terminal_witness())
        {
            if self.linked {
                self.interrupts |= read(INTSR);
                self.terminal_status_pending = true;
            }
            self.completions += 1;
        }
        write(address, value);
        // Forced retirement may start the serializer with the source
        // suspended. Keep that path within its separate halt deadline.
        if starting && self.linked && read(XFER) & 7 == 1 && read(CH5_CFG) & (1 << 8) == 0 {
            self.gap_ticks = linked::foreground_gap();
        }
    }
}

fn pads_disconnected() -> bool {
    // Same two route guards as hello/txproof.rs. Handoff validation guards GRF.
    let gpio1a = read(GRF + 0x20);
    let gpio0a = read(GRF);
    gpio1a & 0xff == 0 && (gpio1a >> 8) & 3 != 1 && (0..5).all(|pin| (gpio0a >> (pin * 2)) & 3 != 2)
}

fn quiet() -> bool {
    // Guard each interface before touching its registers. Require the known
    // idle, masked Loader state across all six channels and I²S IRQs.
    read(CRU + 0x9c) & (1 << 13) == 0
        && read(CRU + 0xa0) & 4 == 0
        && read(CRU + 0xc0) & 16 == 0
        && read(CRU + 0xc4) & 1 == 0
        && (0..5).all(|event| read(RAW_TFR + 8 * event) | read(DMA + 0x310 + 8 * event) == 0)
        && (0..3).all(|bank| {
            let nvic = 0xe000_e100 + bank * 0x100;
            read(nvic) & (1 << 6) == 0 && read(nvic + 4) & 1 == 0
        })
        && read(DMA + 0x398) == 0
        && read(CH_EN) == 0
        && read(XFER) & 7 == 0
        && read(I2S + 0x20) & 3 == 0
        && read(FIFO) & 0x3f00_003f == 0
        && read(DMACR) & 0x0100_0100 == 0
        && read(I2S + 0x14) & ((3 << 16) | 3) == 0
        && read(INTSR) & 2 == 0
}

fn guards(low: u32, high: u32) -> impl Iterator<Item = u32> {
    (0..32)
        .step_by(4)
        .flat_map(move |offset| [low + offset, high + offset])
}

fn zeroed(pool: u32, high: u32) -> bool {
    (pool..high).step_by(4).all(|addr| read(addr) == 0)
}

fn expected_ticks(rate: u32, frames: usize) -> u32 {
    (frames as u64 * u64::from(CORE_HZ) / u64::from(rate)) as u32
}

#[inline(never)]
fn run(format: Format, rate: Rate, linked: bool, out: &mut ResultWords, snapshots: &Snapshots) {
    // SAFETY: the monitor is on Core A with interrupts masked, CRU accessible,
    // and neither the audio stack nor a Core B trial can run concurrently.
    let handoff = unsafe { core_start::capture_hardware() };
    if let Err(error) = handoff.validate() {
        out.status = CAL_HANDOFF;
        out.detail = super::refusal_code(error);
        return;
    }
    if !pads_disconnected() {
        out.status = PADS;
        return;
    }
    if (linked && read(VTOR) != MONITOR_VECTORS) || !quiet() {
        out.status = BUSY;
        return;
    }
    out.flags = 1;

    let (pool, high) = if linked {
        (linked::POOL, linked::HIGH)
    } else {
        (POOL, HIGH)
    };
    let guards = || guards(pool - 32, high);
    let guards_ok = || guards().all(|addr| read(addr) == CANARY ^ addr);
    for addr in guards() {
        write(addr, CANARY ^ addr);
    }
    // A zero fill cannot distinguish two addresses backed by the same word.
    // Test every TXL2 word before arming, then initialize DMA storage to zero.
    if linked {
        for addr in (pool..high).step_by(4) {
            write(addr, CANARY ^ addr);
        }
        if !(pool..high)
            .step_by(4)
            .all(|addr| read(addr) == CANARY ^ addr)
        {
            out.detail |= BAD_PAYLOAD;
        }
    }
    for addr in (pool..high).step_by(4) {
        write(addr, 0);
    }
    if !guards_ok() {
        out.detail |= BAD_GUARD;
    }
    if !zeroed(pool, high) {
        out.detail |= BAD_PAYLOAD;
    }
    if out.detail != 0 {
        out.status = MEMORY;
        return;
    }
    out.flags |= 2;
    let mut io = Port {
        linked,
        ..Port::default()
    };
    let saved = match format.configure_i2s(&mut io) {
        Ok(saved) => saved,
        Err(error) => {
            out.status = ROUTE;
            out.detail = error as u32;
            if error == ClockError::Restore {
                out.cleanup = 3;
            }
            return;
        }
    };
    let elapsed_start = read(SYSTICK);
    let mut prepared = 0;
    let (status, halted, frames) = if linked {
        linked::transfer(
            &mut io,
            rate,
            elapsed_start,
            &mut prepared,
            &mut out.detail,
            snapshots,
        )
    } else {
        transfer(&mut io, rate, elapsed_start)
    };
    out.status = status;
    if linked && status == 0 {
        out.detail = io.gap_ticks;
    }
    out.frames = frames;
    out.prefill = io.prefill;
    out.peak_fifo = io.peak;
    out.completions = io.completions;
    out.raw_error = io.errors | read(RAW_ERR);
    out.tx_status = io.interrupts | read(INTSR);
    out.final_fifo = read(FIFO);
    out.final_enable = read(CH_EN);
    if let (Some(start), Some(end)) = (io.started_at, io.emptied_at) {
        out.ticks = start.wrapping_sub(end) & TICK_MASK;
    }
    if !halted || !quiet() {
        if linked && halted {
            Snapshots::capture(&snapshots.halt, rate);
        }
        out.cleanup = 2;
        return;
    }
    if !guards_ok() {
        out.detail |= BAD_GUARD;
    }
    let payload_ok = if linked {
        linked::payload_ok(prepared)
    } else {
        zeroed(pool, high)
    };
    if !payload_ok {
        out.detail |= BAD_PAYLOAD;
    }
    if linked && io.arms != 0 && !linked::descriptors_ok() {
        out.detail |= BAD_DESCRIPTOR;
    }
    if out.detail & BAD_MEMORY == 0 {
        out.flags |= 4;
    } else if out.status == 0 {
        out.status = MEMORY;
    }
    if !pads_disconnected() || saved.restore(&mut io).is_err() {
        out.cleanup = 3;
        return;
    }
    out.cleanup = 1;
    let source = if linked {
        linked::SOURCE_FRAMES
    } else {
        BLOCK_FRAMES
    };
    let expected = expected_ticks(out.rate, source + BLOCK_FRAMES);
    if out.status == 0
        && (out.flags != 7
            || out.frames != source as u32
            || out.completions != if linked { 1 } else { 2 }
            || (linked && (io.arms != 1 || out.detail < linked::GAP_TICKS))
            || !(8..=32).contains(&out.prefill)
            || !(out.prefill..=32).contains(&out.peak_fifo)
            || out.raw_error != 0
            || out.tx_status & 2 != 0
            || out.ticks.abs_diff(expected) > expected / 20)
    {
        out.status = EVIDENCE;
    }
}

#[inline(never)]
fn transfer(io: &mut Port, rate: Rate, start: u32) -> (u32, bool, u32) {
    // SAFETY: the validated Loader handoff, idle checks and feature isolation
    // grant this trial exclusive use. The pool is private throughout the
    // firmware lifetime, including on failed abort. DMAC1 uses physical SRAM.
    let mut playback = match unsafe {
        Playback::attach(
            io,
            || ticks_since(start) / 48,
            rate,
            &mut *(POOL as *mut Buffers),
        )
    } {
        Ok(playback) => playback,
        Err(error) => return (dma_error(error), true, 0),
    };
    let _ = playback.start();
    // Playback::finish clocks the second pool block as its silent drain guard.
    playback.refill_slots(|block| {
        block.fill([0; 2]);
        BLOCK_FRAMES
    });
    playback.finish();
    let mut status = LIMIT;
    for _ in 0..MAX_POLLS {
        if ticks_since(start) >= TX_LIMIT {
            break;
        }
        if let Err(error) = playback.service() {
            status = dma_error(error);
            break;
        }
        if playback.state() == State::Stopped {
            status = 0;
            break;
        }
    }
    let frames = playback.counters().frames as u32;
    if status == 0 {
        return (status, true, frames);
    }
    let halt_start = read(SYSTICK);
    for _ in 0..MAX_POLLS {
        if ticks_since(halt_start) >= HALT_LIMIT {
            break;
        }
        match playback.abort() {
            Ok(true) => return (status, true, frames),
            Ok(false) => {}
            Err(_) => break,
        }
    }
    // Bypass Drop's extra MMIO after an unconfirmed halt, leaving the clocks
    // running and source reserved for controlled recovery.
    core::mem::forget(playback);
    (status, false, frames)
}

fn dma_error(error: Error) -> u32 {
    16 + error as u32
}
