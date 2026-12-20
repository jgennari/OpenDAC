//! Nano GPIO DAC control and I²S1 transmit FIFO.
use std::collections::{BTreeMap, VecDeque};

const GPIO_DATA: u32 = 0x5003_0000;
const GPIO_DIRECTION: u32 = GPIO_DATA + 4;
const GPIO_INPUT: u32 = GPIO_DATA + 0x50;
const DAC_WAKE: u32 = 1 << 2;
const POWER_HOLD: u32 = 1 << 6;
const SDA: u32 = 1 << 12;
const SCL: u32 = 1 << 13;

const TX_CONTROL: u32 = 0x4003_0000;
const RX_CONTROL: u32 = TX_CONTROL + 4;
const CLOCK: u32 = TX_CONTROL + 8;
const FIFO_LEVEL: u32 = TX_CONTROL + 0x0c;
const DMA: u32 = TX_CONTROL + 0x10;
const IRQ_CONTROL: u32 = TX_CONTROL + 0x14;
const IRQ_STATUS: u32 = TX_CONTROL + 0x18;
const TRANSFER: u32 = TX_CONTROL + 0x1c;
const CLEAR: u32 = TX_CONTROL + 0x20;
const TX_DATA: u32 = TX_CONTROL + 0x24;
const RX_DATA: u32 = TX_CONTROL + 0x28;

const FIFO_CAPACITY: usize = 32;
const TX_ENABLE: u32 = 1;
const TX_UNDERRUN: u32 = 1 << 1;
const CLEAR_TX_UNDERRUN: u32 = 1 << 2;
const INSTRUCTIONS_PER_FRAME: u64 = 24_000_000 / 48_000;

pub struct Audio {
    gpio_data: u32,
    gpio_direction: u32,
    dac: Dac,
    tx_control: u32,
    rx_control: u32,
    clock: u32,
    dma: u32,
    irq_control: u32,
    irq_status: u32,
    transfer: u32,
    fifo: VecDeque<u32>,
    elapsed: u64,
    pcm: Vec<i16>,
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            gpio_data: POWER_HOLD,
            gpio_direction: POWER_HOLD,
            dac: Dac::default(),
            tx_control: 0xf,
            rx_control: 0xf,
            clock: 0x1f1f,
            dma: 0x001f_0000,
            irq_control: 0,
            irq_status: 0,
            transfer: 0,
            fifo: VecDeque::with_capacity(FIFO_CAPACITY),
            elapsed: 0,
            pcm: Vec::new(),
        }
    }
}

impl Audio {
    fn master_pins(&self) -> u32 {
        (self.gpio_data & self.gpio_direction) | ((SDA | SCL) & !self.gpio_direction)
    }

    pub fn read(&mut self, address: u32) -> Option<u32> {
        Some(match address {
            GPIO_DATA => self.gpio_data,
            GPIO_DIRECTION => self.gpio_direction,
            GPIO_INPUT => self.master_pins() & !if self.dac.sda_low { SDA } else { 0 },
            TX_CONTROL => self.tx_control,
            RX_CONTROL => self.rx_control,
            CLOCK => self.clock,
            FIFO_LEVEL => self.fifo.len() as u32,
            DMA => self.dma,
            IRQ_CONTROL => self.irq_control,
            IRQ_STATUS => self.irq_status,
            TRANSFER => self.transfer,
            CLEAR | TX_DATA | RX_DATA => 0,
            _ => return None,
        })
    }

    pub fn write(&mut self, address: u32, value: u32) -> bool {
        match address {
            GPIO_DATA | GPIO_DIRECTION => {
                let before = self.master_pins();
                if address == GPIO_DATA {
                    self.gpio_data = value;
                } else {
                    self.gpio_direction = value;
                }
                let after = self.master_pins();
                if before & DAC_WAKE == 0 && after & DAC_WAKE != 0 {
                    self.dac = Dac {
                        suppress_done: self.dac.suppress_done,
                        suppressed: self.dac.suppressed,
                        ..Dac::default()
                    };
                }
                self.dac
                    .edge(before, after, self.gpio_direction & DAC_WAKE == 0);
            }
            TX_CONTROL => self.tx_control = value,
            RX_CONTROL => self.rx_control = value,
            CLOCK => self.clock = value,
            DMA => self.dma = value,
            IRQ_CONTROL => {
                if value & CLEAR_TX_UNDERRUN != 0 {
                    self.irq_status &= !TX_UNDERRUN;
                }
                self.irq_control = value & !CLEAR_TX_UNDERRUN;
            }
            TRANSFER => {
                if (self.transfer ^ value) & TX_ENABLE != 0 {
                    self.elapsed = 0;
                }
                self.transfer = value & 7;
            }
            CLEAR => {
                if value & TX_ENABLE != 0 {
                    self.fifo.clear();
                }
            }
            TX_DATA => {
                if self.fifo.len() < FIFO_CAPACITY {
                    self.fifo.push_back(value);
                }
            }
            FIFO_LEVEL | IRQ_STATUS | RX_DATA => {}
            _ => return false,
        }
        true
    }

    pub fn tick(&mut self, instructions: u32) {
        if self.transfer & TX_ENABLE == 0 {
            return;
        }
        self.elapsed += u64::from(instructions);
        let frames = self.elapsed / INSTRUCTIONS_PER_FRAME;
        self.elapsed %= INSTRUCTIONS_PER_FRAME;
        let available = self.fifo.len().div_ceil(2) as u64;
        for _ in 0..frames.min(available) {
            for _ in 0..2 {
                let sample = match self.fifo.pop_front() {
                    // Preserve the signed top bits of the firmware's 32-bit slot.
                    Some(word) => (word as i32 >> 16) as i16,
                    None => {
                        self.irq_status |= TX_UNDERRUN;
                        0
                    }
                };
                self.pcm.push(sample);
            }
        }
        if frames > available {
            self.irq_status |= TX_UNDERRUN;
        }
    }

    /// Return interleaved stereo PCM16 captured before codec gain and mute.
    pub(super) fn suppress_done(&mut self) {
        self.dac.suppress_done = true;
    }

    pub(super) fn suppressed(&self) -> u32 {
        self.dac.suppressed
    }

    pub fn drain(&mut self) -> Vec<i16> {
        std::mem::take(&mut self.pcm)
    }
}

const DAC_ADDRESS: u8 = 0x33;
const DAC_POWER: u32 = 0x020000;
const IRQ1: u32 = 0x0f0000;

#[derive(Clone, Copy, Default)]
enum Phase {
    #[default]
    Idle,
    Receive,
    Ack {
        accepted: bool,
    },
    Send {
        byte: u8,
    },
    MasterAck,
}

#[derive(Default)]
struct Dac {
    phase: Phase,
    sda_low: bool,
    nbits: u8,
    address_byte: bool,
    reading: bool,
    byte: u8,
    payload_bytes: u8,
    selector: u32,
    register: u32,
    values: BTreeMap<u32, u8>,
    power_down_done: bool,
    suppress_done: bool,
    suppressed: u32,
}

impl Dac {
    fn edge(&mut self, before: u32, after: u32, probe_only: bool) {
        let sda_high = after & SDA != 0;
        if before & after & SCL != 0 && (before ^ after) & SDA != 0 {
            self.sda_low = false;
            self.phase = if sda_high {
                Phase::Idle
            } else {
                Phase::Receive
            };
            self.address_byte = true;
            self.reading = false;
            self.nbits = 0;
            self.byte = 0;
            self.payload_bytes = 0;
            self.selector = 0;
        } else if before & SCL == 0 && after & SCL != 0 {
            self.rising(sda_high, probe_only || after & DAC_WAKE != 0);
        } else if before & SCL != 0 && after & SCL == 0 {
            self.falling(sda_high);
        }
    }

    fn rising(&mut self, sda_high: bool, awake: bool) {
        match self.phase {
            Phase::Receive => {
                self.nbits += 1;
                self.byte = (self.byte << 1) | u8::from(sda_high);
            }
            Phase::Ack { accepted } => self.sda_low = accepted && awake,
            Phase::Send { byte } => {
                self.sda_low = byte & (0x80 >> self.nbits) == 0;
                self.nbits += 1;
            }
            Phase::Idle | Phase::MasterAck => {}
        }
    }

    fn falling(&mut self, sda_high: bool) {
        self.sda_low = false;
        match self.phase {
            Phase::Receive if self.nbits == 8 => {
                let accepted = if self.address_byte {
                    self.reading = self.byte & 1 != 0;
                    self.byte >> 1 == DAC_ADDRESS
                } else {
                    self.receive_payload(self.byte);
                    true
                };
                self.nbits = 0;
                self.byte = 0;
                self.phase = Phase::Ack { accepted };
            }
            Phase::Ack { accepted } => {
                self.phase = if !accepted {
                    Phase::Idle
                } else if self.reading {
                    Phase::Send {
                        byte: self.read_register(),
                    }
                } else {
                    Phase::Receive
                };
                self.address_byte = false;
            }
            Phase::Send { .. } if self.nbits == 8 => self.phase = Phase::MasterAck,
            Phase::MasterAck => {
                self.phase = if sda_high {
                    Phase::Idle
                } else {
                    self.nbits = 0;
                    self.register = (self.register + 1) & 0xff_ffff;
                    Phase::Send {
                        byte: self.read_register(),
                    }
                };
            }
            _ => {}
        }
    }

    fn receive_payload(&mut self, byte: u8) {
        match self.payload_bytes {
            0..=2 => self.selector = (self.selector << 8) | u32::from(byte),
            3 => self.register = self.selector,
            _ => {
                if self.register == DAC_POWER && self.value(DAC_POWER) == 0xa6 && byte == 0xb6 {
                    if self.suppress_done {
                        self.suppressed = self.suppressed.saturating_add(1);
                    } else {
                        self.power_down_done = true;
                    }
                }
                self.values.insert(self.register, byte);
                self.register = (self.register + 1) & 0xff_ffff;
            }
        }
        self.payload_bytes = self.payload_bytes.saturating_add(1);
    }

    fn value(&self, address: u32) -> u8 {
        self.values.get(&address).copied().unwrap_or(match address {
            0x010000 => 0x43,
            0x010001 => 0x13,
            0x010002 => 0x10,
            0x010006 => 6,
            0x01000d => 3,
            DAC_POWER => 0xfe,
            0x05000b => 14,
            0x080000 => 0x30,
            0x090001 | 0x090002 => 0x78,
            0x090003 => 0xa8,
            0x0b0000 => 0x1e,
            0x0f0010 => 0xff,
            0x0f0011 => 0xf8,
            _ => 0,
        })
    }

    fn read_register(&mut self) -> u8 {
        if self.register == IRQ1 {
            let xtal_ready = if self.value(DAC_POWER) & 8 == 0 {
                0x10
            } else {
                0
            };
            let done = u8::from(std::mem::take(&mut self.power_down_done));
            xtal_ready | done
        } else {
            self.value(self.register)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive(audio: &mut Audio, low: u32) {
        let direction = audio.read(GPIO_DIRECTION).unwrap();
        assert!(audio.write(GPIO_DIRECTION, (direction & !(SCL | SDA)) | low));
    }

    fn start(audio: &mut Audio) {
        drive(audio, SDA);
        drive(audio, SDA | SCL);
    }

    fn stop(audio: &mut Audio) {
        drive(audio, SDA | SCL);
        drive(audio, SDA);
        drive(audio, 0);
        assert_eq!(audio.read(GPIO_INPUT).unwrap() & (SCL | SDA), SCL | SDA);
    }

    fn clock(audio: &mut Audio, low: u32) -> bool {
        drive(audio, SCL | low);
        drive(audio, low);
        let pins = audio.read(GPIO_INPUT).unwrap();
        assert_ne!(pins & SCL, 0);
        drive(audio, SCL | low);
        pins & SDA != 0
    }

    fn send(audio: &mut Audio, byte: u8) -> bool {
        for bit in (0..8).rev() {
            let high = byte & (1 << bit) != 0;
            assert_eq!(clock(audio, if high { 0 } else { SDA }), high);
        }
        !clock(audio, 0)
    }

    fn select(audio: &mut Audio, address: [u8; 3]) {
        start(audio);
        for byte in [0x66, address[0], address[1], address[2], 1] {
            assert!(send(audio, byte));
        }
    }

    fn read_register(audio: &mut Audio, address: [u8; 3]) -> u8 {
        select(audio, address);
        stop(audio);
        start(audio);
        assert!(send(audio, 0x67));
        let mut value = 0;
        for _ in 0..8 {
            value = (value << 1) | u8::from(clock(audio, 0));
        }
        assert!(clock(audio, 0));
        stop(audio);
        value
    }

    fn write_register(audio: &mut Audio, address: [u8; 3], value: u8) {
        select(audio, address);
        assert!(send(audio, value));
        stop(audio);
    }

    #[test]
    fn dac_probe_and_registers_share_gpio_with_controls() {
        let mut audio = Audio::default();
        let other_output = 1 << 7;
        audio.write(GPIO_DATA, POWER_HOLD | other_output);
        audio.write(GPIO_DIRECTION, POWER_HOLD | other_output);
        start(&mut audio);
        assert!(!send(&mut audio, 0x68));
        stop(&mut audio);
        start(&mut audio);
        assert!(send(&mut audio, 0x66));
        stop(&mut audio);
        audio.write(GPIO_DIRECTION, POWER_HOLD | DAC_WAKE | other_output);
        start(&mut audio);
        assert!(!send(&mut audio, 0x66));
        stop(&mut audio);
        audio.write(GPIO_DATA, POWER_HOLD | DAC_WAKE | other_output);
        assert_eq!(
            audio.read(GPIO_INPUT),
            Some(SCL | SDA | POWER_HOLD | DAC_WAKE | other_output)
        );
        for (i, id) in [0x43, 0x13, 0x10].into_iter().enumerate() {
            assert_eq!(read_register(&mut audio, [1, 0, i as u8]), id);
        }
        assert_eq!(read_register(&mut audio, [9, 0, 3]), 0xa8);
        write_register(&mut audio, [9, 0, 3], 0xab);
        assert_eq!(read_register(&mut audio, [9, 0, 3]), 0xab);
        audio.write(GPIO_DATA, POWER_HOLD | other_output);
        audio.write(GPIO_DATA, POWER_HOLD | DAC_WAKE | other_output);
        assert_eq!(read_register(&mut audio, [9, 0, 3]), 0xa8);
    }

    #[test]
    fn status_tracks_dac_power_sequence() {
        let mut audio = Audio::default();
        assert_eq!(read_register(&mut audio, [15, 0, 0]), 0);
        write_register(&mut audio, [2, 0, 0], 0xf6);
        assert_eq!(read_register(&mut audio, [15, 0, 0]), 0x10);
        write_register(&mut audio, [2, 0, 0], 0xa6);
        assert_eq!(read_register(&mut audio, [15, 0, 0]), 0x10);
        write_register(&mut audio, [2, 0, 0], 0xb6);
        assert_eq!(read_register(&mut audio, [15, 0, 0]), 0x11);
        assert_eq!(read_register(&mut audio, [15, 0, 0]), 0x10);
        assert_eq!(read_register(&mut audio, [15, 0, 1]), 0);
    }

    #[test]
    fn stereo_fifo_drains_on_instruction_clock() {
        let mut audio = Audio::default();
        for _ in 0..16 {
            audio.write(TX_DATA, 0x1234_5678);
            audio.write(TX_DATA, 0x8765_4321);
        }
        audio.write(TX_DATA, 0);
        assert_eq!(audio.read(FIFO_LEVEL), Some(32));
        audio.tick(500);
        assert!(audio.drain().is_empty());

        audio.write(TRANSFER, 1);
        for _ in 0..7 {
            audio.tick(64);
        }
        audio.tick(51);
        assert_eq!(audio.read(FIFO_LEVEL), Some(32));
        audio.tick(1);
        assert_eq!(audio.read(FIFO_LEVEL), Some(30));
        assert_eq!(audio.drain(), [0x1234, 0x8765_u16 as i16]);
        assert!(audio.drain().is_empty());
        audio.tick(7500);
        assert_eq!(audio.drain().len(), 30);
        assert_eq!(audio.read(IRQ_STATUS), Some(0));
        audio.tick(500);
        assert_eq!(audio.read(IRQ_STATUS), Some(TX_UNDERRUN));
        audio.write(TRANSFER, 0);
        audio.write(CLEAR, 1);
        audio.write(IRQ_CONTROL, CLEAR_TX_UNDERRUN);
        assert_eq!(audio.read(CLEAR), Some(0));
        assert_eq!(audio.read(FIFO_LEVEL), Some(0));
        assert_eq!(audio.read(IRQ_STATUS), Some(0));
    }
}
