use opendac_board::clocks::playback::{self, Boundary, Controller, Rate};
use opendac_board::codec::{
    ADDRESS, FORMAT,
    native::{ClockError, Format, pack_pcm24},
    receiver::Error,
    shutdown::Io,
};
use opendac_board::panel_bus::Registers;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Read;

#[derive(Default)]
struct Codec {
    regs: BTreeMap<u32, u8>,
    selected: Option<u32>,
    writes: Vec<(u32, u8)>,
    transfers: usize,
    fail_at: Option<usize>,
    mismatch: Option<u32>,
    isolated: bool,
}

impl Codec {
    fn muted() -> Self {
        Self {
            regs: BTreeMap::from([
                (0x020000, 0xf6),
                (0x010006, 4),
                (0x090001, 0x24),
                (0x090002, 0x78),
                (0x090003, 0xab),
                (0x080000, 0x10),
                (0x0b0000, 0x1f),
            ]),
            isolated: true,
            ..Default::default()
        }
    }

    fn transfer(&mut self) -> Result<(), ()> {
        let index = self.transfers;
        self.transfers += 1;
        if self.fail_at == Some(index) {
            return Err(());
        }
        Ok(())
    }
}

impl Io for Codec {
    type Error = ();

    fn verify_output_isolated(&mut self) -> Result<(), ()> {
        self.isolated.then_some(()).ok_or(())
    }

    fn write(&mut self, address: u8, bytes: &[u8]) -> Result<(), ()> {
        assert_eq!(address, ADDRESS);
        assert_eq!(bytes[3], 1);
        assert!(self.selected.is_none());
        self.transfer()?;
        let register = u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]);
        if bytes.len() == 4 {
            self.selected = Some(register);
        } else {
            assert_eq!(bytes.len(), 5);
            self.writes.push((register, bytes[4]));
            self.regs.insert(register, bytes[4]);
        }
        Ok(())
    }

    fn read_one(&mut self, address: u8) -> Result<u8, ()> {
        assert_eq!(address, ADDRESS);
        self.transfer()?;
        let register = self.selected.take().unwrap();
        Ok(self.regs[&register] ^ u8::from(self.mismatch == Some(register)))
    }

    fn wait_us(&mut self, _: u32) -> Result<(), ()> {
        panic!("no power or system clock transition in native setup")
    }
}

#[test]
fn all_rates_program_only_muted_framing_and_keep_levels() {
    for (format, numerator, denominator, rate) in [
        (Format::Hz44100, 1, 8, 1),
        (Format::Hz48000, 20, 147, 2),
        (Format::Hz88200, 1, 4, 3),
        (Format::Hz96000, 40, 147, 4),
    ] {
        let mut codec = Codec::muted();
        let initial = codec.regs.clone();
        format.configure_codec(&mut codec).unwrap();
        let mut expected = FORMAT.to_vec();
        expected[1] = (0x040010, numerator);
        expected[3] = (0x040012, denominator);
        expected.push((0x01000b, rate));
        assert_eq!(codec.writes, expected);
        for (register, value) in initial {
            assert_eq!(codec.regs[&register], value);
        }
        assert_eq!(codec.regs[&0x01000c], 4); // Full 32-bit words on ASP.
        assert_eq!(codec.regs[&0x040016], 63);
    }
}

#[test]
fn codec_rejects_unverified_entry_and_aborts_on_every_transfer_fault() {
    let format = Format::Hz96000;
    let mut unisolated = Codec::muted();
    unisolated.isolated = false;
    assert_eq!(format.configure_codec(&mut unisolated), Err(Error::Io(())));
    assert_eq!(unisolated.transfers, 0);

    for (register, value) in [(0x020000, 0xb6), (0x090003, 0xac), (0x010006, 6)] {
        let mut codec = Codec::muted();
        codec.regs.insert(register, value);
        assert_eq!(
            format.configure_codec(&mut codec),
            Err(Error::Mismatch(register, value))
        );
        assert!(codec.writes.is_empty());
    }

    let mut success = Codec::muted();
    format.configure_codec(&mut success).unwrap();
    for index in 0..success.transfers {
        let mut codec = Codec::muted();
        codec.fail_at = Some(index);
        assert_eq!(format.configure_codec(&mut codec), Err(Error::Io(())));
        assert_eq!(codec.transfers, index + 1);
    }

    for (index, &(register, value)) in success.writes.iter().enumerate() {
        let mut codec = Codec::muted();
        codec.mismatch = Some(register);
        assert_eq!(
            format.configure_codec(&mut codec),
            Err(Error::Mismatch(register, value ^ 1))
        );
        assert_eq!(codec.writes, success.writes[..=index]);
    }
}

const CRU: u32 = 0x4018_0000;
const SEL: u32 = CRU + 0x20;
const FRAC: u32 = 0x4018_0054;
const GATES: u32 = 0x4018_0084;
const TX: u32 = 0x4003_0000;
const CKR: u32 = 0x4003_0008;

struct Soc {
    regs: BTreeMap<u32, u32>,
    writes: Vec<(u32, u32)>,
    drop_at: [usize; 2],
    latched_fraction: u32,
}

impl Soc {
    fn stopped(parent: Rate) -> Self {
        let (apll1, core_select) = match parent {
            Rate::Idle => (0x9501, 0x0330),
            Rate::Playback => (0x9441, 0x0333),
        };
        Self {
            regs: BTreeMap::from([
                (CRU, 0x4020),
                (CRU + 4, apll1),
                (CRU + 8, 1),
                (CRU + 0x10, 1),
                (CRU + 0x14, core_select),
                (CRU + 0x18, 0x0100),
                (SEL, 0x8007),
                (FRAC, 0x0bb8_ea60),
                (GATES, 0x00f2),
                (TX, 0x0f),
                (CKR, 0x0007_1f1f),
            ]),
            writes: Vec::new(),
            drop_at: [0; 2],
            latched_fraction: 0x0bb8_ea60,
        }
    }
}

impl Registers for Soc {
    fn read(&mut self, register: u32) -> u32 {
        self.regs.get(&register).copied().unwrap_or_default()
    }

    fn write(&mut self, register: u32, value: u32) {
        self.writes.push((register, value));
        if self.drop_at.contains(&self.writes.len()) {
            return;
        }
        let value = if matches!(register, SEL | GATES) || (CRU..CRU + 0x20).contains(&register) {
            let mask = value >> 16;
            (self.read(register) & !mask) | (value & mask)
        } else {
            value
        };
        // The bus register reports every write. The divider only latches a
        // changed word with its mux selected and source running.
        if register == FRAC
            && value != self.read(FRAC)
            && self.read(SEL) & 0x0300 == 0x0100
            && self.read(GATES) & 2 == 0
        {
            self.latched_fraction = value;
        }
        self.regs.insert(register, value);
    }
}

struct ClockBank<'a>(&'a RefCell<Soc>);

impl playback::Registers for ClockBank<'_> {
    fn read(&mut self, offset: u32) -> u32 {
        self.0.borrow_mut().read(CRU + offset)
    }

    fn write(&mut self, offset: u32, masked: u32) {
        self.0.borrow_mut().write(CRU + offset, masked);
    }

    fn wait_for_lock_settling(&mut self) {
        assert_eq!(self.0.borrow().regs[&(CRU + 0x10)] & 1, 0);
    }
}

const CLOCK_CASES: [(Format, u32, u32, u32); 4] = [
    (Format::Hz44100, 2_822_400, 0x0093_0271, 0x0003_3f3f),
    (Format::Hz48000, 3_072_000, 0x0020_007d, 0x0003_3f3f),
    (Format::Hz88200, 5_644_800, 0x0093_0271, 0x0001_3f3f),
    (Format::Hz96000, 6_144_000, 0x0020_007d, 0x0001_3f3f),
];

#[test]
fn applies_exact_clock_dividers_and_restores_after_shutdown() {
    for (parent, apll, prescale) in [
        (Rate::Idle, 48_000_000, 0),
        (Rate::Playback, 192_000_000, 3),
    ] {
        for (format, bclk, fraction, ckr) in CLOCK_CASES {
            let mut soc = Soc::stopped(parent);
            let initial = soc.regs.clone();
            let restore = format.configure_i2s_for_rate(&mut soc, parent).unwrap();
            let expected = [
                (GATES, 0x000f_0006),
                (SEL, 0x937f_0200 | prescale),
                (FRAC, fraction << 1),
                (GATES, 0x000f_0004),
                (CKR, ckr),
                (TX, 0x401f),
                (SEL, 0x937f_0100 | prescale),
                (FRAC, fraction),
            ];
            assert_eq!(soc.writes, expected);
            assert_eq!(soc.regs[&GATES], 0xf4);
            let ck = soc.regs[&CKR];
            assert_eq!(soc.latched_fraction, fraction);
            let source = apll * u64::from(fraction >> 16);
            let divisor = u64::from((soc.regs[&SEL] & 0x7f) + 1)
                * u64::from(fraction & 0xffff)
                * u64::from((ck >> 16) + 1);
            assert_eq!(u64::from(bclk) * divisor, source);
            assert_eq!(format.bit_clock(), bclk);
            assert_eq!(format.sample_rate() * ((ck & 0xff) + 1), bclk);
            assert_eq!(Format::from_hz(bclk / 64), Some(format));
            assert_eq!(format.sample_rate() * (((ck >> 8) & 0xff) + 1), bclk);

            soc.regs.insert(0x4003_001c, 1);
            assert_eq!(restore.restore(&mut soc), Err(ClockError::Busy));
            assert_eq!(soc.writes.len(), expected.len());
            soc.regs.remove(&0x4003_001c);
            restore.restore(&mut soc).unwrap();
            assert_eq!(soc.regs, initial);
            assert_eq!(soc.latched_fraction, fraction);

            // An inherited fractional route must regain its active ratio,
            // including a denominator too large to double for staging.
            soc.regs.insert(SEL, 0x8107);
            let initial = soc.regs.clone();
            let restore = format.configure_i2s_for_rate(&mut soc, parent).unwrap();
            restore.restore(&mut soc).unwrap();
            assert_eq!(soc.regs, initial);
            assert_eq!(soc.latched_fraction, initial[&FRAC]);
        }
    }
}

#[test]
fn clock_preflight_refuses_active_or_unverified_hardware_and_rolls_back() {
    let invalid = [
        (CRU, 0x4021, ClockError::ParentClock),
        (CRU + 4, 0x9101, ClockError::ParentClock),
        (CRU + 8, 0, ClockError::ParentClock),
        (CRU + 0x10, 0, ClockError::ParentClock),
        (CRU + 0x10, 0x0101, ClockError::ParentClock),
        (CRU + 0x14, 0x0331, ClockError::ParentClock),
        (CRU + 0x18, 0, ClockError::ParentClock),
        (0x4018_00a0, 4, ClockError::Inaccessible),
        (0x4018_00c0, 0x10, ClockError::Inaccessible),
        (0x4003_001c, 2, ClockError::Busy),
        (0x4003_0020, 1, ClockError::Busy),
        (0x4003_000c, 1 << 24, ClockError::Busy),
        (0x4003_0010, 1 << 8, ClockError::Busy),
    ];
    for (parent, wrong) in [(Rate::Idle, Rate::Playback), (Rate::Playback, Rate::Idle)] {
        for (format, _, _, _) in CLOCK_CASES {
            let mut soc = Soc::stopped(parent);
            assert_eq!(
                format.configure_i2s_for_rate(&mut soc, wrong),
                Err(ClockError::ParentClock)
            );
            assert!(soc.writes.is_empty());
            for (register, value, expected) in invalid {
                let mut soc = Soc::stopped(parent);
                soc.regs.insert(register, value);
                assert_eq!(
                    format.configure_i2s_for_rate(&mut soc, parent),
                    Err(expected)
                );
                assert!(soc.writes.is_empty());
            }
            for index in 1..=8 {
                let mut soc = Soc::stopped(parent);
                let initial = soc.regs.clone();
                soc.drop_at = [index, 0];
                assert_eq!(
                    format.configure_i2s_for_rate(&mut soc, parent),
                    Err(ClockError::Readback)
                );
                assert_eq!(soc.regs, initial);
            }

            let mut soc = Soc::stopped(parent);
            soc.drop_at = [6, 13]; // Setup TXCR and rollback CKR.
            assert_eq!(
                format.configure_i2s_for_rate(&mut soc, parent),
                Err(ClockError::Restore)
            );

            let mut soc = Soc::stopped(parent);
            let restore = format.configure_i2s_for_rate(&mut soc, parent).unwrap();
            let mut mismatched = Soc::stopped(wrong);
            assert_eq!(
                restore.restore(&mut mismatched),
                Err(ClockError::ParentClock)
            );
            assert!(mismatched.writes.is_empty());

            let apll1 = soc.regs.insert(CRU + 4, 0).unwrap();
            assert_eq!(restore.restore(&mut soc), Err(ClockError::ParentClock));
            assert_eq!(soc.writes.len(), 8);
            soc.regs.insert(CRU + 4, apll1);

            soc.drop_at = [14, 0]; // TXCR write during restore.
            assert_eq!(restore.restore(&mut soc), Err(ClockError::Restore));
            restore.restore(&mut soc).unwrap();
        }
    }
}

#[test]
fn controller_and_native_route_share_registers_through_boost_and_idle_restore() {
    let bank = RefCell::new(Soc::stopped(Rate::Idle));
    let initial = bank.borrow().regs.clone();
    let mut controller = Controller::from_idle(ClockBank(&bank)).unwrap();
    let boundary = Boundary {
        audio_stopped: true,
        storage_idle: true,
        worker_parked: true,
        other_clients_ready: true,
    };

    for (format, _, fraction, ckr) in CLOCK_CASES.into_iter().rev().chain(CLOCK_CASES) {
        controller
            .set_rate(Rate::Playback, boundary, |rate| {
                rate == Some(Rate::Playback)
            })
            .unwrap();
        let parent = controller.confirmed().unwrap();
        {
            let mut soc = bank.borrow_mut();
            let before_route = soc.regs.clone();
            let before_writes = soc.writes.len();
            assert_eq!(
                format.configure_i2s(&mut *soc),
                Err(ClockError::ParentClock)
            );
            assert_eq!(soc.writes.len(), before_writes);
            let restore = format.configure_i2s_for_rate(&mut *soc, parent).unwrap();
            assert_eq!(soc.regs[&SEL], 0x0103);
            assert_eq!(soc.regs[&CKR], ckr);
            assert_eq!(soc.regs[&FRAC], fraction);
            assert_eq!(soc.latched_fraction, fraction);
            let mut codec = Codec::muted();
            format.configure_codec(&mut codec).unwrap();
            let rate_code = match format {
                Format::Hz44100 => 1,
                Format::Hz48000 => 2,
                Format::Hz88200 => 3,
                Format::Hz96000 => 4,
            };
            assert_eq!(codec.regs[&0x01000b], rate_code);
            restore.restore(&mut *soc).unwrap();
            assert_eq!(soc.regs, before_route);
        }
        controller
            .set_rate(Rate::Idle, boundary, |rate| rate == Some(Rate::Idle))
            .unwrap();
        assert_eq!(controller.confirmed(), Some(Rate::Idle));
        assert_eq!(bank.borrow().regs, initial);
    }
}

#[test]
fn native_slot_level_matches_pcm16_and_retains_low_source_bits() {
    assert_eq!(Format::from_hz(192_000), None);
    for sample in [i16::MIN, -123, -1, 0, 1, 123, i16::MAX] {
        assert_eq!(
            pack_pcm24(i32::from(sample) << 8),
            (i32::from(sample) << 14) as u32
        );
    }
    for sample in [-0x80_0000, -0x7f_fffe, -1, 0, 1, 0x7f_fffd, 0x7f_ffff] {
        assert_eq!((pack_pcm24(sample) as i32) >> 6, sample);
    }
    assert_eq!(pack_pcm24(i32::MIN), 0xe000_0000);
    assert_eq!(pack_pcm24(i32::MAX), 0x1fff_ffc0);
}

#[test]
#[ignore = "requires local target/hires FLACs"]
fn local_recordings_select_native_stereo_clock() {
    for (filename, expected, frames) in [
        ("88200.flac", Format::Hz88200, 14_985_173),
        ("96000.flac", Format::Hz96000, 16_416_000),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target/hires")
            .join(filename);
        let mut file = std::fs::File::open(path).unwrap();
        let mut header = [0; 42];
        file.read_exact(&mut header).unwrap();
        assert_eq!(&header[..4], b"fLaC");
        assert_eq!(header[4] & 0x7f, 0);
        assert_eq!(&header[5..8], &[0, 0, 34]);
        let info = u64::from_be_bytes(header[18..26].try_into().unwrap());
        let rate = (info >> 44) as u32;
        assert_eq!((info >> 41) & 7, 1); // 2 channels.
        assert_eq!((info >> 36) & 31, 23); // 24 significant bits.
        assert_eq!(info & ((1 << 36) - 1), frames);
        let format = Format::from_hz(rate).unwrap();
        assert_eq!(format, expected);
        format.configure_codec(&mut Codec::muted()).unwrap();
        for parent in [Rate::Idle, Rate::Playback] {
            let mut soc = Soc::stopped(parent);
            format
                .configure_i2s_for_rate(&mut soc, parent)
                .unwrap()
                .restore(&mut soc)
                .unwrap();
        }
    }
}
