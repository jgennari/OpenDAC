//! Read-only digital observations. USB presence and GPIO levels are not charge states.
use super::{Report, VERSION, has_zero_padding, header, sequence};

pub const OPCODE: u8 = 0x1d;

pub fn request(seq: u16) -> Report {
    header(OPCODE, seq)
}

#[derive(Clone, Copy, Debug, Default)]
struct Sample {
    at: u64,
    raw: u16,
    gpio: bool,
    valid: bool,
}

#[derive(Default)]
pub struct Log {
    latest: Sample,
    detached: Sample,
    count: u32,
    edges: u32,
    pins: Option<(bool, bool)>,
}

impl Log {
    pub fn observe(&mut self, sample: Option<(u16, u64)>, usb: bool, gpio: bool) {
        if self.pins.is_some_and(|(was, _)| was != usb) {
            self.edges = self.edges.wrapping_add(1);
        }
        self.pins = Some((usb, gpio));
        if let Some((raw, at)) = sample.filter(|(raw, _)| *raw <= 1023) {
            self.count = self.count.wrapping_add(1);
            self.latest = Sample {
                at,
                raw,
                gpio,
                valid: true,
            };
            if !usb {
                self.detached = self.latest;
            }
        }
    }

    pub fn response(&self, req: &Report, now_us: u64) -> Option<Report> {
        if req[..2] != [VERSION, OPCODE] || !has_zero_padding(req, 4) {
            return None;
        }
        let mut out = header(OPCODE | 0x80, sequence(req));
        out[4..8].copy_from_slice(b"BAT1");
        if let Some((usb, gpio)) = self.pins {
            out[8] = 4 | u8::from(usb) | (u8::from(gpio) << 1);
        }
        out[12..16].copy_from_slice(&self.count.to_le_bytes());
        out[16..20].copy_from_slice(&self.edges.to_le_bytes());
        for (dst, s) in out[20..44]
            .chunks_exact_mut(12)
            .zip([self.latest, self.detached])
        {
            if s.valid {
                let scaled = (u32::from(s.raw) * 5000 / 1024) as u16;
                let age = (now_us.saturating_sub(s.at) / 1000).min(u64::from(u32::MAX)) as u32;
                dst[0] = 1;
                dst[1] = u8::from(s.gpio);
                dst[2..4].copy_from_slice(&s.raw.to_le_bytes());
                dst[4..6].copy_from_slice(&scaled.to_le_bytes());
                dst[8..12].copy_from_slice(&age.to_le_bytes());
            }
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_battery_snapshot_retains_detached_sample() {
        let mut log = Log::default();
        let mut req = request(0x2345);
        let empty = log.response(&req, 0).unwrap();
        assert_eq!(&empty[..8], b"\x01\x9d\x45\x23BAT1");
        assert_eq!(&empty[8..], &[0; 56]);
        log.observe(Some((706, 1000)), false, true);
        log.observe(None, true, false);
        log.observe(Some((707, 32000)), true, false);
        log.observe(Some((1024, 34000)), true, false);
        let r = log.response(&req, 36000).unwrap();
        assert_eq!((r[8], r[12], r[16]), (5, 2, 1));
        assert_eq!(&r[20..26], &[1, 0, 195, 2, 124, 13]);
        assert_eq!(&r[32..38], &[1, 1, 194, 2, 119, 13]);
        assert_eq!((r[28], r[40]), (4, 35));
        assert_eq!(&log.response(&req, u64::MAX).unwrap()[28..32], &[255; 4]);
        for i in (0..2).chain(4..64) {
            req[i] ^= 1;
            assert!(log.response(&req, 0).is_none());
            req[i] ^= 1;
        }
    }
}
