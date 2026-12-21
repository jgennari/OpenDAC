use opendac_board::{
    clocks::playback::{self, Boundary, Controller, Rate},
    codec::{
        native::{ClockError, ClockRestore},
        shutdown::Io,
    },
    decode_core::{Mailbox, Status},
    flac::StreamInfo,
    i2s::dma,
    native_pipeline::{self as pipeline, Profile},
    native_session::{Board, CleanupError, Outcome, Progress, Session, StartError, Transport},
    panel_bus::Registers,
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

const CRU: u32 = 0x4018_0000;
const SELECT: u32 = CRU + 0x20;
const GATE: u32 = CRU + 0x84;
const FRAC: u32 = CRU + 0x54;
const TXCR: u32 = 0x4003_0000;
const CKR: u32 = TXCR + 8;

const CLOCK_CASES: [(u32, u32, u32); 4] = [
    (44_100, 0x0093_0271, 0x0003_3f3f),
    (48_000, 0x0020_007d, 0x0003_3f3f),
    (88_200, 0x0093_0271, 0x0001_3f3f),
    (96_000, 0x0020_007d, 0x0001_3f3f),
];

type Shared = Rc<RefCell<Model>>;

struct Model {
    events: Vec<&'static str>,
    route_writes: Vec<(u32, u32)>,
    regs: BTreeMap<u32, u32>,
    latched_fraction: u32,
    allowed: bool,
    boundary: Boundary,
    boost: bool,
    arm_fails: bool,
    recover_fails: bool,
    retired: bool,
    retire_fails: bool,
    halt_pending: bool,
    route_config_fails: bool,
    halt_fails: bool,
    route_write_fails: bool,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            events: Vec::new(),
            route_writes: Vec::new(),
            regs: BTreeMap::from([
                (CRU, 0x4020),
                (CRU + 4, 0x9501),
                (CRU + 8, 1),
                (CRU + 0x10, 1),
                (CRU + 0x14, 0x0330),
                (CRU + 0x18, 0x0100),
                (CRU + 0xcc, 4),
                (SELECT, 0x8007),
                (GATE, 0xf2),
                (FRAC, 0x1234),
            ]),
            latched_fraction: 0x1234,
            allowed: true,
            boundary: Boundary {
                audio_stopped: true,
                storage_idle: true,
                worker_parked: true,
                other_clients_ready: true,
            },
            boost: false,
            arm_fails: false,
            recover_fails: false,
            retired: true,
            retire_fails: false,
            halt_pending: false,
            route_config_fails: false,
            halt_fails: false,
            route_write_fails: false,
        }
    }
}

struct Regs(Shared);

impl Registers for Regs {
    fn read(&mut self, reg: u32) -> u32 {
        self.0.borrow().regs.get(&reg).copied().unwrap_or_default()
    }

    fn write(&mut self, reg: u32, val: u32) {
        let mut m = self.0.borrow_mut();
        assert!(!m.events.contains(&"quarantine"), "MMIO after quarantine");
        if matches!(reg, SELECT | GATE | FRAC) {
            m.route_writes.push((reg, val));
        }
        if reg == FRAC {
            let source_gated = m.regs[&GATE] & 2 != 0;
            let route = m.regs[&SELECT] & 0x0300;
            if val == 0x1234 && m.route_write_fails {
                return;
            }
            if route == 0x0100 && !source_gated && val != m.regs[&FRAC] {
                m.latched_fraction = val;
                m.events.push("configure route");
            } else {
                assert_eq!(route, 0x0200);
                assert!(source_gated);
                m.events.push(if val == 0x1234 {
                    "restore route"
                } else {
                    "stage route"
                });
            }
        }
        if reg == TXCR && val != 0 && m.route_config_fails {
            return;
        }
        let value = if matches!(reg, SELECT | GATE) || (CRU..CRU + 0x20).contains(&reg) {
            let mask = val >> 16;
            (m.regs.get(&reg).copied().unwrap_or_default() & !mask) | (val & mask)
        } else {
            val
        };
        m.regs.insert(reg, value);
    }
}

impl playback::Registers for Regs {
    fn read(&mut self, offset: u32) -> u32 {
        Registers::read(self, CRU + offset)
    }

    fn write(&mut self, offset: u32, val: u32) {
        self.0.borrow_mut().events.push("switch clock");
        Registers::write(self, CRU + offset, val);
    }

    fn wait_for_lock_settling(&mut self) {}
}

#[derive(Default)]
struct Codec {
    regs: BTreeMap<u32, u8>,
    cursor: u32,
}

impl Io for Codec {
    type Error = ();

    fn verify_output_isolated(&mut self) -> Result<(), ()> {
        Ok(())
    }

    fn write(&mut self, _: u8, bytes: &[u8]) -> Result<(), ()> {
        self.cursor = u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]);
        if let Some(&value) = bytes.get(4) {
            self.regs.insert(self.cursor, value);
        }
        Ok(())
    }

    fn read_one(&mut self, _: u8) -> Result<u8, ()> {
        Ok(self.regs[&self.cursor])
    }

    fn wait_us(&mut self, _: u32) -> Result<(), ()> {
        unreachable!()
    }
}

struct Run {
    model: Shared,
    stopped: bool,
    polled: bool,
}

impl Transport for Run {
    fn poll(&mut self) -> pipeline::Progress {
        let mut m = self.model.borrow_mut();
        m.events.push("poll track");
        if self.stopped && m.halt_fails {
            return pipeline::Progress::HaltFault {
                outcome: pipeline::Outcome::Stopped,
                error: dma::Error::Halt,
            };
        }
        if self.stopped && m.halt_pending {
            return pipeline::Progress::Stopping;
        }
        if self.stopped {
            return pipeline::Progress::Complete(pipeline::Outcome::Stopped);
        }
        if self.polled {
            return pipeline::Progress::Complete(pipeline::Outcome::End);
        }
        self.polled = true;
        pipeline::Progress::Running
    }

    fn poll_input<E>(&mut self, read: impl FnOnce(u32, &mut [u8]) -> Result<usize, E>) -> bool {
        !self.stopped && read(42, &mut [0; 10]).is_ok()
    }

    fn request_stop(&mut self) {
        self.stopped = true;
        self.model.borrow_mut().events.push("request stop");
    }

    fn halted_outcome(&self) -> Option<pipeline::Outcome> {
        None
    }

    fn retry_halt(&mut self) {
        self.model.borrow_mut().events.push("retry halt");
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.model.borrow_mut().events.push("drop transport");
    }
}

struct Fixture<A> {
    model: Shared,
    codec: Codec,
    regs: Regs,
    arm: A,
}

impl<A> Drop for Fixture<A> {
    fn drop(&mut self) {
        self.model.borrow_mut().events.push("drop board");
    }
}

impl<A, T> Board for Fixture<A>
where
    A: FnMut(Profile) -> T,
    T: Transport,
{
    type Error = ();
    type Codec = Codec;
    type Registers = Regs;
    type Track = T;
    type BoostRestore = ClockRestore;

    fn qualified(&mut self, _: Profile, _: Rate) -> bool {
        self.model.borrow_mut().events.push("qualification");
        self.model.borrow().allowed
    }

    fn boundary(&mut self) -> Boundary {
        self.model.borrow_mut().events.push("boundary");
        self.model.borrow().boundary
    }

    fn verify_timing(&mut self, _: Option<Rate>) -> bool {
        self.model.borrow_mut().events.push("verify timing");
        true
    }

    fn registers(&mut self) -> &mut Regs {
        &mut self.regs
    }

    fn codec(&mut self) -> &mut Codec {
        &mut self.codec
    }

    fn supports_boost(&self) -> bool {
        self.model.borrow().boost
    }

    fn configure_boosted_i2s(&mut self, profile: Profile) -> Result<ClockRestore, ClockError> {
        profile
            .format()
            .configure_i2s_for_rate(self.registers(), Rate::Playback)
    }

    fn restore_boosted_i2s(&mut self, snapshot: &ClockRestore) -> Result<(), ClockError> {
        snapshot.restore(self.registers())
    }

    fn prepare_codec(&mut self) -> Result<(), ()> {
        self.model.borrow_mut().events.push("prepare codec");
        self.codec
            .regs
            .extend([(0x020000, 0xf6), (0x090003, 0xab), (0x010006, 4)]);
        Ok(())
    }

    fn arm_track(&mut self, profile: Profile, info: StreamInfo, _: u32) -> Result<T, ()> {
        assert_eq!(profile.format().sample_rate(), info.rate);
        assert_eq!(profile.dma_rate().hz(), info.rate);
        assert_eq!(
            self.codec.regs[&0x01000b],
            match info.rate {
                44_100 => 1,
                48_000 => 2,
                88_200 => 3,
                96_000 => 4,
                hz => panic!("unexpected native rate {hz}"),
            }
        );
        self.model.borrow_mut().events.push("arm track");
        if self.model.borrow().arm_fails {
            return Err(());
        }
        Ok((self.arm)(profile))
    }

    fn retire_track(&mut self) -> Result<bool, ()> {
        self.model.borrow_mut().events.push("retire track");
        let model = self.model.borrow();
        if model.retire_fails {
            return Err(());
        }
        Ok(model.retired)
    }

    fn recover_codec(&mut self) -> Result<(), ()> {
        self.model.borrow_mut().events.push("recover codec");
        if self.model.borrow().recover_fails {
            return Err(());
        }
        Ok(())
    }

    fn quarantine(&mut self) {
        self.model.borrow_mut().events.push("quarantine");
    }
}

fn session() -> (Session<impl Board<Error = ()>, Regs>, Shared) {
    let model = Shared::default();
    let transport_model = model.clone();
    let session = session_with_track(&model, move |_| Run {
        model: transport_model.clone(),
        stopped: false,
        polled: false,
    });
    (session, model)
}

fn session_with_track<T: Transport, A: FnMut(Profile) -> T>(
    model: &Shared,
    arm: A,
) -> Session<Fixture<A>, Regs> {
    let clocks = Controller::from_idle(Regs(model.clone())).unwrap();
    let board = Fixture {
        model: model.clone(),
        codec: Codec::default(),
        regs: Regs(model.clone()),
        arm,
    };
    Session::new(board, clocks)
}

fn info(rate: u32, bits: u8) -> StreamInfo {
    let mut header = [0; 42];
    header[..12].copy_from_slice(b"fLaC\0\0\0\x22\x00\x10\x12\0");
    let config = (u64::from(rate) << 44) | (1 << 41) | (u64::from(bits - 1) << 36);
    header[18..26].copy_from_slice(&config.to_be_bytes());
    StreamInfo::parse(&header).unwrap()
}

fn expected_route_writes(bypass: u32, select: u32, fraction: u32) -> Vec<(u32, u32)> {
    let fractional = select & 0x0300 == 0x0100;
    let mut writes = vec![
        (GATE, 0x000f_0006),
        (SELECT, 0x937f_0000 | bypass),
        (FRAC, if fractional { fraction << 1 } else { fraction }),
        (GATE, 0x000f_0004),
        (SELECT, 0x937f_0000 | select),
    ];
    if fractional {
        writes.push((FRAC, fraction));
    }
    writes
}

#[test]
fn native_eof_orders_configuration_service_and_restore() {
    for (hz, fraction, ckr) in CLOCK_CASES {
        let (mut session, model) = session();
        let depth = if cfg!(feature = "audio-engine-output-irq") {
            16
        } else {
            24
        };
        session.start(info(hz, depth), 100, Rate::Idle).unwrap();
        assert_eq!(model.borrow().regs[&CKR], ckr);
        assert_eq!(session.poll(), Progress::Track(pipeline::Progress::Running));
        assert!(session.poll_input(|offset, dst| {
            assert_eq!((offset, dst.len()), (42, 10));
            Ok::<_, ()>(dst.len())
        }));
        let end = Outcome::Track(pipeline::Outcome::End);
        assert_eq!(session.poll(), Progress::Cleaning(end));
        assert!(!session.poll_input(|_, _| -> Result<usize, ()> { unreachable!() }));
        assert_eq!(session.poll(), Progress::Complete(end));
        drop(session);
        let model = model.borrow();
        assert_eq!(model.regs[&SELECT], 0x8007);
        assert_eq!(model.regs[&FRAC], 0x1234);
        assert_eq!(model.regs[&GATE], 0xf2);
        assert_eq!(model.latched_fraction, fraction);
        let mut writes = expected_route_writes(0x0200, 0x0100, fraction);
        writes.extend(expected_route_writes(0x0200, 0x8007, 0x1234));
        writes.push((GATE, 0x000f_0002));
        assert_eq!(model.route_writes, writes);
        assert_eq!(
            model.events,
            [
                "qualification",
                "boundary",
                "stage route",
                "configure route",
                "prepare codec",
                "arm track",
                "poll track",
                "poll track",
                "drop transport",
                "retire track",
                "recover codec",
                "boundary",
                "restore route",
                "drop board"
            ]
        );
    }
}

#[test]
fn stop_and_partial_start_preserve_unconfirmed_resources() {
    let (mut session, model) = session();
    session.start(info(96_000, 24), 100, Rate::Idle).unwrap();
    model.borrow_mut().halt_fails = true;
    session.request_stop();
    let stopped = Outcome::Track(pipeline::Outcome::Stopped);
    assert!(matches!(
        session.poll(),
        Progress::Track(pipeline::Progress::HaltFault { .. })
    ));
    assert!(!model.borrow().events.contains(&"retire track"));
    model.borrow_mut().halt_fails = false;
    session.retry_cleanup();
    assert_eq!(session.poll(), Progress::Cleaning(stopped));
    model.borrow_mut().retired = false;
    assert_eq!(session.poll(), Progress::Cleaning(stopped));
    assert!(!model.borrow().events.contains(&"recover codec"));
    model.borrow_mut().retired = true;
    model.borrow_mut().recover_fails = true;
    assert_eq!(
        session.poll(),
        Progress::CleanupFault(stopped, CleanupError::RecoverCodec(()))
    );
    assert_ne!(model.borrow().regs[&FRAC], 0x1234);

    model.borrow_mut().recover_fails = false;
    model.borrow_mut().boundary.storage_idle = false;
    session.retry_cleanup();
    assert_eq!(
        session.poll(),
        Progress::CleanupFault(stopped, CleanupError::Boundary)
    );
    model.borrow_mut().boundary.storage_idle = true;
    model.borrow_mut().route_write_fails = true;
    session.retry_cleanup();
    assert_eq!(
        session.poll(),
        Progress::CleanupFault(stopped, CleanupError::I2s(ClockError::Restore))
    );
    model.borrow_mut().route_write_fails = false;
    session.retry_cleanup();
    assert_eq!(session.poll(), Progress::Complete(stopped));

    model.borrow_mut().arm_fails = true;
    assert_eq!(
        session.start(info(96_000, 24), 100, Rate::Idle),
        Err(StartError::Arm(()))
    );
    assert_eq!(
        session.start(info(96_000, 24), 100, Rate::Idle),
        Err(StartError::Busy)
    );
    assert_eq!(session.poll(), Progress::Complete(Outcome::Startup));
    let model = model.borrow();
    assert!(model.events.ends_with(&[
        "arm track",
        "retire track",
        "recover codec",
        "boundary",
        "restore route"
    ]));
}

#[test]
fn stop_with_a_nonterminal_mailbox_reaches_verified_retirement() {
    let model = Shared::default();
    let mut mailbox = Mailbox::new();
    let (client, _worker) = mailbox.split(100);
    assert_eq!(client.status(), Status::Starting);

    let buffers = Box::leak(Box::new([[[0; 2]; dma::BLOCK_FRAMES]; 2]));
    let mut dma_regs = Regs(model.clone());
    let mut staged = [[0; 2]; dma::BLOCK_FRAMES];
    let mut resources = Some((client, &mut dma_regs, &mut staged, buffers));
    let mut session = session_with_track(&model, |profile| {
        let (client, io, staged, buffers) = resources.take().unwrap();
        let playback = dma::Playback::attach_model(
            io,
            || 0,
            profile.dma_rate(),
            buffers,
            [0x0301_0000, 0x0301_1000],
        )
        .unwrap();
        pipeline::Track::new(client, playback, staged).unwrap()
    });

    let info = info(96_000, 24);
    session.start(info, 100, Rate::Idle).unwrap();
    assert_eq!(session.poll(), Progress::Track(pipeline::Progress::Priming));
    model.borrow_mut().retired = false;
    session.request_stop();

    let stopped = Outcome::Track(pipeline::Outcome::Stopped);
    assert_eq!(session.poll(), Progress::Cleaning(stopped));
    assert!(!session.poll_input(|_, _| -> Result<usize, ()> { unreachable!() }));
    assert_eq!(session.poll(), Progress::Cleaning(stopped));
    assert!(model.borrow().events.ends_with(&["retire track"]));

    model.borrow_mut().retire_fails = true;
    let fault = Progress::CleanupFault(stopped, CleanupError::RetireTrack(()));
    assert_eq!(session.poll(), fault);
    assert_eq!(session.start(info, 100, Rate::Idle), Err(StartError::Busy));
    assert_ne!(model.borrow().regs[&FRAC], 0x1234);
    assert!(!model.borrow().events.contains(&"recover codec"));
    let event_count = model.borrow().events.len();
    assert_eq!(session.poll(), fault);
    assert_eq!(model.borrow().events.len(), event_count);

    model.borrow_mut().retire_fails = false;
    model.borrow_mut().retired = true;
    session.retry_cleanup();
    assert_eq!(session.poll(), Progress::Complete(stopped));
    assert_eq!(model.borrow().regs[&FRAC], 0x1234);
    // No worker code ran, and therefore the mailbox never acknowledged Stop.
}

#[test]
fn pending_dma_halt_blocks_worker_retirement() {
    let (mut session, model) = session();
    session.start(info(96_000, 24), 100, Rate::Idle).unwrap();
    model.borrow_mut().halt_pending = true;
    session.request_stop();
    for _ in 0..3 {
        assert_eq!(
            session.poll(),
            Progress::Track(pipeline::Progress::Stopping)
        );
    }
    assert!(!model.borrow().events.contains(&"retire track"));
    model.borrow_mut().halt_pending = false;
    let stopped = Outcome::Track(pipeline::Outcome::Stopped);
    assert_eq!(session.poll(), Progress::Cleaning(stopped));
    assert_eq!(session.poll(), Progress::Complete(stopped));
}

#[test]
fn drop_quarantines_an_active_track_without_running_destructors() {
    let (mut session, model) = session();
    session.start(info(88_200, 24), 100, Rate::Idle).unwrap();
    let before = model.borrow().regs.clone();
    model.borrow_mut().events.clear();
    drop(session);
    let model = model.borrow();
    assert_eq!(model.events, ["request stop", "quarantine"]);
    assert_eq!(model.regs, before);
}

#[test]
fn admission_requires_qualified_parent_profile_and_live_boundary() {
    let (mut session, model) = session();
    let native = info(88_200, 24);
    assert_eq!(
        session.start(native, 41, Rate::Idle),
        Err(StartError::Format)
    );
    assert_eq!(
        session.start(native, 100, Rate::Playback),
        Err(StartError::Unqualified)
    );
    assert!(model.borrow().events.is_empty());
    model.borrow_mut().allowed = false;
    assert_eq!(
        session.start(native, 100, Rate::Idle),
        Err(StartError::Unqualified)
    );
    model.borrow_mut().allowed = true;
    let all_ready = model.borrow().boundary;
    for boundary in [
        Boundary {
            audio_stopped: false,
            ..all_ready
        },
        Boundary {
            storage_idle: false,
            ..all_ready
        },
        Boundary {
            worker_parked: false,
            ..all_ready
        },
        Boundary {
            other_clients_ready: false,
            ..all_ready
        },
    ] {
        model.borrow_mut().boundary = boundary;
        assert_eq!(
            session.start(native, 100, Rate::Idle),
            Err(StartError::Boundary)
        );
    }
    assert!(
        model
            .borrow()
            .events
            .iter()
            .all(|e| matches!(*e, "qualification" | "boundary"))
    );
}

#[test]
fn flac16_admission_requires_audio_engine() {
    for (hz, _, _) in CLOCK_CASES {
        let (mut session, model) = session();
        if cfg!(feature = "audio-engine-output-irq") {
            assert_eq!(
                Profile::from_stream(info(hz, 16)),
                Profile::from_stream(info(hz, 24))
            );
        } else {
            assert_eq!(
                session.start(info(hz, 16), 100, Rate::Idle),
                Err(StartError::Format)
            );
            assert!(model.borrow().events.is_empty());
        }
    }
}

#[test]
fn drop_quarantines_partial_start_without_attempting_cleanup() {
    let (mut session, model) = session();
    model.borrow_mut().arm_fails = true;
    assert_eq!(
        session.start(info(96_000, 24), 100, Rate::Idle),
        Err(StartError::Arm(()))
    );
    model.borrow_mut().events.clear();
    drop(session);
    let model = model.borrow();
    assert_eq!(model.events, ["quarantine"]);
    assert_ne!(model.regs[&FRAC], 0x1234);
}

#[test]
fn clock_is_restored_when_boosted_route_setup_fails() {
    let (mut session, model) = session();
    {
        let mut m = model.borrow_mut();
        m.boost = true;
        m.route_config_fails = true;
    }
    assert_eq!(
        session.start(info(88_200, 24), 100, Rate::Playback),
        Err(StartError::I2s(ClockError::Readback))
    );
    assert_eq!(model.borrow().regs[&SELECT], 0x8007);
    assert_eq!(model.borrow().regs[&FRAC], 0x1234);
    assert_eq!(model.borrow().regs[&(CRU + 4)], 0x9441);
    assert_eq!(session.poll(), Progress::Complete(Outcome::Startup));
    assert_eq!(model.borrow().regs[&(CRU + 4)], 0x9501);
    assert_eq!(model.borrow().regs[&(CRU + 0x14)], 0x0330);
    assert_eq!(
        model
            .borrow()
            .events
            .iter()
            .filter(|&&e| e == "verify timing")
            .count(),
        2
    );
    assert!(!model.borrow().events.contains(&"prepare codec"));
}

#[test]
fn running_calculation_core_blocks_admission_before_any_writes() {
    let (mut session, model) = session();
    model.borrow_mut().regs.insert(CRU + 0xcc, 0);
    assert_eq!(
        session.start(info(96_000, 24), 100, Rate::Idle),
        Err(StartError::CoreHandoff(
            opendac_board::core_start::Refusal::CoreAlreadyReleased
        ))
    );
    assert_eq!(model.borrow().events, ["qualification", "boundary"]);
}

#[test]
#[ignore = "requires both recordings in target/hires"]
fn original_recording_profiles_enter_the_isolated_session() {
    use std::{fs::File, io::Read, path::Path};

    for (hz, frames) in [(88_200, 14_985_173), (96_000, 16_416_000)] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../target/hires/{hz}.flac"));
        let mut file = File::open(path).unwrap();
        let file_size = u32::try_from(file.metadata().unwrap().len()).unwrap();
        let mut prefix = [0; 42];
        file.read_exact(&mut prefix).unwrap();
        let info = StreamInfo::parse(&prefix).unwrap();
        assert_eq!(info.source_frames(), Some(frames));
        assert_eq!(info.rate, hz);
        let (mut session, model) = session();
        model.borrow_mut().boost = true;
        session.start(info, file_size, Rate::Playback).unwrap();
        session.request_stop();
        assert_eq!(
            session.poll(),
            Progress::Cleaning(Outcome::Track(pipeline::Outcome::Stopped))
        );
        assert_eq!(
            session.poll(),
            Progress::Complete(Outcome::Track(pipeline::Outcome::Stopped))
        );
    }
}

#[test]
fn boosted_route_restores_before_the_pll_and_retains_snapshot_on_failure() {
    for (hz, fraction, ckr) in CLOCK_CASES {
        let (mut session, model) = session();
        model.borrow_mut().boost = true;
        session.start(info(hz, 24), 100, Rate::Playback).unwrap();
        {
            let m = model.borrow();
            assert_eq!(m.regs[&SELECT], 0x0103);
            assert_eq!(m.regs[&CKR], ckr);
            assert_eq!(m.regs[&FRAC], fraction);
            assert_eq!(m.latched_fraction, fraction);
            assert_eq!(m.regs[&GATE], 0xf4);
            assert_eq!(
                m.route_writes,
                expected_route_writes(0x0203, 0x0103, fraction)
            );
        }
        model.borrow_mut().route_writes.clear();
        session.request_stop();
        let outcome = Outcome::Track(pipeline::Outcome::Stopped);
        assert_eq!(session.poll(), Progress::Cleaning(outcome));
        model.borrow_mut().route_write_fails = true;
        assert_eq!(
            session.poll(),
            Progress::CleanupFault(outcome, CleanupError::I2s(ClockError::Restore))
        );
        assert_eq!(model.borrow().regs[&(CRU + 4)], 0x9441);
        let mut restored_writes = expected_route_writes(0x0203, 0x8007, 0x1234);
        restored_writes.push((GATE, 0x000f_0002));
        assert_eq!(model.borrow().route_writes, restored_writes[..3]);
        model.borrow_mut().route_writes.clear();
        let retry_event = model.borrow().events.len();
        model.borrow_mut().route_write_fails = false;
        session.retry_cleanup();
        assert_eq!(session.poll(), Progress::Complete(outcome));
        let m = model.borrow();
        assert_eq!(m.regs[&SELECT], 0x8007);
        assert_eq!(m.regs[&FRAC], 0x1234);
        assert_eq!(m.regs[&GATE], 0xf2);
        assert_eq!(m.regs[&(CRU + 4)], 0x9501);
        assert_eq!(m.route_writes, restored_writes);
        assert!(m.events[retry_event..].starts_with(&[
            "boundary",
            "restore route",
            "switch clock",
        ]));
        assert_eq!(m.events.last(), Some(&"verify timing"));
    }
}

#[test]
fn lost_route_snapshot_disallows_clock_restore_and_new_tracks() {
    let (mut session, model) = session();
    {
        let mut m = model.borrow_mut();
        m.boost = true;
        m.route_config_fails = true;
        m.route_write_fails = true;
    }
    let info = info(88_200, 24);
    assert_eq!(
        session.start(info, 100, Rate::Playback),
        Err(StartError::I2s(ClockError::Restore))
    );
    let fault = Progress::CleanupFault(Outcome::Startup, CleanupError::I2s(ClockError::Restore));
    assert_eq!(session.poll(), fault);
    model.borrow_mut().route_write_fails = false;
    session.retry_cleanup();
    assert_eq!(session.poll(), fault);
    assert_eq!(session.start(info, 100, Rate::Idle), Err(StartError::Busy));
    assert_eq!(model.borrow().regs[&(CRU + 4)], 0x9441);
    drop(session);
    assert_eq!(model.borrow().events.last(), Some(&"quarantine"));
}
