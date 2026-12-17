use super::word;

const MAX_UNITS: usize = 255;
pub(super) const MAX_UTF8_BYTES: usize = 3 * MAX_UNITS;
const UNITS_PER_SLOT: usize = 13;
const MAX_SLOTS: usize = MAX_UNITS.div_ceil(UNITS_PER_SLOT);

pub(super) struct LongName {
    units: [u16; MAX_SLOTS * UNITS_PER_SLOT],
    slots: u8,
    remaining: u8,
    checksum: u8,
}

impl LongName {
    pub(super) fn new() -> Self {
        Self {
            units: [0; MAX_SLOTS * UNITS_PER_SLOT],
            slots: 0,
            remaining: 0,
            checksum: 0,
        }
    }

    pub(super) fn clear(&mut self) {
        self.slots = 0;
    }

    pub(super) fn push(&mut self, slot: &[u8]) {
        let order = slot[0] & 0x1f;
        if slot[0] & 0xa0 != 0
            || !(1..=MAX_SLOTS as u8).contains(&order)
            || slot[12] != 0
            || word(slot, 26) != 0
        {
            self.clear();
            return;
        }
        if slot[0] & 0x40 != 0 {
            self.slots = order;
            self.remaining = order;
            self.checksum = slot[13];
        }
        if self.slots == 0 || self.remaining != order || self.checksum != slot[13] {
            self.clear();
            return;
        }
        let first = (usize::from(order) - 1) * UNITS_PER_SLOT;
        let offsets = (1..11).chain(14..26).chain(28..32).step_by(2);
        for (unit, offset) in self.units[first..][..UNITS_PER_SLOT]
            .iter_mut()
            .zip(offsets)
        {
            *unit = word(slot, offset);
        }
        self.remaining -= 1;
    }

    pub(super) fn finish(&mut self, alias: &[u8], utf8: &mut [u8; MAX_UTF8_BYTES]) -> usize {
        let slots = self.slots;
        self.clear();
        if slots == 0 || self.remaining != 0 || checksum(alias) != self.checksum {
            return 0;
        }
        let units = &self.units[..usize::from(slots) * UNITS_PER_SLOT];
        let len = units
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(units.len());
        if !(1..=MAX_UNITS).contains(&len)
            || len.div_ceil(UNITS_PER_SLOT) != usize::from(slots)
            || units
                .get(len + 1..)
                .is_some_and(|tail| tail.iter().any(|&unit| unit != 0xffff))
        {
            return 0;
        }
        let mut written = 0;
        for decoded in char::decode_utf16(units[..len].iter().copied()) {
            let Ok(ch) = decoded else { return 0 };
            if ch.is_control()
                || matches!(
                    ch,
                    '\u{ffff}' | '"' | '*' | '/' | ':' | '<' | '>' | '?' | '\\' | '|'
                )
            {
                return 0;
            }
            written += ch.encode_utf8(&mut utf8[written..]).len();
        }
        let name = core::str::from_utf8(&utf8[..written]).unwrap();
        if matches!(name, "." | "..") {
            return 0;
        }
        written
    }
}

pub(super) fn checksum(alias: &[u8]) -> u8 {
    alias
        .iter()
        .fold(0u8, |sum, &byte| sum.rotate_right(1).wrapping_add(byte))
}
