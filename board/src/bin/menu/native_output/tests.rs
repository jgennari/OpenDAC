use super::*;
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Write(u32, u8),
    Read(u32, Result<u8, u8>),
    Wait(Result<(), u8>),
}

use Step::{Read, Wait, Write};

const CLEAN_STOP: [Step; 15] = [
    Write(MASK1, 0xe6),
    Read(MASK1, Ok(0xe6)),
    Read(STATUS1, Ok(0x11)), // Discard the old completion.
    Read(STATUS1, Ok(0x10)),
    Read(MUTE, Ok(MUTED)),
    Read(POWER, Ok(0xa6)),
    Write(POWER, 0xb6),
    Read(POWER, Ok(0xb6)),
    Wait(Ok(())),
    Read(STATUS1, Ok(0x10)),
    Read(STATUS2, Ok(0)),
    Read(MUTE, Ok(MUTED)),
    Read(POWER, Ok(0xb6)),
    Write(POWER, 0xf6),
    Read(POWER, Ok(0xf6)),
];

struct Script {
    steps: VecDeque<Step>,
    selected: u32,
}

impl Io for Script {
    type Error = u8;

    fn verify_output_isolated(&mut self) -> Result<(), u8> {
        unreachable!("the playback policy has no isolation handshake");
    }

    fn write(&mut self, address: u8, bytes: &[u8]) -> Result<(), u8> {
        assert_eq!(address, ADDRESS);
        let [high, mid, low, 1, rest @ ..] = bytes else {
            panic!("unexpected codec write {bytes:?}");
        };
        self.selected = u32::from_be_bytes([0, *high, *mid, *low]);
        if let [value] = rest {
            assert_eq!(self.steps.pop_front(), Some(Write(self.selected, *value)));
        } else {
            assert!(rest.is_empty());
        }
        Ok(())
    }

    fn read_one(&mut self, address: u8) -> Result<u8, u8> {
        assert_eq!(address, ADDRESS);
        match self.steps.pop_front() {
            Some(Read(register, result)) if register == self.selected => result,
            other => panic!(
                "unexpected codec read {:#x}, expected {other:?}",
                self.selected
            ),
        }
    }

    fn wait_us(&mut self, minimum_us: u32) -> Result<(), u8> {
        assert_eq!(minimum_us, 100_000);
        match self.steps.pop_front() {
            Some(Wait(result)) => result,
            other => panic!("unexpected guard, expected {other:?}"),
        }
    }
}

fn run(steps: &[Step]) -> (Result<(), u8>, bool) {
    let mut io = Script {
        steps: steps.iter().copied().collect(),
        selected: 0,
    };
    let mut timed = false;
    let result = power_down_hp(&mut io, &mut timed);
    assert!(io.steps.is_empty(), "unconsumed evidence {:?}", io.steps);
    (result, timed)
}

#[test]
fn full_guard_and_readbacks_required_with_or_without_completion() {
    assert_eq!(run(&CLEAN_STOP), (Ok(()), true));
    let mut confirmed = CLEAN_STOP;
    confirmed[9] = Read(STATUS1, Ok(0x11));
    assert_eq!(run(&confirmed), (Ok(()), false));
}

#[test]
fn incomplete_or_faulted_evidence_stops_at_the_first_failure() {
    for (at, step, fault, timed) in [
        (2, Read(STATUS1, Ok(0x12)), XTAL, false),
        (3, Read(STATUS1, Ok(0x11)), SHUTDOWN, false),
        (7, Read(POWER, Ok(0xa6)), CODEC, false),
        (8, Wait(Err(24)), 24, false), // Transport service during the guard.
        (9, Read(STATUS1, Err(61)), 61, false),
        (9, Read(STATUS1, Ok(0x00)), PDN_STATUS, false),
        (9, Read(STATUS1, Ok(0x01)), PDN_STATUS, false),
        (9, Read(STATUS1, Ok(0x90)), PDN_STATUS, false),
        (9, Read(STATUS1, Ok(0x13)), XTAL, false),
        (10, Read(STATUS2, Ok(1)), ASP, true),
        (11, Read(MUTE, Ok(0xaa)), CODEC, true),
        (12, Read(POWER, Ok(0xa6)), CODEC, true),
        (14, Read(POWER, Ok(0xb6)), CODEC, true),
    ] {
        let mut steps = CLEAN_STOP;
        steps[at] = step;
        assert_eq!(run(&steps[..=at]), (Err(fault), timed), "{step:?}");
    }
}
