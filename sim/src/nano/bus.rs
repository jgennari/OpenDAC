//! Virtual Nano memory map and the peripherals used by the linked menu.

use std::collections::BTreeMap;

use echolab::ui::Event;

use super::{Bus, audio::Audio, dma::Dmac, sd::Sd, usb::Controller as UsbController};

mod input;
mod nvic;
mod panel;
mod timer;

use input::Input;
use nvic::Nvic;
use panel::{LINES, Panel};
use timer::Timer;

pub(super) const RAM_BASE: u32 = 0x0300_0000;
const IMAGE_BASE: u32 = 0x0305_0000;
const IMAGE_END: u32 = 0x0309_0000;
const RAM_BYTES: usize = (IMAGE_BASE - RAM_BASE) as usize;
const HIGH_BASE: u32 = 0x0100_0000;
const HIGH_BYTES: usize = 0x0006_0000;
const HIGH_ALIAS_BYTES: u32 = 0x0002_0000;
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
const OLED_MUX: u32 = 0x5001_000c;
const CARD_DETECT: u32 = 1 << 11;
const ADC_DATA: u32 = 0x400d_0000;
const ADC_STATUS: u32 = ADC_DATA + 4;
const ADC_CTRL: u32 = ADC_DATA + 8;
const CRU: u32 = 0x4018_0000;
const CRU_GATE0: u32 = CRU + 0x80;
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

pub struct Board {
    rx: Vec<u8>,
    high: Vec<u8>,
    core: Core,
    ram: Vec<u8>,
    registers: BTreeMap<u32, u32>,
    panel: Panel,
    input: Input,
    timer: Timer,
    cal_timer: Timer,
    cal_status: u32,
    exclusives: [Option<(u32, u32)>; 2],
    cycles: u64,
    adc_control: u32,
    adc_sample: u16,
    card_present: bool,
    nvic: Nvic,
    dmac: Dmac,
    pub(super) sd: Sd,
    pub(super) audio: Audio,
    usb: UsbController,
}

impl Board {
    pub fn new(rx: &[u8]) -> Self {
        let mut board = Self {
            rx: rx.to_vec(),
            high: vec![0; HIGH_BYTES],
            core: Core::A,
            ram: vec![0; RAM_BYTES],
            registers: BTreeMap::from([
                (OLED_MUX, 0x000f),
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
                (CRU + 0x00c4, 1 << 1),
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
            exclusives: [None; 2],
            cycles: 0,
            adc_control: 0,
            adc_sample: 1023,
            card_present: false,
            nvic: Nvic::default(),
            dmac: Dmac::default(),
            sd: Sd::default(),
            audio: Audio::default(),
            usb: UsbController::default(),
        };
        board.audio.set_rail(false);
        board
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
        self.cycles
    }

    pub(super) fn set_core(&mut self, core: Core) {
        self.core = core;
    }

    /// Advance the 48 MHz system core by one guest instruction's cycles.
    pub(super) fn advance_core_a(&mut self, cycles: u32) {
        self.advance_cycles(u64::from(cycles));
    }

    fn advance_cycles(&mut self, cycles: u64) {
        self.cycles += cycles;
        self.timer.tick(cycles);
        self.audio.advance(cycles);
        let Board {
            dmac, ram, audio, ..
        } = self;
        dmac.advance(ram, audio);
        self.latch_irq();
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
    pub(super) fn step_core_b(&mut self) {
        self.cal_timer.tick(CYCLES_PER_INSTRUCTION);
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
        self.register(CRU_GATE0) & CAL == 0 && self.register(CRU_RESET3) & CAL == 0
    }

    pub(super) fn cal_reset_asserted(&self) -> bool {
        self.register(CRU_RESET3) & CAL != 0
    }

    pub(super) fn cal_steps_per_core_a(&self) -> u32 {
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

    pub fn input(&mut self, event: Event) {
        self.input.enqueue(event);
    }

    /// The last complete panel refresh, in upright 128×32 OLED page order.
    pub fn frame(&self) -> &[u8; 512] {
        &self.panel.frame
    }

    fn gpio0_lines(&self) -> u32 {
        let drive_low = self.register(GPIO0_DIR) & !self.register(GPIO0);
        !drive_low & LINES
    }

    fn mmio_read(&mut self, address: u32) -> Result<u32, String> {
        if address == CPU_ID {
            return Ok(match self.core {
                Core::A => 0,
                Core::B => 1,
            });
        }
        if address == CAL_STATUS {
            return Ok(self.cal_status);
        }
        if address == GPIO2_INPUT {
            let audio = self.audio.read(address).unwrap_or_default();
            let pins = self
                .input
                .pins(self.cycles / CYCLES_PER_US, self.timer.enabled());
            return Ok((audio & !input::PINS) | pins);
        }
        if let Some(value) = self.audio.read(address) {
            return Ok(value);
        }
        if let Some(value) = self.dmac.read(address) {
            return Ok(value);
        }
        if UsbController::handles(address) {
            return Ok(self.usb.read(address - 0x6008_0000));
        }
        if (0xe000_e000..=0xe000_efff).contains(&address) {
            self.latch_irq();
            if let Some(value) = self.nvic.read(address) {
                return Ok(value);
            }
        }
        let value = match address {
            GPIO0_INPUT => {
                self.panel.sample(self.gpio0_lines())
                    | if self.sd.present() { 0 } else { CARD_DETECT }
            }
            GPIO1_INPUT => self.register(GPIO1) & self.register(GPIO1 + 4),
            ADC_DATA => self.adc_sample.into(),
            ADC_STATUS => 0,
            ADC_CTRL => self.adc_control | if self.adc_control != 0 { 1 << 6 } else { 0 },
            0xe000_e010 | 0xe000_e014 | 0xe000_e018 => self.local_timer().read(address),
            0x6002_0000..=0x6002_0fff => self.sd.read_at(address, self.cycles),
            _ if register_block(address) => self.register(address),
            _ => return Err(format!("unmapped Nano read at {address:#010x}")),
        };
        Ok(value)
    }

    fn mmio_write(&mut self, address: u32, value: u32) -> Result<(), String> {
        if self.audio.write(address, value) {
            if matches!(address, 0x4003_0000 | 0x4003_0008) {
                self.refresh_audio_clock();
            }
            return Ok(());
        }
        if (0x6000_0000..0x6000_1000).contains(&address) {
            self.dmac.write(address, value, &mut self.ram);
            self.latch_irq();
            return Ok(());
        }
        if self.nvic.write(address, value) {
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
            ADC_CTRL => {
                self.adc_control = value & !(1 << 6);
                self.adc_sample = self.input.adc();
            }
            0xe000_e010 | 0xe000_e014 | 0xe000_e018 => self.local_timer().write(address, value),
            0xe000_ed0c if value >> 16 == 0x05fa && value & 4 != 0 => {
                return Err("Nano firmware requested a system reset".into());
            }
            0x6002_0000..=0x6002_0fff => self.sd.write_at(address, value, self.cycles),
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
                if address == CRU_RESET3 && new & CAL != 0 {
                    self.cal_timer = Timer::default();
                    self.cal_status = 0;
                    self.exclusives[Core::B.index()] = None;
                }
                if (CRU..=CRU + 0x20).contains(&address) || address == CRU + 0x54 {
                    self.refresh_audio_clock();
                }
            }
            _ if register_block(address) => {
                self.registers.insert(address, value);
            }
            _ => return Err(format!("unmapped Nano write at {address:#010x}")),
        }
        Ok(())
    }
}

fn register_block(address: u32) -> bool {
    matches!(address,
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

fn memory_read(memory: &[u8], offset: usize, size: usize) -> Option<u32> {
    let mut word = [0; 4];
    word[..size].copy_from_slice(memory.get(offset..offset + size)?);
    Some(u32::from_le_bytes(word))
}

fn overlaps(address: u32, bytes: u32, reserved: u32, reserved_bytes: u32) -> bool {
    let start = address & !3;
    let end = address.saturating_add(bytes).saturating_add(3) & !3;
    let reserved_start = reserved & !3;
    let reserved_end = reserved.saturating_add(reserved_bytes).saturating_add(3) & !3;
    start < reserved_end && reserved_start < end
}

impl Bus for Board {
    fn read(&mut self, address: u32, size: u32) -> Result<u32, String> {
        let bytes = access_size(address, size)?;
        if let Some(offset) = self.high_offset(address) {
            return memory_read(&self.high, offset, bytes)
                .ok_or_else(|| format!("access across HIGHRAM at {address:#010x}"));
        }
        if (RAM_BASE..IMAGE_BASE).contains(&address) {
            return memory_read(&self.ram, (address - RAM_BASE) as usize, bytes)
                .ok_or_else(|| format!("Nano read crosses SYSRAM0 at {address:#010x}"));
        }
        if (IMAGE_BASE..IMAGE_END).contains(&address) {
            return memory_read(&self.rx, (address - IMAGE_BASE) as usize, bytes)
                .ok_or_else(|| format!("Nano read outside firmware RX at {address:#010x}"));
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
            let dest = self
                .high
                .get_mut(offset..offset + bytes)
                .ok_or_else(|| format!("access across HIGHRAM at {address:#010x}"))?;
            dest.copy_from_slice(&value.to_le_bytes()[..bytes]);
            return Ok(());
        }
        if (RAM_BASE..IMAGE_BASE).contains(&address) {
            let offset = (address - RAM_BASE) as usize;
            let dest = self
                .ram
                .get_mut(offset..offset + bytes)
                .ok_or_else(|| format!("Nano write crosses SYSRAM0 at {address:#010x}"))?;
            dest.copy_from_slice(&value.to_le_bytes()[..bytes]);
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
        let address = self.canonical_exclusive_address(address);
        self.exclusives[self.core.index()] = Some((address, size));
    }

    fn exclusive_store(&mut self, address: u32, size: u32) -> bool {
        let address = self.canonical_exclusive_address(address);
        let slot = &mut self.exclusives[self.core.index()];
        let success = *slot == Some((address, size));
        *slot = None;
        success
    }

    fn pending_exception(&mut self) -> Option<(u32, u8)> {
        if self.core != Core::A {
            return None;
        }
        self.latch_irq();
        self.nvic.best_pending()
    }

    fn exception_priority(&self, exception: u32) -> u8 {
        self.nvic.priority(exception)
    }

    fn exception_enter(&mut self, exception: u32) {
        if self.core == Core::A {
            self.nvic.enter(exception);
            self.advance_cycles(12);
        }
    }

    fn exception_return(&mut self, previous: u32, next: u32) {
        if self.core == Core::A {
            self.nvic.exit(previous, next);
            self.latch_irq();
        }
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
