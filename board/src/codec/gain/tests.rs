use super::*;
use Transfer::{ReadOne, Select, Write};

const TRACE: [Transfer; 14] = [
    Select([9, 0, 3, 1]),
    ReadOne,
    Select([2, 0, 0, 1]),
    ReadOne,
    Write([9, 0, 1, 1, 0x78]),
    Write([9, 0, 2, 1, 0x78]),
    Select([9, 0, 1, 1]),
    ReadOne,
    Select([9, 0, 2, 1]),
    ReadOne,
    Select([9, 0, 3, 1]),
    ReadOne,
    Select([2, 0, 0, 1]),
    ReadOne,
];
const REPLIES: [u8; 6] = [0xaf, 0x10, 0x78, 0x78, 0xab, 0x10];

#[derive(Default)]
struct Bus {
    transfers: usize,
    reads: usize,
    fail_at: Option<usize>,
    replies: Option<[u8; REPLIES.len()]>,
}

impl Bus {
    fn transfer(&mut self, address: u8, transfer: Transfer) -> Result<(), usize> {
        assert_eq!(address, 0x33);
        let index = self.transfers;
        assert_eq!(transfer, TRACE[index]);
        self.transfers += 1;
        if self.fail_at == Some(index) {
            return Err(index);
        }
        Ok(())
    }
}

impl Io for Bus {
    type Error = usize;

    fn verify_output_isolated(&mut self) -> Result<(), Self::Error> {
        panic!("unexpected output isolation operation");
    }

    fn write(&mut self, address: u8, bytes: &[u8]) -> Result<(), Self::Error> {
        let transfer = match bytes.len() {
            4 => Select(bytes.try_into().unwrap()),
            5 => Write(bytes.try_into().unwrap()),
            _ => panic!("unexpected write size"),
        };
        self.transfer(address, transfer)
    }

    fn read_one(&mut self, address: u8) -> Result<u8, Self::Error> {
        self.transfer(address, ReadOne)?;
        let value = self.replies.unwrap_or(REPLIES)[self.reads];
        self.reads += 1;
        Ok(value)
    }

    fn wait_us(&mut self, _: u32) -> Result<(), Self::Error> {
        panic!("unexpected wait");
    }
}

#[test]
fn attenuation_coding_and_channel_order() {
    for steps in 0..=254 {
        let attenuation = Attenuation::from_half_db_steps(steps).unwrap();
        assert_eq!(attenuation.register_value(), steps);
        assert_eq!(
            Attenuation::from_register(steps).half_db_steps(),
            Some(steps)
        );
    }
    assert_eq!(Attenuation::from_half_db_steps(255), None);
    assert_eq!(Attenuation::from_register(255), Attenuation::MUTE);
    assert_eq!(Attenuation::MUTE.half_db_steps(), None);
    assert_eq!(
        Attenuation::from_register(BENCH_VOLUME).half_db_steps(),
        Some(120)
    );

    let stereo = StereoAttenuation {
        channel_a: Attenuation::from_register(0),
        channel_b: Attenuation::MUTE,
    };
    assert_eq!(stereo.registers(), [(0x090001, 0xff), (0x090002, 0)]);
}

#[test]
fn player_curve_is_monotonic_and_bounded_for_every_input() {
    assert_eq!(player_attenuation(0), None);
    assert_eq!(player_attenuation(1), Some(0x78));
    assert_eq!(player_attenuation(15), Some(0x6c)); // −54 dB
    assert_eq!(player_attenuation(50), Some(0x4e)); // −39 dB
    assert_eq!(player_attenuation(100), Some(0x24));

    let mut previous = BENCH_VOLUME;
    for percent in 1..=u8::MAX {
        let steps = player_attenuation(percent).unwrap();
        assert!((PLAYER_LOUDEST..=BENCH_VOLUME).contains(&steps));
        assert!(steps <= previous && previous - steps <= 1);
        if percent >= 100 {
            assert_eq!(steps, PLAYER_LOUDEST);
        }
        previous = steps;
    }
}

#[test]
fn stages_both_channels_with_mute_and_power_guards() {
    let mut bus = Bus::default();
    assert_eq!(stage(&mut bus), Ok(()));
    assert_eq!(bus.transfers, TRACE.len());
    assert_eq!(bus.reads, REPLIES.len());
}

#[test]
fn stops_on_any_guard_or_readback_mismatch() {
    let cases = [
        (0, 0xae, 2, 0x090003, 0x03, 0x03),
        (0, 0xad, 2, 0x090003, 0x03, 0x03),
        (1, 0xee, 4, 0x020000, 0x10, 0x10),
        (2, 0x79, 8, 0x090001, 0xff, 0x78),
        (3, 0xff, 10, 0x090002, 0xff, 0x78),
        (4, 0xa9, 12, 0x090003, 0x03, 0x03),
        (5, 0xee, 14, 0x020000, 0x10, 0x10),
    ];
    for (reply, actual, transfers, register, mask, expected) in cases {
        let mut replies = REPLIES;
        replies[reply] = actual;
        let mut bus = Bus {
            replies: Some(replies),
            ..Bus::default()
        };
        assert_eq!(
            stage(&mut bus),
            Err(Error::RegisterMismatch {
                register,
                mask,
                expected,
                actual,
            })
        );
        assert_eq!(bus.transfers, transfers);
    }
}

#[test]
fn stops_on_every_bus_error() {
    for (index, transfer) in TRACE.into_iter().enumerate() {
        let mut bus = Bus {
            fail_at: Some(index),
            ..Bus::default()
        };
        assert_eq!(
            stage(&mut bus),
            Err(Error::Bus {
                transfer,
                source: index
            })
        );
        assert_eq!(bus.transfers, index + 1);
    }
}
