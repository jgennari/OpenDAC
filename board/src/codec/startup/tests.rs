use super::{Error, Failure, Phase, Verify, start, start_with_report};
use crate::codec::Transfer;
use crate::codec::shutdown::{Io, Shutdown, State};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Isolate,
    Clocks,
    Supplies,
    Write([u8; 5]),
    Select([u8; 4]),
    Read(u8),
    Wait(u32),
}

use Op::*;

const STARTUP: &[Op] = &[
    Isolate,
    Clocks,
    Select([1, 0, 0, 1]),
    Read(0x43),
    Select([1, 0, 1, 1]),
    Read(0x13),
    Select([1, 0, 2, 1]),
    Read(0x12),
    Select([11, 0, 0, 1]),
    Read(0x1f),
    Select([9, 0, 3, 1]),
    Read(0xaf),
    Select([8, 0, 0, 1]),
    Read(0x10),
    Select([9, 0, 1, 1]),
    Read(0x78),
    Select([9, 0, 2, 1]),
    Read(0x78),
    Select([2, 0, 0, 1]),
    Read(0xb6),
    Supplies,
    Select([15, 0, 0, 1]),
    Read(0x10),
    Write([1, 0, 0x10, 1, 0x99]),
    Write([8, 0, 0x32, 1, 0x20]),
    Select([9, 0, 3, 1]),
    Read(0xaf),
    Select([2, 0, 0, 1]),
    Read(0xb6),
    Write([2, 0, 0, 1, 0xa6]),
    Select([2, 0, 0, 1]),
    Read(0xa6),
    Wait(12_000),
    Write([8, 0, 0x32, 1, 0x00]),
    Write([1, 0, 0x10, 1, 0x00]),
    Select([2, 0, 0, 1]),
    Read(0xa6),
    Select([9, 0, 3, 1]),
    Read(0xaf),
    Select([15, 0, 0, 1]),
    Read(0),
];

const SHUTDOWN: &[Op] = &[
    Isolate,
    Select([1, 0, 0, 1]),
    Read(0x43),
    Select([1, 0, 1, 1]),
    Read(0x13),
    Select([1, 0, 2, 1]),
    Read(0x12),
    Select([2, 0, 0, 1]),
    Read(0xa6),
    Write([1, 0, 0x10, 1, 0x99]),
    Write([8, 0, 0x46, 1, 0x21]),
    Select([9, 0, 3, 1]),
    Read(0xaf),
    Write([9, 0, 3, 1, 0xaf]),
    Select([9, 0, 3, 1]),
    Read(0xaf),
    Wait(150_000),
    Select([15, 0, 0x10, 1]),
    Read(0x87),
    Write([15, 0, 0x10, 1, 0x86]),
    Select([15, 0, 0x10, 1]),
    Read(0x86),
    Select([15, 0, 0, 1]),
    Read(0),
    Select([15, 0, 0, 1]),
    Read(0),
    Select([9, 0, 3, 1]),
    Read(0xaf),
    Select([2, 0, 0, 1]),
    Read(0xa6),
    Write([2, 0, 0, 1, 0xb6]),
    Select([2, 0, 0, 1]),
    Read(0xb6),
    Wait(8_000),
    Select([15, 0, 0, 1]),
    Read(1),
    Select([9, 0, 3, 1]),
    Read(0xaf),
    Select([2, 0, 0, 1]),
    Read(0xb6),
    Write([2, 0, 0, 1, 0xf6]),
    Select([2, 0, 0, 1]),
    Read(0xf6),
    Write([15, 0, 0x10, 1, 0x87]),
    Select([15, 0, 0x10, 1]),
    Read(0x87),
];

#[derive(Default)]
struct Script {
    next: usize,
    fail_at: Option<usize>,
    override_read: Option<(usize, u8)>,
}

impl Script {
    fn expected(&self) -> Op {
        STARTUP
            .iter()
            .chain(SHUTDOWN)
            .copied()
            .nth(self.next)
            .unwrap()
    }

    fn step(&mut self, op: Op) -> Result<(), usize> {
        assert_eq!(op, self.expected(), "step {}", self.next);
        let index = self.next;
        self.next += 1;
        if self.fail_at == Some(index) {
            return Err(index);
        }
        Ok(())
    }
}

impl Io for Script {
    type Error = usize;

    fn verify_output_isolated(&mut self) -> Result<(), usize> {
        self.step(Isolate)
    }

    fn write(&mut self, address: u8, bytes: &[u8]) -> Result<(), usize> {
        assert_eq!(address, 0x33);
        let op = match bytes {
            [a, b, c, d] => Select([*a, *b, *c, *d]),
            [a, b, c, d, e] => Write([*a, *b, *c, *d, *e]),
            _ => panic!("unexpected transfer length"),
        };
        self.step(op)
    }

    fn read_one(&mut self, address: u8) -> Result<u8, usize> {
        assert_eq!(address, 0x33);
        let Read(value) = self.expected() else {
            panic!("unexpected read at step {}", self.next);
        };
        let value_on_bus = match self.override_read {
            Some((index, override_value)) if index == self.next => override_value,
            _ => value,
        };
        self.step(Read(value))?;
        Ok(value_on_bus)
    }

    fn wait_us(&mut self, minimum_us: u32) -> Result<(), usize> {
        self.step(Wait(minimum_us))
    }
}

impl Verify for Script {
    fn verify_pcm_clocks(&mut self) -> Result<(), usize> {
        self.step(Clocks)
    }

    fn verify_external_supplies(&mut self) -> Result<(), usize> {
        self.step(Supplies)
    }
}

#[test]
fn starts_muted_then_accepts_shutdown_on_the_same_bus() {
    let mut io = Script::default();
    start(&mut io).unwrap();
    assert_eq!(io.next, STARTUP.len());
    let mut shutdown = Shutdown::new(io);
    shutdown.run().unwrap();
    assert_eq!(shutdown.state(), State::PcmDown);
}

#[test]
fn stops_after_a_failure_at_every_step() {
    for (index, op) in STARTUP.iter().enumerate() {
        let mut io = Script {
            fail_at: Some(index),
            ..Script::default()
        };
        let phase = match index {
            0..=22 => Phase::Preflight,
            23..=28 => Phase::PopFreeSetup,
            29..=32 => Phase::HeadphonePowerUp,
            33..=34 => Phase::RestoreDefaults,
            _ => Phase::FinalChecks,
        };
        let error = match op {
            Isolate => Error::Isolation(index),
            Clocks => Error::Clocks(index),
            Supplies => Error::ExternalSupplies(index),
            Wait(minimum_us) => Error::Wait {
                minimum_us: *minimum_us,
                source: index,
            },
            Select(bytes) => Error::Bus {
                transfer: Transfer::Select(*bytes),
                source: index,
            },
            Write(bytes) => Error::Bus {
                transfer: Transfer::Write(*bytes),
                source: index,
            },
            Read(_) => Error::Bus {
                transfer: Transfer::ReadOne,
                source: index,
            },
        };
        assert_eq!(start_with_report(&mut io), Err(Failure { phase, error }));
        assert_eq!(io.next, index + 1);
    }
}

#[test]
fn rejects_bad_entries_and_bad_final_readback() {
    let cases = [
        (3, 0x44), // Wrong device ID.
        (5, 0x12),
        (7, 0x02),
        (9, 0x1e),  // External mode missing.
        (9, 0x1d),  // High-voltage mode missing.
        (11, 0xae), // One PCM channel unmuted.
        (11, 0xad),
        (13, 0x20), // Full scale above 1 V.
        (13, 0x11), // Boost selected.
        (13, 0x18), // Analog bypass selected.
        (15, 0x77), // One PCM channel too loud.
        (17, 0x00),
        (19, 0xa6), // HP already active.
        (19, 0xf6), // ASP powered down.
        (19, 0x96), // DSD powered up.
        (19, 0x36), // XSP powered up.
        (26, 0xae), // Mute lost before HP power-up.
        (28, 0xfe), // Power changed before HP power-up.
        (31, 0xb6), // HP power write had no effect.
        (36, 0xf6), // Power changed during startup.
        (38, 0xae), // Mute lost during startup.
    ];

    for (index, actual) in cases {
        let mut io = Script {
            override_read: Some((index, actual)),
            ..Script::default()
        };
        assert!(
            matches!(start(&mut io), Err(Error::RegisterMismatch { actual: value, .. }) if value == actual)
        );
        assert_eq!(io.next, index + 1);
    }
}

#[test]
fn rejects_sticky_clock_errors_before_and_after_power_up() {
    for index in [22, 40] {
        for status in [0x08, 0x02] {
            let mut io = Script {
                override_read: Some((index, status)),
                ..Script::default()
            };
            assert_eq!(start(&mut io), Err(Error::ClockFault(status)));
            assert_eq!(io.next, index + 1);
        }
    }
}
