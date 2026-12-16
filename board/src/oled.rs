//! Offline model of the Echo Nano 1.6.0 OLED writes. See docs/oled.md.
//!
//! No pin, reset, power or timing setup. There is no default panel profile.

use echolab::ui::Framebuffer;

/// Seven-bit address. The stock writer puts 0x78 on the wire for writes.
pub const ADDRESS: u8 = 0x3c;

/// One complete addressed write per call, including the leading control byte.
/// A transport must preserve byte order and finish consuming the slice before
/// returning. The longest payload is 129 bytes, including the control byte.
pub trait Transport {
    type Error;

    fn write(&mut self, address: u8, bytes: &[u8]) -> Result<(), Self::Error>;
}

/// Explicit assumption about stock configuration byte 0x0300_d3b6.
/// These are software branches, not identified controller models.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StockProfile {
    /// Nonzero flag, A1/C8 scan, pages 0 through 3.
    Pages0To3,
    /// Zero flag, A0/C0 scan, pages 2 through 5.
    Pages2To5,
}

/// Indices with known initialization values in both stock branches.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Brightness {
    Level0,
    Level1,
    Level2,
    Level3,
    Level4,
}

fn command<T: Transport>(bus: &mut T, byte: u8) -> Result<(), T::Error> {
    bus.write(ADDRESS, &[0x00, byte])
}

impl StockProfile {
    /// Emit just the configuration writes following the stock reset and read.
    /// Includes charge pump and display enable. Only model this sequence for a
    /// matching, reset panel. A failed sequence leaves configuration unknown.
    pub fn configure_after_reset<T: Transport>(
        self,
        bus: &mut T,
        brightness: Brightness,
    ) -> Result<(), T::Error> {
        // Module 4 +0x744. Arguments are separate writes, like the commands.
        let (contrast, segment, mux, scan, offset) = match self {
            Self::Pages0To3 => (5 + 16 * brightness as u8, 0xa1, 0x1f, 0xc8, 0x10),
            Self::Pages2To5 => (
                [0x0a, 0x24, 0x61, 0xf5, 0xff][brightness as usize],
                0xa0,
                0x3f,
                0xc0,
                0,
            ),
        };
        for byte in [
            0xae, 0x00, 0x10, 0x40, 0xb0, 0x81, contrast, segment, 0xa6, 0x23, 0x07, 0xa8, mux,
            scan, 0xd3, offset, 0xd5, 0x80, 0xd9, 0xf1, 0xda, 0x02, 0xdb, 0x30, 0x8d, 0x14, 0xaf,
        ] {
            command(bus, byte)?;
        }
        Ok(())
    }

    /// Refresh an already configured panel in page addressing mode.
    /// Uses the resident 128-column writer at 0x0306_850e for rows 0..32.
    /// On error some pages may already be visible. A new flush readdresses all four.
    pub fn flush<T: Transport>(self, bus: &mut T, frame: &Framebuffer) -> Result<(), T::Error> {
        let first = match self {
            Self::Pages0To3 => 0xb0,
            Self::Pages2To5 => 0xb2,
        };
        let mut packet = [0; 129];
        packet[0] = 0x40;
        for page in 0..4 {
            command(bus, 0x10)?;
            command(bus, 0x00)?;
            command(bus, first + page)?;
            for (x, byte) in packet[1..].iter_mut().enumerate() {
                *byte = 0;
                for bit in 0..8 {
                    let y = usize::from(page) * 8 + bit;
                    *byte |= u8::from(frame.pixel(x, y)) << bit;
                }
            }
            bus.write(ADDRESS, &packet)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use echolab::ui::Ui;
    use std::vec::Vec;

    #[derive(Default)]
    struct Mock {
        writes: Vec<Vec<u8>>,
        fail_at: Option<usize>,
    }

    impl Transport for Mock {
        type Error = usize;

        fn write(&mut self, address: u8, bytes: &[u8]) -> Result<(), Self::Error> {
            assert_eq!(address, 0x3c);
            let index = self.writes.len();
            self.writes.push(bytes.to_vec());
            if self.fail_at == Some(index) {
                return Err(index);
            }
            Ok(())
        }
    }

    #[test]
    fn configuration_matches_both_stock_branches() {
        for (profile, expected) in [
            (
                StockProfile::Pages0To3,
                "ae 00 10 40 b0 81 25 a1 a6 23 07 a8 1f c8 d3 10 d5 80 d9 f1 da 02 db 30 8d 14 af",
            ),
            (
                StockProfile::Pages2To5,
                "ae 00 10 40 b0 81 61 a0 a6 23 07 a8 3f c0 d3 00 d5 80 d9 f1 da 02 db 30 8d 14 af",
            ),
        ] {
            let mut bus = Mock::default();
            profile
                .configure_after_reset(&mut bus, Brightness::Level2)
                .unwrap();
            let commands: Vec<_> = expected
                .split_whitespace()
                .map(|hex| [0, u8::from_str_radix(hex, 16).unwrap()])
                .collect();
            assert_eq!(bus.writes, commands);
        }
    }

    #[test]
    fn contrast_follows_the_selected_profile() {
        for (level, low_pages, high_pages) in [
            (Brightness::Level0, 0x05, 0x0a),
            (Brightness::Level1, 0x15, 0x24),
            (Brightness::Level2, 0x25, 0x61),
            (Brightness::Level3, 0x35, 0xf5),
            (Brightness::Level4, 0x45, 0xff),
        ] {
            for (profile, expected) in [
                (StockProfile::Pages0To3, low_pages),
                (StockProfile::Pages2To5, high_pages),
            ] {
                let mut bus = Mock::default();
                profile.configure_after_reset(&mut bus, level).unwrap();
                assert_eq!(bus.writes[6], [0, expected]);
            }
        }
    }

    #[test]
    fn both_mappings_preserve_every_home_pixel_and_clear_to_black() {
        let mut frame = Framebuffer::default();
        Ui::default().render(&mut frame);
        assert_ne!(frame, Framebuffer::default());
        for (profile, first) in [
            (StockProfile::Pages0To3, 0xb0),
            (StockProfile::Pages2To5, 0xb2),
        ] {
            let mut bus = Mock::default();
            profile.flush(&mut bus, &frame).unwrap();
            assert_eq!(bus.writes.len(), 16);
            for (page, writes) in bus.writes.chunks_exact(4).enumerate() {
                assert_eq!(writes[0], [0, 0x10]);
                assert_eq!(writes[1], [0, 0]);
                assert_eq!(writes[2], [0, first + page as u8]);
                assert_eq!(writes[3].len(), 129);
                assert_eq!(writes[3][0], 0x40);
            }
            for y in 0..32 {
                let data = &bus.writes[4 * (y / 8) + 3];
                for x in 0..128 {
                    assert_eq!(data[x + 1] & (1 << (y % 8)) != 0, frame.pixel(x, y));
                }
            }
            bus.writes.clear();
            profile.flush(&mut bus, &Framebuffer::default()).unwrap();
            for writes in bus.writes.chunks_exact(4) {
                assert_eq!(writes[3][1..], [0; 128]);
            }
        }
    }

    #[test]
    fn first_error_stops_commands_and_data() {
        let profile = StockProfile::Pages2To5;
        for index in 0..16 {
            let mut bus = Mock {
                fail_at: Some(index),
                ..Mock::default()
            };
            assert_eq!(profile.flush(&mut bus, &Framebuffer::default()), Err(index));
            assert_eq!(bus.writes.len(), index + 1);
        }
        let mut bus = Mock {
            fail_at: Some(6),
            ..Mock::default()
        };
        assert_eq!(
            profile.configure_after_reset(&mut bus, Brightness::Level4),
            Err(6)
        );
        assert_eq!(bus.writes.len(), 7);
    }
}
