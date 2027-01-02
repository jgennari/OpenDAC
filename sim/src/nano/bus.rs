//! Virtual Nano memory map and the peripherals used by the linked player.

use std::collections::BTreeMap;

use opendac::nano_layout::{
    CAL_RX_BASE, CATALOG_BYTES, HIGHRAM0_END, HIGHRAM0_START as HIGH_BASE, HIGHRAM1_END,
    RX_BASE as IMAGE_BASE, SYSRAM0_START, SYSRAM1_END as IMAGE_END,
};
use opendac::ui::Event;

use super::image::{
    COMPANION_BASE, COMPANION_END, HIGH_CATALOG_BASE, LEGACY_CATALOG_BASE, LEGACY_RETENTION_BASE,
};
use super::{Bus, audio::Audio, dma::Dmac, emmc, sd::Sd, usb::Controller as UsbController};

mod i2c;
mod input;
mod nvic;
mod panel;
pub(super) mod replay;
mod timer;

use input::Input;
use nvic::Nvic;
use panel::{LINES, Panel};
use timer::Timer;

pub(super) const RAM_BASE: u32 = SYSRAM0_START;
// The retail application uses the upper 64 KiB for startup state.
pub(super) const RETAIL_END: u32 = 0x030a_0000;
const RAM_BYTES: usize = (IMAGE_BASE - RAM_BASE) as usize;
const HIGH_BYTES: usize = (HIGHRAM1_END - HIGH_BASE) as usize;
const HIGH_ALIAS_BYTES: u32 = HIGHRAM0_END - HIGH_BASE;
const GPIO0: u32 = 0x4016_0000;
const GPIO0_DIR: u32 = GPIO0 + 4;
const GPIO0_INTEN: u32 = GPIO0 + 0x30;
const GPIO0_RAW: u32 = GPIO0 + 0x44;
const GPIO0_EOI: u32 = GPIO0 + 0x4c;
const GPIO0_INPUT: u32 = GPIO0 + 0x50;
const GPIO1: u32 = 0x4017_0000;
const GPIO1_DIR: u32 = GPIO1 + 4;
const GPIO1_INPUT: u32 = GPIO1 + 0x50;
const GPIO1_RAIL: u32 = 1 << 4;
const GPIO2_INPUT: u32 = 0x5003_0050;
const POWER_HOLD_MUX: u32 = 0x5001_0040;
const POWER_HOLD_MUX_MASK: u32 = 3 << 12;
const WDT_CONTROL: u32 = 0x4012_0000;
const WDT_EOI: u32 = WDT_CONTROL + 0x14;
const OLED_MUX: u32 = 0x5001_000c;
const CARD_DETECT: u32 = 1 << 11;
const ADC_DATA: u32 = 0x400d_0000;
const ADC_STATUS: u32 = ADC_DATA + 4;
const ADC_CTRL: u32 = ADC_DATA + 8;
const ADC_POWER: u32 = 1 << 3;
const ADC_START: u32 = 1 << 4;
const ADC_DONE: u32 = 1 << 6;
// Synthetic peripheral latency used to exercise busy and ready reads.
const ADC_CONVERSION_CYCLES: u64 = 32;
const CRU: u32 = 0x4018_0000;
const CRU_GATE0: u32 = CRU + 0x80;
const CRU_GATE8: u32 = CRU + 0xa0;
#[cfg(test)]
const WDT_GATE: u32 = 1 << 15;
const SDMMC_RESET: u32 = CRU + 0xc4;
const CRU_RESET3: u32 = CRU + 0xcc;
const CAL: u32 = 1 << 2;
const CAL_STATUS: u32 = 0x5001_00e4;
const CPU_ID: u32 = 0x5001_00fc;
const GRF_INTER: u32 = 0x5001_00c4;
const INITIAL_GRF_INTER: u32 = 0x4001;
const CAL_FAULT: u32 = 0xc;
const CYCLES_PER_INSTRUCTION: u64 = 2;
const CYCLES_PER_US: u64 = 48;
const CAL_TICKS_PER_PLAYBACK_INSTRUCTION: u32 = 4;
const DMA_EXCEPTION: u32 = 16 + nvic::DMAC1_IRQ;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Core {
    A,
    B,
}

impl Core {
    fn index(self) -> usize {
        match self {
            Self::A => 0,
            Self::B => 1,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct WatchSet {
    addrs: [u32; 8],
    len: u8,
    all_high: bool,
    all_sysram: bool,
    pub(super) dirty: bool,
}

impl WatchSet {
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    fn record(&mut self, addr: u32, size: u32) {
        if size == 0 {
            return;
        }
        let first = addr & !3;
        let last = addr.saturating_add(size - 1) & !3;
        let mut word = first;
        loop {
            self.insert_word(word);
            if word == last {
                break;
            }
            word = word.wrapping_add(4);
        }
    }

    fn insert_word(&mut self, word: u32) {
        for i in 0..usize::from(self.len) {
            if self.addrs[i] == word {
                return;
            }
        }
        if usize::from(self.len) < self.addrs.len() {
            self.addrs[usize::from(self.len)] = word;
            self.len += 1;
        } else if (HIGH_BASE..HIGH_BASE + HIGH_BYTES as u32).contains(&word) {
            self.all_high = true;
        } else {
            self.all_sysram = true;
        }
    }

    fn matches(&self, addr: u32, size: u32) -> bool {
        if size == 0 {
            return false;
        }
        if self.all_high && overlaps(addr, size, HIGH_BASE, HIGH_BYTES as u32) {
            return true;
        }
        if self.all_sysram && overlaps(addr, size, RAM_BASE, IMAGE_BASE - RAM_BASE) {
            return true;
        }
        let first = addr & !3;
        let last = addr.saturating_add(size - 1) & !3;
        let mut word = first;
        loop {
            for i in 0..usize::from(self.len) {
                if self.addrs[i] == word {
                    return true;
                }
            }
            if word == last {
                return false;
            }
            word = word.wrapping_add(4);
        }
    }
}

pub struct Board {
    retail: bool,
    cal_nvic: Nvic,
    cal_vtor: u32,
    rx: Vec<u8>,
    high: Vec<u8>,
    core: Core,
    ram: Vec<u8>,
    cal_module_size: Option<usize>,
    has_extension: bool,
    registers: BTreeMap<u32, u32>,
    panel: Panel,
    input: Input,
    timer: Timer,
    cal_timer: Timer,
    cal_status: u32,
    cal_reset: bool,
    pub(super) cal_reset_pending: bool,
    cal_gated: bool,
    cal_rate: u32,
    pub(super) fast_forward_limit: u32,
    pub(super) cal_watch_tracking: bool,
    pub(super) cal_track_watch: WatchSet,
    pub(super) cal_sleep_active: bool,
    pub(super) cal_sleep_watch: WatchSet,
    pub(super) cal_write_seq: u64,
    pub(super) cal_high_write_seq: u64,
    pub(super) core_a_side_effect: bool,
    pub(super) core_a_last_cvr_cycle: u64,
    pub(super) core_a_idle_clock_streak: u32,
    pub(super) core_a_last_div48_cycle: u64,
    exclusives: [Option<(u32, u32)>; 2],
    cycles: u64,
    pending_cycles: u32,
    next_flush_cycles: u32,
    adc_control: u32,
    adc_sample: u16,
    adc_pending: Option<(u64, u16)>,
    pub(super) b_valid: bool,
    pub(super) gpio23: bool,
    battery_adc: Option<u16>,
    card_present: bool,
    nvic: Nvic,
    dmac: Dmac,
    dma_starts: u64,
    stuck_at: Option<(u64, u64)>,
    pub(super) replay: Option<replay::Replay>,
    pub(super) sd: Sd,
    pub(super) slot_only: bool,
    pub(super) emmc: Option<Box<emmc::Controller>>,
    pub(super) audio: Audio,
    usb: UsbController,
}

impl Board {
    // Keep SYSRAM contiguous so that DMA sees the same upper buffers as the CPUs.
    pub(super) fn load_retail<'a>(
        &mut self,
        ram: impl IntoIterator<Item = (u32, &'a [u8])>,
    ) -> Result<(), String> {
        self.retail = true;
        self.input.retail = true;
        self.ram.append(&mut self.rx);
        self.ram.resize((RETAIL_END - RAM_BASE) as usize, 0);
        for (addr, bytes) in ram {
            let i = addr.checked_sub(RAM_BASE).ok_or("bad address")? as usize;
            self.ram
                .get_mut(i..i + bytes.len())
                .ok_or("bad data")?
                .copy_from_slice(bytes);
        }
        Ok(())
    }

    pub fn new(rx: &[u8]) -> Self {
        let mut board = Self {
            retail: false,
            cal_nvic: Nvic::default(),
            cal_vtor: 0,
            rx: rx.to_vec(),
            high: vec![0; HIGH_BYTES],
            core: Core::A,
            ram: vec![0; RAM_BYTES],
            cal_module_size: None,
            has_extension: false,
            registers: BTreeMap::from([
                (OLED_MUX, 0x000f),
                (POWER_HOLD_MUX, 0),
                // Inherit an idle watchdog. MMIO stores register values only.
                (WDT_CONTROL, 0),
                (CRU_GATE8, 0),
                (CRU, 0x4020),
                (CRU + 0x0004, 0x9501),
                (CRU + 0x0008, 1),
                (CRU + 0x0010, 1),
                (CRU + 0x0014, 0x0330),
                (CRU + 0x0018, 0x0100),
                (CRU + 0x0020, 0x0202),
                (CRU + 0x0054, 0x0003_000d),
                (CRU + 0x0080, CAL),
                (CRU + 0x0084, 0),
                (SDMMC_RESET, 1 << 1),
                (CRU + 0x00cc, CAL),
                (GRF_INTER, INITIAL_GRF_INTER),
                (0xe000_ed14, 1 << 9),
                (0x6008_0804, 1 << 1),
            ]),
            panel: Panel::default(),
            input: Input::default(),
            timer: Timer::default(),
            cal_timer: Timer::default(),
            cal_status: 0,
            cal_reset: true,
            cal_reset_pending: false,
            cal_gated: true,
            cal_rate: 1,
            fast_forward_limit: 0,
            cal_watch_tracking: false,
            cal_track_watch: WatchSet::default(),
            cal_sleep_active: false,
            cal_sleep_watch: WatchSet::default(),
            cal_write_seq: 0,
            cal_high_write_seq: 0,
            core_a_side_effect: true,
            core_a_last_cvr_cycle: 0,
            core_a_idle_clock_streak: 0,
            core_a_last_div48_cycle: 0,
            exclusives: [None; 2],
            cycles: 0,
            pending_cycles: 0,
            next_flush_cycles: 1,
            adc_control: 0,
            adc_sample: 0,
            adc_pending: None,
            b_valid: false,
            gpio23: false,
            battery_adc: Some(800),
            card_present: false,
            nvic: Nvic::default(),
            dmac: Dmac::default(),
            dma_starts: 0,
            stuck_at: None,
            replay: None,
            sd: Sd::default(),
            emmc: None,
            slot_only: false,
            audio: Audio::default(),
            usb: UsbController::default(),
        };
        board.audio.set_rail(false);
        board
    }

    pub(super) fn power_hold_output(&self) -> Option<bool> {
        if self.register(POWER_HOLD_MUX) & POWER_HOLD_MUX_MASK != 0 {
            return None;
        }
        self.audio.power_hold_output()
    }

    pub(super) fn usb(&mut self) -> &mut UsbController {
        &mut self.usb
    }

    pub fn inject_stuck_dma(&mut self) {
        let Board { dmac, audio, .. } = self;
        dmac.arm_stuck(audio);
    }

    pub fn set_oled_acknowledge(&mut self, enabled: bool) {
        self.panel.set_ack(enabled);
    }

    pub fn cycles(&self) -> u64 {
        self.cycles + u64::from(self.pending_cycles)
    }

    pub(super) fn set_core(&mut self, core: Core) {
        self.core = core;
    }

    /// Accumulate Core A cycles and flush only at slot/event boundaries or
    /// before MMIO accesses, keeping peripheral timing exact with far less overhead.
    #[inline(always)]
    pub(super) fn advance_core_a(&mut self, cycles: u32) {
        self.pending_cycles = self.pending_cycles.saturating_add(cycles);
        if self.pending_cycles >= self.next_flush_cycles {
            self.flush_cycles();
        }
    }

    #[inline(always)]
    pub(super) fn flush_cycles(&mut self) {
        let pending = core::mem::take(&mut self.pending_cycles);
        if pending != 0 {
            self.advance_cycles(u64::from(pending));
        }
        self.next_flush_cycles = if self.replay.is_some()
            || self.dmac.active() && self.audio.tx_running() && self.dmac.needs_service()
        {
            1
        } else {
            self.audio.until_slot().clamp(1, 256)
        };
    }

    #[inline(always)]
    pub(super) fn until_slot(&self) -> u32 {
        self.audio
            .until_slot()
            .saturating_sub(self.pending_cycles)
            .max(1)
    }

    fn advance_cycles(&mut self, cycles: u64) {
        self.cycles += cycles;
        // Timer 0 samples the wheel at 24 MHz on the 48 MHz virtual time base.
        if self.retail && self.register(0x400e0010) & 5 == 5 {
            let period = u64::from(self.register(0x400e0000)).max(1) * 2;
            if self.cycles % period < cycles {
                self.nvic.latch_line(19, true);
            }
        }
        if self.timer.tick(cycles) && self.retail {
            self.nvic.systick = true;
        }
        self.audio.advance(cycles);
        let fifo = self.audio.queue_level();
        let watermark = (self.audio.dma_control() & 31) as usize;
        if let Some(replay) = &mut self.replay {
            replay.timing.underrun |= self.audio.underrun();
            if fifo <= watermark && self.audio.dma_requested() {
                replay.request(self.cycles);
            }
        }
        let Board {
            dmac, ram, audio, ..
        } = self;
        if dmac.active() && (fifo <= watermark || dmac.prefetch_pending()) {
            let was_stuck = dmac.stuck;
            dmac.advance(ram, audio);
            if let Some(replay) = &mut self.replay
                && dmac.linked()
                && audio.queue_level() > fifo
            {
                let level = audio.queue_level();
                replay.accepted(
                    self.cycles,
                    level - fifo,
                    !dmac.active(),
                    level <= watermark && audio.dma_requested(),
                );
            }
            if dmac.stuck && !was_stuck {
                self.stuck_at = Some((self.cycles, dmac.arms));
            }
            self.latch_irq();
        }
    }

    pub(super) fn stalled_cycles(&mut self, budget: u32, interrupts_masked: bool) -> u32 {
        if self.replay.is_none() {
            return 0;
        }
        if self.pending_cycles != 0 {
            self.flush_cycles();
        }
        if self.nvic.active_exception() != 0
            || (!interrupts_masked && self.nvic.best_pending().is_some())
        {
            return 0;
        }
        let limit = budget.min(self.audio.until_slot());
        self.replay
            .as_mut()
            .unwrap()
            .hold_foreground(self.cycles, limit)
    }

    pub(super) fn core_a_poll_should_stop(&self, prev_dma_active: bool) -> bool {
        self.nvic.best_pending().is_some()
            || (prev_dma_active && !self.dmac.active())
            || self.audio.underrun()
            || (self.audio.tx_running() && self.dmac.needs_service())
            || (self.audio.tx_running()
                && !self.dmac.active()
                && self.audio.queue_level() <= (self.audio.dma_control() & 31) as usize)
    }

    pub(super) fn dmac_active(&self) -> bool {
        self.dmac.active()
    }

    pub(super) fn systick_current(&self) -> Option<u32> {
        self.timer.state().map(|(current, _)| current)
    }

    pub(super) fn in_exception(&self) -> bool {
        self.nvic.active_exception() != 0
    }

    pub(super) fn wfi_cycles(&mut self, budget: u32) -> u32 {
        self.flush_cycles();
        if self.nvic.best_pending().is_some() {
            return 0;
        }
        if self.audio.tx_running() && self.dmac.needs_service() {
            return budget.min(1);
        }
        let budget = if self.retail {
            budget.min(48_000)
        } else {
            budget
        };
        budget.min(self.audio.until_slot())
    }

    pub(super) fn load_extension(&mut self, bytes: &[u8]) {
        self.has_extension = true;
        let end = (COMPANION_END - RAM_BASE) as usize;
        self.ram[end - bytes.len()..end].copy_from_slice(bytes);
    }

    pub(super) fn load_cal_module(&mut self, module: super::image::CalModule<'_>) {
        self.cal_module_size = Some(module.size);
        if let Some(bytes) = module.bytes {
            let start = if self.has_extension {
                COMPANION_BASE
            } else {
                LEGACY_CATALOG_BASE
            };
            let start = (start - RAM_BASE) as usize;
            self.ram[start..start + module.size].copy_from_slice(bytes);
        }
    }

    #[cfg(test)]
    pub(super) fn has_extension(&self) -> bool {
        self.has_extension
    }

    #[cfg(test)]
    pub(super) fn cal_module_size(&self) -> usize {
        self.cal_module_size.unwrap_or_default()
    }

    pub(super) fn cal_module_ram(&mut self) -> Option<super::CalModuleRam<'_>> {
        let size = self.cal_module_size?;
        let run = (CAL_RX_BASE - HIGH_BASE) as usize;
        let (load, retained) = if self.has_extension {
            let start = (COMPANION_BASE - RAM_BASE) as usize;
            let (empty, retained) = self.ram[start..start + size].split_at_mut(0);
            (empty, retained)
        } else {
            let load = (LEGACY_CATALOG_BASE - RAM_BASE) as usize;
            let retained = (LEGACY_RETENTION_BASE - RAM_BASE) as usize;
            let (before, retention) = self.ram.split_at_mut(retained);
            (&mut before[load..load + size], &mut retention[..size])
        };
        Some((load, retained, &mut self.high[run..run + size]))
    }

    pub(super) fn catalog_ram(&self) -> &[u8] {
        let (ram, start) = if self.has_extension {
            (&self.high, HIGH_CATALOG_BASE - HIGH_BASE)
        } else {
            (&self.ram, LEGACY_CATALOG_BASE - RAM_BASE)
        };
        &ram[start as usize..(start + CATALOG_BYTES) as usize]
    }

    pub(super) fn playback_probe(&mut self, cpu: &opendac_thumb::Cpu) -> super::PlaybackProbe {
        self.flush_cycles();
        let nvic_closed = [0xe000_e100, 0xe000_e200, 0xe000_e300]
            .into_iter()
            .all(|address| self.nvic.read(address) == Some(0));
        let dma_masked = [0x6000_0310, 0x6000_0330]
            .into_iter()
            .all(|address| self.dmac.read(address) == Some(0));
        let stack_floors_intact = [0x3000, 0x8000]
            .into_iter()
            .all(|floor| self.ram[floor..floor + 32].iter().all(|&byte| byte == 0xa5));
        super::PlaybackProbe {
            tx: self.audio.tx_running(),
            dma_channels: self.dmac.read(0x6000_03a0).unwrap(),
            dma_arms: self.dmac.arms,
            dma_starts: self.dma_starts,
            stuck_at: self.stuck_at,
            irq_closed: nvic_closed && dma_masked && cpu.interrupts_masked(),
            psp_selected: cpu.uses_psp(),
            codec_awake: self.audio.read(0x5003_0000).unwrap() & super::audio::DAC_WAKE != 0,
            headphone_rail: self.register(GPIO1) & self.register(GPIO1_DIR) & GPIO1_RAIL != 0,
            fifo_empty: self.audio.queue_level() == 0
                && self
                    .dmac
                    .read(0x6000_01f8)
                    .is_some_and(|cfg| cfg & (1 << 9) != 0),
            sd_idle: self.sd.idle(),
            cal_idle: self.cal_reset
                && self.cal_gated
                && self.register(GRF_INTER) == INITIAL_GRF_INTER
                && [0x4020, 0x9501, 1, 1, 0x0330]
                    .into_iter()
                    .zip([0, 4, 8, 0x10, 0x14])
                    .all(|(value, offset)| self.register(CRU + offset) == value),
            route: [
                self.register(CRU + 0x20),
                self.register(CRU + 0x54),
                self.register(CRU + 0x84) & 0xf,
                self.audio.read(0x4003_0000).unwrap(),
                self.audio.clock(),
                self.audio.dma_control(),
            ],
            stack_floors_intact,
        }
    }

    #[inline]
    pub(super) fn cal_pending(&self) -> bool {
        self.retail && self.cal_nvic.best_pending().is_some()
    }
    fn latch_irq(&mut self) {
        let asserted = self.dmac.level();
        self.nvic.latch_line(nvic::DMAC1_IRQ, asserted);
    }

    fn refresh_audio_clock(&mut self) {
        const I2S_CLOCK_SELECT_MASK: u32 = 0x937f;
        let select = self.register(CRU + 0x20) & I2S_CLOCK_SELECT_MASK;
        let fraction = self.register(CRU + 0x54);
        let ckr = self.audio.clock();
        let apll = self.register(CRU + 0x04) & 0xffff;
        let core_select = self.register(CRU + 0x14) & 0xffff;
        let parent_hz = if apll == 0x9441 && core_select == 0x0333 {
            192_000_000u64
        } else {
            48_000_000u64
        };
        let prescale = u64::from(select & 0x7f) + 1;
        let fractional = select & 0x0300 == 0x0100;
        let numerator = u64::from(fraction >> 16);
        let denominator = u64::from(fraction & 0xffff);
        if fractional && numerator != 0 && denominator != 0 {
            let bclk_div = u64::from((ckr >> 16) & 0xff) + 1;
            // Two 32-bit slots per stereo frame: 64 BCLK per frame.
            let words_num = parent_hz * numerator;
            let words_den = 48_000_000u64
                .saturating_mul(prescale)
                .saturating_mul(denominator)
                .saturating_mul(bclk_div)
                .saturating_mul(32);
            let divisor = gcd(words_num, words_den);
            self.audio
                .set_clock_ratio(words_num / divisor, words_den / divisor);
            return;
        }
        self.audio.set_clock_ratio(1, 500);
    }

    /// Advance the calculation core's own clock by one guest instruction.
    pub(super) fn step_core_b(&mut self, instructions: u32) {
        self.cal_timer
            .tick(CYCLES_PER_INSTRUCTION * u64::from(instructions));
    }

    /// Advance card detection and other slice-granularity peripherals.
    pub(super) fn tick_peripherals(&mut self, _instructions: u32) {
        let present = self.sd.present();
        if self.card_present && !present && self.register(GPIO0_INTEN) & CARD_DETECT != 0 {
            self.registers
                .insert(GPIO0_RAW, self.register(GPIO0_RAW) | CARD_DETECT);
        }
        self.card_present = present;
    }

    pub(super) fn cal_active(&self) -> bool {
        !self.cal_gated && !self.cal_reset
    }

    pub(super) fn cal_reset_asserted(&self) -> bool {
        self.cal_reset
    }

    pub(super) fn cal_steps_per_core_a(&self) -> u32 {
        self.cal_rate
    }

    fn clock_multiplier(&self) -> u32 {
        let mode = self.register(CRU + 0x10);
        let pll = self.register(CRU + 0x04) & 0xffff;
        let select = self.register(CRU + 0x14) & 0xffff;
        if mode & 0x3f01 == 1 && pll == 0x9441 && select == 0x0333 {
            CAL_TICKS_PER_PLAYBACK_INSTRUCTION
        } else {
            1
        }
    }

    pub(super) fn fault_cal(&mut self) {
        self.cal_status |= CAL_FAULT;
    }

    fn register(&self, address: u32) -> u32 {
        self.registers.get(&address).copied().unwrap_or_default()
    }

    fn local_timer(&mut self) -> &mut Timer {
        match self.core {
            Core::A => &mut self.timer,
            Core::B => &mut self.cal_timer,
        }
    }

    fn high_offset(&self, address: u32) -> Option<usize> {
        if self.core == Core::B && address < HIGH_ALIAS_BYTES {
            return Some(address as usize);
        }
        (HIGH_BASE..HIGH_BASE + HIGH_BYTES as u32)
            .contains(&address)
            .then(|| (address - HIGH_BASE) as usize)
    }

    fn canonical_exclusive_address(&self, address: u32) -> u32 {
        if self.core == Core::B && address < HIGH_ALIAS_BYTES {
            HIGH_BASE + address
        } else {
            address
        }
    }

    fn note_write(&mut self, address: u32, bytes: u32) {
        // A mailbox update can arrive after CAL reads it but before the
        // candidate idle loop closes. Reject that stale sleep snapshot.
        if self.core == Core::A
            && self.cal_watch_tracking
            && self.cal_track_watch.matches(address, bytes)
        {
            self.cal_track_watch.dirty = true;
        }
        if self.core == Core::A && self.cal_sleep_active {
            let canonical = self.canonical_exclusive_address(address);
            if self.cal_sleep_watch.matches(canonical, bytes) {
                self.cal_sleep_active = false;
            }
        } else if self.core == Core::B {
            self.cal_write_seq = self.cal_write_seq.wrapping_add(1);
            if self
                .high_offset(address)
                .is_some_and(|off| (0x3000..0x4000).contains(&off))
            {
                self.cal_high_write_seq = self.cal_high_write_seq.wrapping_add(1);
            }
            if self.cal_watch_tracking {
                self.cal_track_watch.dirty = true;
            }
        }
        if self.exclusives == [None, None] {
            return;
        }
        let address = self.canonical_exclusive_address(address);
        let current = self.core.index();
        self.exclusives[current] = None;
        let other = 1 - current;
        if self.exclusives[other]
            .is_some_and(|(reserved, size)| overlaps(address, bytes, reserved, size))
        {
            self.exclusives[other] = None;
        }
    }

    /// First guest sample of the current continuous wheel press, excluding queued time.
    pub(super) fn set_battery_adc(&mut self, raw: Option<u16>) {
        self.battery_adc = raw.map(|raw| raw & 0x3ff);
    }

    fn update_adc(&mut self) {
        if let Some((ready_at, raw)) = self.adc_pending
            && self.cycles() >= ready_at
        {
            self.adc_pending = None;
            self.adc_sample = raw;
            self.adc_control = (self.adc_control & !ADC_START) | ADC_DONE;
        }
    }

    fn write_adc_control(&mut self, value: u32) {
        self.update_adc();
        let was_powered = self.adc_control & ADC_POWER != 0;
        self.adc_control = value & !ADC_DONE;
        if value & ADC_POWER == 0 {
            self.adc_pending = None;
        } else if !was_powered || (value & ADC_START != 0 && self.adc_pending.is_none()) {
            let raw = match value & 7 {
                0 => self.battery_adc,
                1 => Some(self.input.adc()),
                _ => None,
            };
            self.adc_pending = raw.map(|raw| (self.cycles() + ADC_CONVERSION_CYCLES, raw));
        }
    }

    pub fn wheel_since_us(&self) -> Option<u64> {
        self.input.wheel_since_us
    }

    pub fn input(&mut self, event: Event) {
        self.input.enqueue(event);
    }

    pub(super) fn set_wheel_phase(&mut self, phase: usize) {
        self.input.set_wheel_phase(phase);
    }

    /// The last complete panel refresh, in upright 128×32 OLED page order.
    pub fn frame(&self) -> &[u8; 512] {
        &self.panel.frame
    }

    pub(super) fn oled_transfer_active(&self) -> bool {
        self.panel.active
    }

    fn gpio0_lines(&self) -> u32 {
        let drive_low = self.register(GPIO0_DIR) & !self.register(GPIO0);
        !drive_low & LINES
    }

    fn local_nvic(&mut self) -> &mut Nvic {
        if self.core == Core::B && self.retail {
            &mut self.cal_nvic
        } else {
            &mut self.nvic
        }
    }

    fn mmio_read(&mut self, address: u32) -> Result<u32, String> {
        if self.retail && self.core == Core::B && address == 0xe000_ed08 {
            return Ok(self.cal_vtor);
        }
        if self.core == Core::A && self.pending_cycles != 0 {
            self.flush_cycles();
        }
        if address == CPU_ID {
            return Ok(match self.core {
                Core::A => 0,
                Core::B => 1,
            });
        }
        if address == CAL_STATUS {
            return Ok(self.cal_status);
        }
        if address == 0x5001_00e8 {
            return Ok(u32::from(self.b_valid) << 1);
        }
        if address == GPIO2_INPUT {
            let audio = self.audio.read(address).unwrap_or_default();
            let pins = self
                .input
                .pins(self.cycles / CYCLES_PER_US, self.timer.enabled());
            return Ok(((audio & !input::PINS) | pins) & !8 | (u32::from(self.gpio23) << 3));
        }
        if let Some(value) = self.audio.read(address) {
            if address == super::audio::FIFO_LEVEL
                && self.core == Core::A
                && self.nvic.active_exception() == DMA_EXCEPTION
                && let Some(replay) = &mut self.replay
            {
                replay.sample_fifo(self.cycles, value);
            }
            return Ok(value);
        }
        if let Some(value) = self.dmac.read(address) {
            return Ok(value);
        }
        if UsbController::handles(address) {
            if self.core == Core::A && address >= 0x6008_1000 {
                self.core_a_side_effect = true;
            }
            return Ok(self.usb.read(address - 0x6008_0000));
        }
        if (0xe000_e000..=0xe000_efff).contains(&address) {
            self.latch_irq();
            if let Some(value) = self.local_nvic().read(address) {
                return Ok(value);
            }
        }
        let value = match address {
            GPIO0_INPUT => {
                self.panel.sample(self.gpio0_lines())
                    | if self.sd.present() { 0 } else { CARD_DETECT }
            }
            GPIO1_INPUT => self.register(GPIO1) & self.register(GPIO1 + 4),
            ADC_DATA | ADC_STATUS | ADC_CTRL => {
                if self.core == Core::A {
                    self.core_a_side_effect = true;
                }
                self.update_adc();
                match address {
                    ADC_DATA => self.adc_sample.into(),
                    ADC_STATUS => u32::from(self.adc_pending.is_some()),
                    _ => self.adc_control,
                }
            }
            0xe000_e010 => {
                if self.core == Core::A {
                    self.core_a_side_effect = true;
                }
                self.local_timer().read(address)
            }
            0xe000_e014 => self.local_timer().read(address),
            0xe000_e018 => {
                if self.core == Core::A {
                    self.core_a_last_cvr_cycle = self.cycles;
                }
                self.local_timer().read(address)
            }
            // A virtual firmware slot does not imply an installed user
            // volume. Expose the primary only during LiveTools (5)
            // and the optional screen preload (8).
            // Explicitly mounted cards always use ordinary presence semantics.
            address
                if address == emmc::BASE + emmc::STATUS && self.slot_only && {
                    use opendac::nano_layout::{CRASH_BASE, CRASH_SESSION_OFFSET};
                    !matches!(
                        memory_read(
                            &self.ram,
                            (CRASH_BASE + CRASH_SESSION_OFFSET - RAM_BASE) as usize,
                            4,
                        ),
                        Some(5 | 8)
                    )
                } =>
            {
                0
            }
            emmc::BASE..=0x6003_0fff if self.emmc.is_some() => {
                if self.core == Core::A {
                    self.core_a_side_effect = true;
                }
                self.emmc.as_mut().unwrap().read(address - emmc::BASE)
            }
            // With no media, only the STATUS presence probe is mapped.
            address if address == emmc::BASE + emmc::STATUS => 0,
            0x6002_0000..=0x6002_0fff => {
                if self.core == Core::A {
                    self.core_a_side_effect = true;
                }
                self.sd.read_at(address, self.cycles)
            }
            i2c::BASE..=i2c::END if self.retail => self.register(address),
            0x4011_0000..=0x4011_004c if self.retail => self.register(address),
            0 if self.retail => 0, // Empty boot ROM word read during SD initialization.
            0x400c_007c if self.retail => 6,
            0x400c_0014 if self.retail => 0x60,
            _ if register_block(address) || self.retail && retail_register(address) => {
                self.register(address)
            }
            _ => return Err(format!("unmapped Nano read at {address:#010x}")),
        };
        Ok(value)
    }

    fn mmio_write(&mut self, address: u32, value: u32) -> Result<(), String> {
        if self.retail && self.core == Core::B && address == 0xe000_ed08 {
            self.cal_vtor = value;
            return Ok(());
        }
        if self.core == Core::A {
            self.core_a_side_effect = true;
            if self.pending_cycles != 0 {
                self.flush_cycles();
            }
        }
        let dma_requested = self.audio.dma_requested();
        if self.audio.write(address, value) {
            if !dma_requested && self.audio.dma_requested() {
                self.dma_starts += 1;
            }
            if matches!(address, 0x4003_0000 | 0x4003_0008) {
                self.refresh_audio_clock();
            }
            return Ok(());
        }
        if (0x6000_0000..0x6000_1000).contains(&address) {
            let arms = self.dmac.arms;
            self.dmac.write(address, value, &mut self.ram);
            if self.dmac.arms != arms
                && self.dmac.linked()
                && let Some(replay) = &mut self.replay
            {
                replay.arm(
                    self.cycles,
                    self.audio.queue_level(),
                    self.nvic.active_exception() == DMA_EXCEPTION,
                );
            }
            self.latch_irq();
            return Ok(());
        }
        if self.local_nvic().write(address, value) {
            self.latch_irq();
            return Ok(());
        }
        if UsbController::handles(address) {
            self.usb.write(address - 0x6008_0000, value);
            return Ok(());
        }
        match address {
            GPIO0 | GPIO0_DIR => {
                let before = self.gpio0_lines();
                self.registers.insert(address, value);
                if self.register(OLED_MUX) & 15 == 0 {
                    self.panel.edge(before, self.gpio0_lines());
                }
            }
            GPIO0_EOI => {
                self.registers
                    .insert(GPIO0_RAW, self.register(GPIO0_RAW) & !value);
            }
            GPIO1 | GPIO1_DIR => {
                self.registers.insert(address, value);
                let rail = self.register(GPIO1) & self.register(GPIO1_DIR) & GPIO1_RAIL != 0;
                self.audio.set_rail(rail);
            }
            ADC_CTRL => self.write_adc_control(value),
            0xe000_e010 | 0xe000_e014 | 0xe000_e018 => self.local_timer().write(address, value),
            0xe000_ed0c if value >> 16 == 0x05fa && value & 4 != 0 => {
                return Err("Nano firmware requested a system reset".into());
            }
            0x6002_0000..=0x6002_0fff => self.sd.write_at(address, value, self.cycles),
            emmc::BASE..=0x6003_0fff if self.emmc.is_some() => {
                self.emmc
                    .as_mut()
                    .unwrap()
                    .write(address - emmc::BASE, value);
                if self.emmc.as_ref().unwrap().irq() {
                    self.nvic.latch_line(3, true);
                }
            }
            0x4018_0054 => {
                self.registers.insert(address, value);
                self.refresh_audio_clock();
            }
            CPU_ID | CAL_STATUS => {}
            CRU..=0x4018_0fff | 0x5001_0000..=0x5001_0fff => {
                // RK Nano clock/pad fields use write enables in the high half.
                let old = self.register(address);
                let mask = value >> 16;
                let new = (old & !mask) | (value & mask);
                self.registers.insert(address, new);
                if address == SDMMC_RESET && value & 0x0002_0002 == 0x0002_0002 {
                    self.sd.reset_controller();
                    if let Some(controller) = &mut self.emmc {
                        controller.reset();
                    }
                }
                if address == CRU_GATE0 {
                    self.cal_gated = new & CAL != 0;
                }
                if address == CRU_RESET3 {
                    self.cal_reset = new & CAL != 0;
                }
                if address == CRU_RESET3 && new & CAL != 0 {
                    self.cal_reset_pending = true;
                    self.cal_nvic = Nvic::default();
                    self.cal_vtor = 0;
                    self.cal_watch_tracking = false;
                    self.cal_sleep_active = false;
                    self.cal_timer = Timer::default();
                    self.cal_status = 0;
                    self.exclusives[Core::B.index()] = None;
                }
                if (CRU..=CRU + 0x20).contains(&address) || address == CRU + 0x54 {
                    self.cal_rate = self.clock_multiplier();
                    self.refresh_audio_clock();
                }
            }
            _ if register_block(address) || self.retail && retail_register(address) => {
                self.registers.insert(address, value);
            }
            i2c::BASE..=i2c::END if self.retail => self.i2c_write(address, value),
            0x4011_0000..=0x4011_004c if self.retail => {
                // Each direction has four command/data pairs. Writing data signals
                // the peer, which clears status by writing a one to its channel.
                let bank = if address < 0x4011_0028 {
                    0x4011_0000
                } else {
                    0x4011_0028
                };
                let offset = address - bank;
                let status = bank + 4;
                if offset == 4 {
                    self.registers
                        .insert(status, self.register(status) & !value);
                } else {
                    self.registers.insert(address, value);
                    if offset >= 12 && offset % 8 == 4 {
                        let channel = (offset - 12) / 8;
                        self.registers
                            .insert(status, self.register(status) | (1 << channel));
                        if bank == 0x4011_0000 && self.register(bank) & (1 << channel) != 0 {
                            self.cal_nvic.latch_line(9 + channel, true);
                            self.cal_sleep_active = false;
                        }
                    }
                }
            }
            _ => return Err(format!("unmapped Nano write at {address:#010x}")),
        }
        Ok(())
    }
}

// Configuration registers accessed by the V3 startup overlay. The debug UART
// drains immediately and has no connection to host serial ports.
fn retail_register(address: u32) -> bool {
    matches!(address,0x4009_0200..=0x4009_021c | 0x6007_0000..=0x6007_0030 |
        0x400c_0000..=0x400c_00a8 | 0x400e_0000..=0x400e_0018)
}

fn register_block(address: u32) -> bool {
    matches!(address,
        WDT_CONTROL..=WDT_EOI |
        0x4016_0000..=0x4018_0fff |
        0x5001_0000..=0x5003_0fff |
        0x6000_0000..=0x6000_0fff |
        0x6008_0000..=0x6008_3fff |
        0xe000_e000..=0xe000_e4ff |
        0xe000_ed00..=0xe000_edff |
        0xe000_ef00..=0xe000_efff
    )
}

fn access_size(address: u32, size: u32) -> Result<usize, String> {
    match size {
        1 | 2 | 4 => Ok(size as usize),
        _ => Err(format!(
            "invalid Nano access size {size} at {address:#010x}"
        )),
    }
}

#[inline]
fn memory_write(dest: &mut [u8], value: u32) {
    match dest.len() {
        4 => dest.copy_from_slice(&value.to_le_bytes()),
        2 => dest.copy_from_slice(&(value as u16).to_le_bytes()),
        1 => dest[0] = value as u8,
        _ => unreachable!("access_size checked the width"),
    }
}

#[inline]
fn memory_read(memory: &[u8], offset: usize, size: usize) -> Option<u32> {
    match size {
        4 => Some(u32::from_le_bytes(
            memory.get(offset..offset + 4)?.try_into().ok()?,
        )),
        2 => Some(u16::from_le_bytes(memory.get(offset..offset + 2)?.try_into().ok()?) as u32),
        1 => Some(u32::from(*memory.get(offset)?)),
        _ => None,
    }
}

fn overlaps(address: u32, bytes: u32, reserved: u32, reserved_bytes: u32) -> bool {
    let start = address & !3;
    let end = address.saturating_add(bytes).saturating_add(3) & !3;
    let reserved_start = reserved & !3;
    let reserved_end = reserved.saturating_add(reserved_bytes).saturating_add(3) & !3;
    start < reserved_end && reserved_start < end
}

impl Bus for Board {
    fn cal_data(&mut self) -> Option<&mut [u8]> {
        if self.core == Core::B && !self.cal_watch_tracking && self.exclusives == [None, None] {
            let end = if self.has_extension {
                (HIGH_CATALOG_BASE - HIGH_BASE) as usize
            } else {
                HIGH_BYTES
            };
            Some(&mut self.high[..end])
        } else {
            None
        }
    }

    #[inline]
    fn fetch16(&mut self, address: u32) -> Result<u16, String> {
        let bytes = if self.retail && (IMAGE_BASE..RETAIL_END).contains(&address) {
            self.ram.get((address - RAM_BASE) as usize..)
        } else if (IMAGE_BASE..IMAGE_END).contains(&address) {
            self.rx.get((address - IMAGE_BASE) as usize..)
        } else if (HIGH_BASE..HIGH_BASE + HIGH_BYTES as u32).contains(&address) {
            if self.core == Core::B && self.cal_watch_tracking {
                self.cal_track_watch.record(address, 2);
            }
            self.high.get((address - HIGH_BASE) as usize..)
        } else {
            None
        };
        if let Some([a, b, ..]) = bytes {
            return Ok(u16::from_le_bytes([*a, *b]));
        }
        self.read(address, 2).map(|v| v as u16)
    }

    fn read(&mut self, address: u32, size: u32) -> Result<u32, String> {
        let bytes = access_size(address, size)?;
        if let Some(offset) = self.high_offset(address) {
            if self.core == Core::B && self.cal_watch_tracking {
                let canonical = self.canonical_exclusive_address(address);
                self.cal_track_watch.record(canonical, size);
            }
            return memory_read(&self.high, offset, bytes)
                .ok_or_else(|| format!("access across HIGHRAM at {address:#010x}"));
        }
        if (address.wrapping_sub(RAM_BASE) as usize) < self.ram.len() {
            if self.core == Core::B && self.cal_watch_tracking {
                self.cal_track_watch.record(address, size);
            }
            return memory_read(&self.ram, (address - RAM_BASE) as usize, bytes)
                .ok_or_else(|| format!("Nano read crosses SYSRAM0 at {address:#010x}"));
        }
        if (IMAGE_BASE..IMAGE_END).contains(&address) {
            return memory_read(&self.rx, (address - IMAGE_BASE) as usize, bytes)
                .ok_or_else(|| format!("Nano read outside firmware RX at {address:#010x}"));
        }
        if self.core == Core::B && self.cal_watch_tracking {
            self.cal_track_watch.dirty = true;
        }
        if size != 4 || address & 3 != 0 {
            return Err(format!(
                "invalid Nano MMIO read of {size} bytes at {address:#010x}"
            ));
        }
        self.mmio_read(address)
    }

    fn write(&mut self, address: u32, size: u32, value: u32) -> Result<(), String> {
        let bytes = access_size(address, size)?;
        self.note_write(address, size);
        if let Some(offset) = self.high_offset(address) {
            if self.core == Core::A {
                self.core_a_side_effect = true;
            }
            let dest = self
                .high
                .get_mut(offset..offset + bytes)
                .ok_or_else(|| format!("access across HIGHRAM at {address:#010x}"))?;
            memory_write(dest, value);
            return Ok(());
        }
        if (address.wrapping_sub(RAM_BASE) as usize) < self.ram.len() {
            let offset = (address - RAM_BASE) as usize;
            let dest = self
                .ram
                .get_mut(offset..offset + bytes)
                .ok_or_else(|| format!("Nano write crosses SYSRAM0 at {address:#010x}"))?;
            memory_write(dest, value);
            return Ok(());
        }
        if (IMAGE_BASE..IMAGE_END).contains(&address) {
            return Err(format!(
                "Nano write to immutable SYSRAM1 RX at {address:#010x}"
            ));
        }
        if size != 4 || address & 3 != 0 {
            return Err(format!(
                "invalid Nano MMIO write of {size} bytes at {address:#010x}"
            ));
        }
        self.mmio_write(address, value)
    }

    fn exclusive_load(&mut self, address: u32, size: u32) {
        if self.core == Core::B && self.cal_watch_tracking {
            self.cal_track_watch.dirty = true;
        }
        let address = self.canonical_exclusive_address(address);
        self.exclusives[self.core.index()] = Some((address, size));
    }

    fn exclusive_store(&mut self, address: u32, size: u32) -> bool {
        if self.core == Core::B && self.cal_watch_tracking {
            self.cal_track_watch.dirty = true;
        }
        let address = self.canonical_exclusive_address(address);
        let slot = &mut self.exclusives[self.core.index()];
        let success = *slot == Some((address, size));
        *slot = None;
        success
    }

    #[inline]
    fn pending_exception(&mut self) -> Option<(u32, u8)> {
        if self.core != Core::A {
            return if self.retail {
                self.cal_nvic.best_pending()
            } else {
                None
            };
        }
        self.nvic.best_pending()
    }

    fn exception_priority(&self, exception: u32) -> u8 {
        if self.core == Core::B {
            return self.cal_nvic.priority(exception);
        }
        self.nvic.priority(exception)
    }

    fn exception_enter(&mut self, exception: u32) {
        if self.core == Core::B {
            self.cal_nvic.enter(exception);
        }
        if self.core == Core::A {
            self.flush_cycles();
            self.nvic.enter(exception);
            if exception == DMA_EXCEPTION
                && let Some(replay) = &mut self.replay
            {
                replay.irq_entry(self.cycles);
            }
            self.advance_cycles(12);
        }
    }

    fn exception_return(&mut self, previous: u32, next: u32) {
        if self.core == Core::B {
            self.cal_nvic.exit(previous, next);
        }
        if self.core == Core::A {
            self.flush_cycles();
            self.nvic.exit(previous, next);
            if previous == 19 && self.emmc.as_ref().is_some_and(|e| e.irq()) {
                self.nvic.latch_line(3, true);
            }
            self.latch_irq();
        }
    }

    fn systick_state(&self) -> Option<(u32, u32)> {
        match self.core {
            Core::A => {
                let (current, reload) = self.timer.state()?;
                (current > self.pending_cycles).then(|| (current - self.pending_cycles, reload))
            }
            Core::B => self.cal_timer.state(),
        }
    }

    fn fast_forward_budget(&self) -> u32 {
        self.fast_forward_limit
    }
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let remainder = a % b;
        a = b;
        b = remainder;
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firmware_only_card_is_hidden_from_music_discovery() {
        use opendac::nano_layout::{CRASH_BASE, CRASH_SESSION_OFFSET};
        let mut board = Board::new(&[]);
        board.emmc = Some(Box::new(emmc::Controller::new(
            emmc::EmmcImage::formatted_internal_sd(),
        )));
        let status = emmc::BASE + emmc::STATUS;
        let present = board.read(status, 4).unwrap();
        assert_ne!(present, 0);
        for session in [0, 2, 5, 8] {
            board
                .write(CRASH_BASE + CRASH_SESSION_OFFSET, 4, session)
                .unwrap();
            board.slot_only = true;
            let expected = if matches!(session, 5 | 8) { present } else { 0 };
            assert_eq!(board.read(status, 4).unwrap(), expected);
            board.slot_only = false;
            assert_eq!(board.read(status, 4).unwrap(), present);
        }
    }

    #[test]
    fn systick_snapshot_excludes_a_pending_wrap() {
        let mut board = Board::new(&[]);
        board.timer.write(0xe000_e014, 9);
        board.timer.write(0xe000_e010, 1);
        board.timer.tick(7);
        board.pending_cycles = 2;
        assert_eq!(board.systick_state(), Some((1, 9)));
        board.pending_cycles = 3;
        assert_eq!(board.systick_state(), None);
        board.pending_cycles = 4;
        assert_eq!(board.systick_state(), None);
    }

    #[test]
    fn power_hold_output_uses_inherited_gpio_and_watchdog_state() {
        let mut board = Board::new(&[]);
        assert_eq!(board.power_hold_output(), Some(true));
        assert_eq!(board.read(CRU_GATE8, 4).unwrap() & WDT_GATE, 0);
        assert_eq!(board.read(WDT_CONTROL, 4).unwrap() & 1, 0);
        board.write(WDT_CONTROL, 4, 0).unwrap();
        board
            .write(CRU_GATE8, 4, (WDT_GATE << 16) | WDT_GATE)
            .unwrap();
        assert_eq!(board.read(CRU_GATE8, 4).unwrap() & WDT_GATE, WDT_GATE);

        let mux_write_mask = POWER_HOLD_MUX_MASK << 16;
        board
            .write(POWER_HOLD_MUX, 4, mux_write_mask | (1 << 12))
            .unwrap();
        assert_eq!(board.power_hold_output(), None);
        board.write(POWER_HOLD_MUX, 4, mux_write_mask).unwrap();
        assert_eq!(board.power_hold_output(), Some(true));

        let data = board.read(0x5003_0000, 4).unwrap();
        board.write(0x5003_0000, 4, data & !(1 << 6)).unwrap();
        assert_eq!(board.power_hold_output(), Some(false));
        board.write(0x5003_0004, 4, 0).unwrap();
        assert_eq!(board.power_hold_output(), None);
    }

    #[test]
    fn saradc_latches_each_channel_and_waits_for_completion() {
        let mut board = Board::new(&[]);
        board.set_battery_adc(Some(706));
        board.input.enqueue(Event::Next);
        board.input.pins(0, true);
        board.input.pins(40_000, true);
        assert_eq!(board.input.adc(), 35);

        board.write(ADC_CTRL, 4, 0x28).unwrap();
        assert_eq!(board.read(ADC_CTRL, 4).unwrap(), 0x28);
        assert_eq!(board.read(ADC_STATUS, 4).unwrap(), 1);
        board.set_battery_adc(Some(707));
        board.advance_core_a(ADC_CONVERSION_CYCLES as u32);
        assert_eq!(board.read(ADC_STATUS, 4).unwrap(), 0);
        assert_eq!(board.read(ADC_CTRL, 4).unwrap(), 0x68);
        assert_eq!(board.read(ADC_DATA, 4).unwrap(), 706);

        board.write(ADC_CTRL, 4, 0).unwrap();
        assert_eq!(board.read(ADC_CTRL, 4).unwrap(), 0);
        board.write(ADC_CTRL, 4, 0x29).unwrap();
        board.advance_core_a(ADC_CONVERSION_CYCLES as u32);
        assert_eq!(board.read(ADC_CTRL, 4).unwrap(), 0x69);
        assert_eq!(board.read(ADC_DATA, 4).unwrap(), 35);

        board.write(ADC_CTRL, 4, 0).unwrap();
        board.write(ADC_CTRL, 4, 0x28).unwrap();
        board.advance_core_a(ADC_CONVERSION_CYCLES as u32);
        assert_eq!(board.read(ADC_DATA, 4).unwrap(), 707);
    }

    #[test]
    fn saradc_cancellation_and_missing_battery_allow_rocker_conversion() {
        let mut board = Board::new(&[]);
        board.write(ADC_CTRL, 4, 0x28).unwrap();
        board.write(ADC_CTRL, 4, 0).unwrap();
        board.advance_core_a(ADC_CONVERSION_CYCLES as u32);
        assert_eq!(board.read(ADC_CTRL, 4).unwrap(), 0);
        assert_eq!(board.read(ADC_DATA, 4).unwrap(), 0);

        board.set_battery_adc(None);
        for control in [0x28, 0x38] {
            board.write(ADC_CTRL, 4, control).unwrap();
            board.advance_core_a(ADC_CONVERSION_CYCLES as u32);
            assert_eq!(board.read(ADC_CTRL, 4).unwrap(), control);
            assert_eq!(board.read(ADC_STATUS, 4).unwrap(), 0);
        }
        board.write(ADC_CTRL, 4, 0).unwrap();
        board.write(ADC_CTRL, 4, 0x39).unwrap();
        board.advance_core_a(ADC_CONVERSION_CYCLES as u32);
        assert_eq!(board.read(ADC_CTRL, 4).unwrap(), 0x69);
        assert_eq!(board.read(ADC_DATA, 4).unwrap(), 1023);
    }
}

#[test]
fn retail_mailbox_and_codec_are_local_to_the_guest() {
    let mut board = Board::new(&[]);
    assert!(board.write(0x4011_0014, 4, 42).is_err());
    board.load_retail(None).unwrap();
    board.set_core(Core::B);
    board.write(0xe000_e100, 4, 1 << 10).unwrap();
    board.write(0x4011_0000, 4, 2).unwrap();
    board.set_core(Core::A);
    board.write(0x4011_0014, 4, 42).unwrap();
    assert_eq!(board.pending_exception(), None);
    board.set_core(Core::B);
    assert_eq!(board.pending_exception(), Some((26, 0)));
    assert_eq!(board.read(0x4011_0004, 4).unwrap(), 2);
    board.write(0x4011_0004, 4, 2).unwrap();
    assert_eq!(board.read(0x4011_0004, 4).unwrap(), 0);
    board.set_core(Core::A);
    // Send the CS43131 ID selector, then read one byte.
    for (offset, value) in [
        (0x100, 0x166),
        (0x104, 1),
        (0x10, 5),
        (8, 0x0100_0067),
        (0x14, 1),
    ] {
        board.write(i2c::BASE + offset, 4, value).unwrap();
    }
    assert_eq!(board.read(i2c::BASE + 0x200, 4).unwrap(), 0x43);
    assert_eq!(board.read(i2c::BASE + 0x1c, 4).unwrap(), 12);
    board.write(i2c::BASE + 0x1c, 4, 12).unwrap();
    assert_eq!(board.read(i2c::BASE + 0x1c, 4).unwrap(), 0);
}
