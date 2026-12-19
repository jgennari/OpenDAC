//! Virtual Nano memory map and the peripherals used by the linked menu.

use std::collections::BTreeMap;

use echolab::ui::Event;

use super::{Bus, audio::Audio, sd::Sd};

mod input;
mod panel;
mod timer;

use input::Input;
use panel::{LINES, Panel};
use timer::Timer;

const RAM_BASE: u32 = 0x0300_0000;
const IMAGE_BASE: u32 = 0x0305_0000;
const RAM_BYTES: usize = (IMAGE_BASE - RAM_BASE) as usize;
const GPIO0: u32 = 0x4016_0000;
const GPIO0_DIR: u32 = GPIO0 + 4;
const GPIO0_INTEN: u32 = GPIO0 + 0x30;
const GPIO0_RAW: u32 = GPIO0 + 0x44;
const GPIO0_EOI: u32 = GPIO0 + 0x4c;
const GPIO0_INPUT: u32 = GPIO0 + 0x50;
const GPIO1: u32 = 0x4017_0000;
const GPIO1_INPUT: u32 = GPIO1 + 0x50;
const GPIO2_INPUT: u32 = 0x5003_0050;
const OLED_MUX: u32 = 0x5001_000c;
const CARD_DETECT: u32 = 1 << 11;
const ADC_DATA: u32 = 0x400d_0000;
const ADC_STATUS: u32 = ADC_DATA + 4;
const ADC_CTRL: u32 = ADC_DATA + 8;
const CYCLES_PER_INSTRUCTION: u64 = 2;
const CYCLES_PER_US: u64 = 48;

pub struct Board {
    rx: Vec<u8>,
    ram: Vec<u8>,
    registers: BTreeMap<u32, u32>,
    panel: Panel,
    input: Input,
    timer: Timer,
    cycles: u64,
    adc_control: u32,
    adc_sample: u16,
    card_present: bool,
    pub(super) sd: Sd,
    pub(super) audio: Audio,
}

impl Board {
    pub fn new(rx: &[u8]) -> Self {
        Self {
            rx: rx.to_vec(),
            ram: vec![0; RAM_BYTES],
            registers: BTreeMap::from([
                (OLED_MUX, 0x000f),
                (0x4018_0000, 0x4020),
                (0x4018_0004, 0x9501),
                (0x4018_0008, 1),
                (0x4018_0010, 1),
                (0x4018_0014, 0x0330),
                (0x4018_0018, 0x0100),
                (0x4018_0020, 0x1007),
                (0x4018_0054, 0x0bb8_ea60),
                (0x4018_0084, 0x005d),
                (0x4018_00c4, 1 << 1),
                (0x6008_0804, 1 << 1),
            ]),
            panel: Panel::default(),
            input: Input::default(),
            timer: Timer::default(),
            cycles: 0,
            adc_control: 0,
            adc_sample: 1023,
            card_present: false,
            sd: Sd::default(),
            audio: Audio::default(),
        }
    }

    /// Advance the 48 MHz peripheral clock by two cycles per guest instruction.
    /// This model approximates timing for polled devices and input debounce.
    pub fn tick(&mut self, instructions: u32) {
        let cycles = u64::from(instructions) * CYCLES_PER_INSTRUCTION;
        self.cycles += cycles;
        self.timer.tick(cycles);
        self.audio.tick(instructions);
        let present = self.sd.present();
        if self.card_present && !present && self.register(GPIO0_INTEN) & CARD_DETECT != 0 {
            self.registers
                .insert(GPIO0_RAW, self.register(GPIO0_RAW) | CARD_DETECT);
        }
        self.card_present = present;
    }

    pub fn input(&mut self, event: Event) {
        self.input.enqueue(event);
    }

    /// The last complete panel refresh, in upright 128×32 OLED page order.
    pub fn frame(&self) -> &[u8; 512] {
        &self.panel.frame
    }

    fn register(&self, address: u32) -> u32 {
        self.registers.get(&address).copied().unwrap_or_default()
    }

    fn gpio0_lines(&self) -> u32 {
        let drive_low = self.register(GPIO0_DIR) & !self.register(GPIO0);
        !drive_low & LINES
    }

    fn mmio_read(&mut self, address: u32) -> Result<u32, String> {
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
        let value = match address {
            GPIO0_INPUT => {
                self.panel.sample(self.gpio0_lines())
                    | if self.sd.present() { 0 } else { CARD_DETECT }
            }
            GPIO1_INPUT => self.register(GPIO1) & self.register(GPIO1 + 4),
            ADC_DATA => self.adc_sample.into(),
            ADC_STATUS => 0,
            ADC_CTRL => self.adc_control | if self.adc_control != 0 { 1 << 6 } else { 0 },
            0xe000_e010 | 0xe000_e014 | 0xe000_e018 => self.timer.read(address),
            0x6002_0000..=0x6002_0fff => self.sd.read(address),
            0x6008_0010 => 1 << 31, // DWC2 AHB idle. Reset and flush complete immediately.
            0x6008_002c => (1 << 16) | 64,
            0x6008_0040 => 0x4f54_280a,
            0x6008_0048 => 1 << 19,
            0x6008_004c => 308 << 16,
            0x6008_0050 => 1 << 25,
            0x6008_0808 => 3 << 1,
            0x6008_0918 => 64,
            _ if register_block(address) => self.register(address),
            _ => return Err(format!("unmapped Nano read at {address:#010x}")),
        };
        Ok(value)
    }

    fn mmio_write(&mut self, address: u32, value: u32) -> Result<(), String> {
        if self.audio.write(address, value) {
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
            ADC_CTRL => {
                self.adc_control = value & !(1 << 6);
                self.adc_sample = self.input.adc();
            }
            0xe000_e010 | 0xe000_e014 | 0xe000_e018 => self.timer.write(address, value),
            0xe000_ed0c if value >> 16 == 0x05fa && value & 4 != 0 => {
                return Err("Nano firmware requested a system reset".into());
            }
            0x6002_0000..=0x6002_0fff => self.sd.write(address, value),
            0x6008_0010 | 0x6008_0014 => {} // Reset/flush or acknowledge inactive IRQs.
            0x6008_0908 | 0x6008_0928 | 0x6008_0b08 => {
                self.registers
                    .insert(address, self.register(address) & !value);
            }
            0x6008_0900 | 0x6008_0920 | 0x6008_0b00 => {
                // Endpoint disable and set-NAK commands complete locally.
                let disable = value & (1 << 30) != 0;
                let set_nak = value & (1 << 27) != 0;
                let clear = (7 << 26) | (1 << 30) | (u32::from(disable) << 31);
                let interrupt = address + 8;
                let flags = (u32::from(disable) << 1) | (u32::from(set_nak) << 6);
                self.registers.insert(address, value & !clear);
                self.registers
                    .insert(interrupt, self.register(interrupt) | flags);
            }
            0x4018_0054 => {
                self.registers.insert(address, value);
            }
            0x4018_0000..=0x4018_0fff | 0x5001_0000..=0x5001_0fff => {
                // RK Nano clock/pad fields use write enables in the high half.
                let mask = value >> 16;
                self.registers
                    .insert(address, (self.register(address) & !mask) | (value & mask));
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
        0x6008_0000..=0x6008_3fff |
        0xe000_ed00..=0xe000_edff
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

impl Bus for Board {
    fn read(&mut self, address: u32, size: u32) -> Result<u32, String> {
        let bytes = access_size(address, size)?;
        if (RAM_BASE..IMAGE_BASE).contains(&address) {
            return memory_read(&self.ram, (address - RAM_BASE) as usize, bytes)
                .ok_or_else(|| format!("Nano read crosses SYSRAM0 at {address:#010x}"));
        }
        if (IMAGE_BASE..0x0309_0000).contains(&address) {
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
        if (RAM_BASE..IMAGE_BASE).contains(&address) {
            let offset = (address - RAM_BASE) as usize;
            let dest = self
                .ram
                .get_mut(offset..offset + bytes)
                .ok_or_else(|| format!("Nano write crosses SYSRAM0 at {address:#010x}"))?;
            dest.copy_from_slice(&value.to_le_bytes()[..bytes]);
            return Ok(());
        }
        if size != 4 || address & 3 != 0 {
            return Err(format!(
                "invalid Nano MMIO write of {size} bytes at {address:#010x}"
            ));
        }
        self.mmio_write(address, value)
    }
}
