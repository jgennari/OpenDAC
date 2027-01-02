//! Polled I²C1 transfers used by retail firmware. See docs/hardware/audio-bus.md.
use super::Board;
pub(super) const BASE: u32 = 0x4005_0000;
pub(super) const END: u32 = BASE + 0x21c;
const IPD: u32 = BASE + 0x1c;
const NACK: u32 = 1 << 6;
impl Board {
    pub(super) fn i2c_write(&mut self, address: u32, value: u32) {
        if address == IPD {
            self.registers.insert(IPD, self.register(IPD) & !value);
            return;
        }
        self.registers.insert(address, value);
        let event = match address - BASE {
            0 if value & 9 == 9 => 1 << 4,
            0 if value & 17 == 17 => 1 << 5,
            0x10 if (1..=32).contains(&value) => {
                let mut bytes = [0; 32];
                for (i, word) in bytes.chunks_exact_mut(4).enumerate() {
                    word.copy_from_slice(&self.register(BASE + 0x100 + 4 * i as u32).to_le_bytes())
                }
                if bytes[0] == 0x66 {
                    self.audio.codec_tx(&bytes[1..value as usize]);
                    1 << 2
                } else {
                    NACK
                }
            }
            0x14 if value == 1 && self.register(BASE + 8) & 0xff == 0x67 => {
                let byte = self.audio.codec_rx();
                self.registers.insert(BASE + 0x200, u32::from(byte));
                1 << 3
            }
            0x10 | 0x14 => NACK,
            _ => return,
        };
        self.registers.insert(IPD, self.register(IPD) | event);
    }
}
