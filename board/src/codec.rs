//! CS43131 control transactions and offline setup model. See docs/codec.md.

pub mod gain;
pub mod native;
pub mod receiver;
pub mod shutdown;
pub mod startup;

/// Seven-bit address. Stock passes the shifted write byte 0x66.
pub const ADDRESS: u8 = 0x33;

/// One attempted controller transfer, excluding the address byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer {
    Write([u8; 5]),
    Select([u8; 4]),
    ReadOne,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    AlreadyAttempted,
    TraceFull,
    Bus {
        index: usize,
    },
    MissingReply {
        register: u32,
    },
    Mismatch {
        register: u32,
        expected: u8,
        actual: u8,
    },
}

/// Synthetic successful replies for a 48 kHz mock setup, in wire order.
pub const MOCK_REPLIES_48K: [u8; 26] = [
    0x43, 0x13, 0x10, 0xfe, 0xff, 0xff, 0xaf, 4, 1, 0, 8, 0, 31, 0, 63, 0, 12, 10, 0, 0, 7, 15, 7,
    15, 2, 0xfe,
];

/// Scripted single-use bus. The transcript includes a failing transfer.
/// Supply the read bytes in order and optionally fail one zero-based transfer.
pub struct MockBus<'a> {
    replies: &'a [u8],
    fail_at: Option<usize>,
    trace: [Transfer; TRANSFERS],
    used: usize,
}

const POWER: u32 = 0x020000;
const ALL_DOWN: u8 = 0xfe;

// M0+157fa, followed by an additional explicit mute of both PCM paths.
// Keep stock's independent volumes, soft ramp and linked auto-mute.
const MUTE: &[(u32, u8)] = &[(0x090001, 0xff), (0x090002, 0xff), (0x090003, 0xac | 3)];

// M0+3eba..3f33. ASP is a clock input. Channel enables are separate
// from PDN_ASP, which stays asserted for this entire experiment.
/// 32-bit stereo ASP settings shared with the muted receiver probe.
pub const FORMAT: &[(u32, u8)] = &[
    (0x01000c, 4),
    (0x040010, 1),
    (0x040011, 0),
    (0x040012, 8),
    (0x040013, 0),
    (0x040014, 0x1f),
    (0x040015, 0),
    (0x040016, 0x3f),
    (0x040017, 0),
    (0x040018, 0x0c),
    (0x040019, 0x0a),
    (0x050000, 0),
    (0x050001, 0),
    (0x05000a, 7),
    (0x05000b, 15),
];

// Separate M0+1564a(48000) call repeats both channel writes.
const RATE: &[(u32, u8)] = &[(0x05000a, 7), (0x05000b, 15), (0x01000b, 2)];
const _: () = assert!(opendac::SAMPLE_RATE == 48_000);

// Three ID and two power reads, plus a write and a two-part read per entry.
const TRANSFERS: usize = 5 * 2 + 3 * (MUTE.len() + FORMAT.len() + RATE.len());

fn selector(register: u32) -> [u8; 4] {
    let [_, high, mid, low] = register.to_be_bytes();
    [high, mid, low, 1]
}

fn write_packet(register: u32, value: u8) -> [u8; 5] {
    let [high, mid, low, control] = selector(register);
    [high, mid, low, control, value]
}

impl<'a> MockBus<'a> {
    pub const fn new(replies: &'a [u8], fail_at: Option<usize>) -> Self {
        Self {
            replies,
            fail_at,
            trace: [Transfer::ReadOne; TRANSFERS],
            used: 0,
        }
    }

    pub fn trace(&self) -> &[Transfer] {
        &self.trace[..self.used]
    }

    fn transfer(&mut self, op: Transfer) -> Result<(), Error> {
        let index = self.used;
        *self.trace.get_mut(index).ok_or(Error::TraceFull)? = op;
        self.used += 1;
        if self.fail_at == Some(index) {
            return Err(Error::Bus { index });
        }
        Ok(())
    }

    fn expect(&mut self, register: u32, expected: u8, mask: u8) -> Result<(), Error> {
        self.transfer(Transfer::Select(selector(register)))?;
        self.transfer(Transfer::ReadOne)?;
        let (&actual, rest) = self
            .replies
            .split_first()
            .ok_or(Error::MissingReply { register })?;
        self.replies = rest;
        if actual & mask != expected {
            return Err(Error::Mismatch {
                register,
                expected,
                actual,
            });
        }
        Ok(())
    }

    fn program(&mut self, group: &[(u32, u8)]) -> Result<(), Error> {
        for &(register, value) in group {
            self.transfer(Transfer::Write(write_packet(register, value)))?;
        }
        for &(register, value) in group {
            self.expect(register, value, 0xff)?;
        }
        Ok(())
    }

    /// Check part ID and powered-down state, then model digital mute and
    /// 48 kHz framing with readback after each group. Stops at first error.
    /// Success only describes scripted replies. It cannot establish silence.
    pub fn prepare_48k(&mut self) -> Result<(), Error> {
        if self.used != 0 {
            return Err(Error::AlreadyAttempted);
        }
        self.expect(0x010000, 0x43, 0xff)?;
        self.expect(0x010001, 0x13, 0xff)?;
        self.expect(0x010002, 0x10, 0xf0)?;
        self.expect(POWER, ALL_DOWN, 0xff)?;
        self.program(MUTE)?;
        self.program(FORMAT)?;
        self.program(RATE)?;
        self.expect(POWER, ALL_DOWN, 0xff)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Transfer::*;

    use super::MOCK_REPLIES_48K as REPLIES;

    #[test]
    fn ordered_transfers_while_powered_down() {
        let mut bus = MockBus::new(&REPLIES, None);
        bus.prepare_48k().unwrap();
        assert_eq!(ADDRESS << 1, 0x66);
        let mut ops = bus.trace().iter().copied();
        for page_and_offset in [[1, 0], [1, 1], [1, 2], [2, 0]] {
            let [page, offset] = page_and_offset;
            assert_eq!(ops.next(), Some(Select([page, 0, offset, 1])));
            assert_eq!(ops.next(), Some(ReadOne));
        }
        let mute = [[9, 1, 255], [9, 2, 255], [9, 3, 175]];
        let format = [
            [1, 12, 4],
            [4, 16, 1],
            [4, 17, 0],
            [4, 18, 8],
            [4, 19, 0],
            [4, 20, 31],
            [4, 21, 0],
            [4, 22, 63],
            [4, 23, 0],
            [4, 24, 12],
            [4, 25, 10],
            [5, 0, 0],
            [5, 1, 0],
            [5, 10, 7],
            [5, 11, 15],
        ];
        let rate = [[5, 10, 7], [5, 11, 15], [1, 11, 2]];
        for group in [&mute[..], &format, &rate] {
            for &[page, offset, value] in group {
                assert_eq!(ops.next(), Some(Write([page, 0, offset, 1, value])));
            }
            for &[page, offset, _] in group {
                assert_eq!(ops.next(), Some(Select([page, 0, offset, 1])));
                assert_eq!(ops.next(), Some(ReadOne));
            }
        }
        assert_eq!(ops.next(), Some(Select([2, 0, 0, 1])));
        assert_eq!(ops.next(), Some(ReadOne));
        assert_eq!(ops.next(), None);
        assert_eq!(bus.prepare_48k(), Err(Error::AlreadyAttempted));
    }

    #[test]
    fn aborts_on_every_transfer_fault() {
        let mut success = MockBus::new(&REPLIES, None);
        success.prepare_48k().unwrap();
        for index in 0..success.trace().len() {
            let mut bus = MockBus::new(&REPLIES, Some(index));
            assert_eq!(bus.prepare_48k(), Err(Error::Bus { index }));
            assert_eq!(bus.prepare_48k(), Err(Error::AlreadyAttempted));
            assert_eq!(bus.trace(), &success.trace()[..=index]);
        }
    }

    #[test]
    fn requires_all_readbacks_before_proceeding() {
        let mut success = MockBus::new(&REPLIES, None);
        success.prepare_48k().unwrap();
        let reads = success
            .trace()
            .iter()
            .enumerate()
            .filter(|(_, op)| **op == ReadOne);
        for (reply, (index, _)) in reads.enumerate() {
            let mut short = MockBus::new(&REPLIES[..reply], None);
            assert!(matches!(
                short.prepare_48k(),
                Err(Error::MissingReply { .. })
            ));
            let mut bytes = REPLIES;
            bytes[reply] ^= 0x10; // Includes PDN_HP and the significant ID nibble.
            let mut bad = MockBus::new(&bytes, None);
            assert!(matches!(bad.prepare_48k(), Err(Error::Mismatch { .. })));
            for bus in [short, bad] {
                assert_eq!(bus.trace(), &success.trace()[..=index]);
            }
        }
        let mut reserved = REPLIES;
        reserved[2] |= 15;
        MockBus::new(&reserved, None).prepare_48k().unwrap();
    }
}
