use std::{cell::Cell, collections::BTreeMap, fs, path::Path, process::Command, time::Instant};

use opendac_board::{
    clocks::playback::{self as clocks, Boundary},
    codec::{ADDRESS, native::Format, shutdown::Io},
    decode_core::{Mailbox, Status, flac::NativeFlac},
    fat::{DirectoryStep, OwnedFat32},
    flac::{StreamInfo, Workspace},
    i2s::dma::{self, BLOCK_FRAMES, Buffers, Playback},
    native_pipeline::{Fault, Outcome, Profile, Progress, Staging, Track},
    panel_bus::Registers,
    sd::{self, Data, Host, OwnedCard, Response, StreamingCard},
};
use std::task::Poll;

#[cfg(feature = "audio-engine-output-irq")]
#[path = "../src/bin/player/native/render.rs"]
mod render;
#[cfg(feature = "audio-engine-output-irq")]
#[path = "../src/bin/player/native/ring.rs"]
mod ring;
#[cfg(feature = "audio-engine-output-irq")]
#[path = "../src/bin/player/native/volume.rs"]
mod volume;

#[cfg(feature = "audio-engine-output-irq")]
const RESERVE_FRAMES: usize = (69 * 1024 - 31_116 - 8_192) / 6;
#[cfg(feature = "audio-engine-output-irq")]
type Reserve = [ring::PackedFrame; RESERVE_FRAMES];

// Record the blocks filled by the firmware renderer. Playback still owns
// the buffers and programs the DMA registers through the same model.
#[cfg(feature = "audio-engine-output-irq")]
struct Dma {
    playback: Playback<'static, RegistersModel<'static>, Box<dyn FnMut() -> u32>>,
    rendered: Vec<[u32; 2]>,
}

#[cfg(feature = "audio-engine-output-irq")]
impl Dma {
    fn start(&mut self) {
        assert!(self.playback.start());
    }

    fn state(&self) -> dma::State {
        self.playback.state()
    }

    fn enqueue_silence(&mut self) -> usize {
        self.playback.enqueue_silence()
    }

    fn refill_slots(&mut self, fill: impl FnOnce(&mut dma::Block) -> usize) -> usize {
        self.playback.refill_slots(|block| {
            let frames = fill(block);
            self.rendered.extend_from_slice(&block[..frames]);
            frames
        })
    }

    fn counters(&self) -> dma::Counters {
        self.playback.counters()
    }

    fn service_latched(&mut self) -> Result<dma::Progress, dma::Error> {
        self.playback.service_latched()
    }
}

const CRU: u32 = 0x4018_0000;
const I2S: u32 = 0x4003_0000;
const DMAC: u32 = 0x6000_0000;
const CHANNEL: u32 = 1 << 5;
const ENABLE: u32 = DMAC + 0x3a0;
const RAW: u32 = DMAC + 0x2c0;
const ERROR: u32 = DMAC + 0x2e0;
const CLEAR: u32 = DMAC + 0x338;
const SOURCE: u32 = DMAC + 5 * 0x58;
const FIFO: u32 = I2S + 0x0c;
const REQUEST: u32 = I2S + 0x10;
const STATUS: u32 = I2S + 0x18;
const XFER: u32 = I2S + 0x1c;
const CLEAR_TX: u32 = I2S + 0x20;
const SERVICE_US: u32 = 32;
const ADDRESSES: [u32; 2] = [0x0301_0000, 0x0301_1000];

fn block_us(rate: u32) -> u32 {
    (BLOCK_FRAMES as u32 * 1_000_000).div_ceil(rate)
}

struct RegistersModel<'a> {
    now: &'a Cell<u32>,
    reg: BTreeMap<u32, u32>,
    complete_at: Option<u32>,
    drain_at: u32,
    block_us: u32,
    submissions: usize,
    halt_blocked: &'a Cell<bool>,
    transfer_stalled: &'a Cell<bool>,
}

impl<'a> RegistersModel<'a> {
    fn new(
        now: &'a Cell<u32>,
        halt_blocked: &'a Cell<bool>,
        transfer_stalled: &'a Cell<bool>,
        rate: u32,
    ) -> Self {
        Self {
            now,
            reg: BTreeMap::from([
                (CRU, 0x4020),
                (CRU + 4, 0x9501),
                (CRU + 8, 1),
                (CRU + 0x10, 1),
                (CRU + 0x14, 0x0330),
                (CRU + 0x18, 0x100),
                (CRU + 0x20, 0x8007),
                (CRU + 0x54, 0x0bb8_ea60),
                (REQUEST, 0x001f_0000),
            ]),
            complete_at: None,
            drain_at: 0,
            block_us: block_us(rate),
            submissions: 0,
            halt_blocked,
            transfer_stalled,
        }
    }

    fn get(&self, address: u32) -> u32 {
        self.reg.get(&address).copied().unwrap_or_default()
    }

    fn update(&mut self) {
        let now = self.now.get();
        if let Some(deadline) = self.complete_at
            && !self.transfer_stalled.get()
            && now >= deadline
        {
            self.complete_at = None;
            self.reg.insert(ENABLE, 0);
            self.reg.insert(RAW, CHANNEL);
            self.drain_at = deadline + 80;
        }
        if self.get(XFER) == 1 && self.complete_at.is_none() && now >= self.drain_at {
            self.reg.insert(FIFO, 0);
            self.reg.insert(STATUS, 2);
        }
    }
}

impl Registers for RegistersModel<'_> {
    fn read(&mut self, address: u32) -> u32 {
        self.update();
        self.get(address)
    }

    fn write(&mut self, address: u32, value: u32) {
        self.update();
        match address {
            ENABLE if value == (CHANNEL << 8) | CHANNEL => {
                assert_eq!(self.get(ENABLE), 0);
                assert_eq!(self.get(SOURCE), ADDRESSES[self.submissions % 2]);
                assert_eq!(self.get(SOURCE + 8), I2S + 0x24);
                assert_eq!(self.get(SOURCE + 0x10), 0); // Direct transfer.
                assert_eq!(self.get(SOURCE + 0x1c), (BLOCK_FRAMES * 2) as u32);
                self.submissions += 1;
                self.reg.insert(ENABLE, CHANNEL);
                self.complete_at = Some(self.now.get() + self.block_us);
            }
            ENABLE if value == CHANNEL << 8 => {
                assert!(!self.halt_blocked.get());
                self.reg.insert(ENABLE, 0);
                self.complete_at = None;
            }
            ENABLE => panic!("foreign channel enable write {value:#x}"),
            REQUEST => {
                self.reg.insert(address, value);
                if value & (1 << 8) != 0 && self.complete_at.is_some() {
                    self.reg.insert(FIFO, 16);
                }
            }
            CLEAR => {
                assert_eq!(value, CHANNEL);
                self.reg.insert(RAW, 0);
            }
            x if x == CLEAR + 4 * 8 => {
                assert_eq!(value, CHANNEL);
                self.reg.insert(ERROR, 0);
            }
            x if x == SOURCE + 0x40 => {
                let empty = u32::from(!self.halt_blocked.get()) << 9;
                self.reg.insert(address, value & !(1 << 9) | empty);
            }
            CLEAR_TX => {
                assert_eq!(self.get(ENABLE), 0);
                assert_eq!(self.get(XFER), 0);
                self.reg.insert(FIFO, 0);
            }
            x if x == I2S + 0x14 && value & 4 != 0 => {
                self.reg.insert(STATUS, 0);
                self.reg.insert(address, value & !4);
            }
            x if x >= CRU && matches!(x - CRU, 0 | 4 | 0x10 | 0x14 | 0x20 | 0x84) => {
                let mask = value >> 16;
                self.reg
                    .insert(address, self.get(address) & !mask | value & mask);
            }
            _ => {
                self.reg.insert(address, value);
            }
        }
    }
}

impl clocks::Registers for &mut RegistersModel<'_> {
    fn read(&mut self, offset: u32) -> u32 {
        Registers::read(*self, CRU + offset)
    }
    fn write(&mut self, offset: u32, value: u32) {
        Registers::write(*self, CRU + offset, value);
    }
    fn wait_for_lock_settling(&mut self) {}
}

struct MutedCodec {
    regs: BTreeMap<u32, u8>,
    selected: u32,
}

impl MutedCodec {
    fn new() -> Self {
        Self {
            regs: BTreeMap::from([(0x020000, 0xf6), (0x090003, 0xab), (0x010006, 4)]),
            selected: 0,
        }
    }
}

impl Io for MutedCodec {
    type Error = ();
    fn verify_output_isolated(&mut self) -> Result<(), ()> {
        Ok(())
    }
    fn write(&mut self, address: u8, bytes: &[u8]) -> Result<(), ()> {
        assert_eq!(address, ADDRESS);
        assert_eq!(bytes[3], 1);
        self.selected = u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]);
        if let Some(&value) = bytes.get(4) {
            assert!(!matches!(self.selected, 0x020000 | 0x090003));
            self.regs.insert(self.selected, value);
        }
        Ok(())
    }
    fn read_one(&mut self, address: u8) -> Result<u8, ()> {
        assert_eq!(address, ADDRESS);
        self.regs.get(&self.selected).copied().ok_or(())
    }
    fn wait_us(&mut self, _: u32) -> Result<(), ()> {
        Ok(())
    }
}

fn crc(bytes: &[u8], poly: u16, high: u16) -> u16 {
    bytes.iter().fold(0, |crc, &byte| {
        (0..8).fold(crc ^ (u16::from(byte) * (high >> 7)), |crc, _| {
            (crc << 1) ^ if crc & high == 0 { 0 } else { poly }
        })
    })
}

fn small_flac(rate: u32, blocks: u8) -> Vec<u8> {
    constant_flac(rate, 24, blocks)
}

fn constant_flac(rate: u32, depth: u8, blocks: u8) -> Vec<u8> {
    let rate_code = match rate {
        44_100 => 9,
        48_000 => 10,
        88_200 => 1,
        96_000 => 11,
        hz => panic!("unexpected test rate {hz}"),
    };
    // 512 samples per frame and two constant subframes. Vary both
    // channel data and low bits across the frame boundaries.
    let mut out = Vec::from(*b"fLaC\x80\0\0\x22");
    out.extend([2, 0, 2, 0, 0, 0, 0, 0, 0, 0]);
    let config = (u64::from(rate) << 44)
        | (1 << 41)
        | (u64::from(depth - 1) << 36)
        | (u64::from(blocks) * 512);
    out.extend(config.to_be_bytes());
    out.extend([0; 16]);
    for index in 0..blocks {
        let depth_code = if depth == 16 { 8 } else { 12 };
        let mut frame = vec![0xff, 0xf8, 0x90 | rate_code, 0x10 | depth_code, index];
        frame.push(crc(&frame, 7, 128) as u8);
        if depth == 16 {
            frame.extend([0, 0x80, index, 0, 0x7f, 255 - index]);
        } else {
            frame.extend([0, 0x80, 0, index, 0, 0x7f, 0xff, 255 - index]);
        }
        frame.extend(crc(&frame, 0x8005, 0x8000).to_be_bytes());
        out.extend(frame);
    }
    out
}

#[cfg(feature = "audio-engine-output-irq")]
#[test]
fn flac16_matches_source_bits_at_dma_boundary_for_every_native_rate() {
    for rate in [44_100, 48_000, 88_200, 96_000] {
        let data = constant_flac(rate, 16, 5);
        let mut frames = 0usize;
        let (counters, submitted) = run(&data, Scenario::Eof, |words| {
            for &frame in words {
                let block = (frames / 512) as i32;
                let source = [i32::from(i16::MIN) + block, i32::from(i16::MAX) - block];
                assert_eq!(frame, source.map(|sample| (sample << 14) as u32));
                frames += 1;
            }
        });
        assert_eq!(frames, 5 * 512);
        assert_eq!(counters.frames, frames as u64);
        assert_eq!(submitted, frames.div_ceil(BLOCK_FRAMES) + 1);
        assert_eq!(counters.underflows, 0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Scenario {
    Eof,
    ReadFault,
    CorruptFrame,
    Stop,
    Halt,
    Starve,
}

fn run(
    data: &[u8],
    scenario: Scenario,
    mut check: impl FnMut(&[[u32; 2]]),
) -> (dma::Counters, usize) {
    let info = StreamInfo::parse(data).unwrap();
    let profile = Profile::from_stream(info).unwrap();
    let (format, dma_rate, rate_code, fraction, ckr) = match info.rate {
        44_100 => (
            Format::Hz44100,
            dma::Rate::Hz44100,
            1,
            0x0093_0271,
            0x0003_3f3f,
        ),
        48_000 => (
            Format::Hz48000,
            dma::Rate::Hz48000,
            2,
            0x0020_007d,
            0x0003_3f3f,
        ),
        88_200 => (
            Format::Hz88200,
            dma::Rate::Hz88200,
            3,
            0x0093_0271,
            0x0001_3f3f,
        ),
        96_000 => (
            Format::Hz96000,
            dma::Rate::Hz96000,
            4,
            0x0020_007d,
            0x0001_3f3f,
        ),
        hz => panic!("unexpected native rate {hz}"),
    };
    assert_eq!(profile.format(), format);
    assert_eq!(profile.dma_rate(), dma_rate);
    assert_eq!(profile.dma_rate().hz(), info.rate);
    let now = Cell::new(0);
    let blocked = Cell::new(false);
    let stalled = Cell::new(false);
    let mut io = RegistersModel::new(&now, &blocked, &stalled, info.rate);
    let restore = profile.format().configure_i2s(&mut io).unwrap();
    let mut codec = MutedCodec::new();
    profile.format().configure_codec(&mut codec).unwrap();
    assert_eq!(codec.regs[&0x01000b], rate_code);
    assert_eq!(io.get(CRU + 0x54), fraction);
    assert_eq!(io.get(I2S + 8), ckr);

    let buffers: &'static mut Buffers = Box::leak(Box::new([[[0; 2]; BLOCK_FRAMES]; 2]));
    let transport = Playback::attach_model(
        &mut io,
        || now.get(),
        profile.dma_rate(),
        buffers,
        ADDRESSES,
    )
    .unwrap();
    let size = u32::try_from(data.len()).unwrap();
    let mut mailbox = Mailbox::new();
    let (client, mut worker) = mailbox.split(size);
    let mut workspace = Box::new(Workspace::ZERO);
    let mut decoder = NativeFlac::new(info, size, &mut workspace);
    let mut staged: Box<Staging> = Box::new([[0; 2]; BLOCK_FRAMES]);
    let mut track = Track::new(client, transport, &mut staged).unwrap();
    let mut progress = Progress::Priming;
    let mut injected = false;
    let mut halt_fault = false;
    let mut reads = 0usize;
    let mut saw_stop_pending = false;
    // Each restarted direct transfer can land one service tick late. Bound
    // the whole run with that rounding, one guard block and startup/cleanup.
    let blocks = info.source_frames().unwrap().div_ceil(BLOCK_FRAMES as u64) + 1;
    let max_us = blocks * u64::from(block_us(info.rate).next_multiple_of(SERVICE_US)) + 200_000;
    while u64::from(now.get()) <= max_us {
        if !injected && progress == Progress::Running {
            if matches!(scenario, Scenario::Stop | Scenario::Halt) {
                if scenario == Scenario::Halt {
                    stalled.set(true);
                    blocked.set(true);
                }
                track.request_stop();
                assert_eq!(
                    track.poll(),
                    Progress::Stopping,
                    "Core B has yet to acknowledge Stop"
                );
                assert_eq!(
                    track.halted_outcome(),
                    (scenario == Scenario::Stop).then_some(Outcome::Stopped)
                );
                saw_stop_pending = true;
                injected = true;
            } else if scenario == Scenario::Starve {
                injected = true;
            }
        }
        for _ in 0..8 {
            if !(injected && scenario == Scenario::Starve) || matches!(progress, Progress::Stopping)
            {
                worker.poll(&mut decoder);
            }
            track.poll_input(|offset, dst| {
                reads += 1;
                if scenario == Scenario::ReadFault {
                    return Err(());
                }
                // Model a deferred FAT link and short reads at sector boundaries.
                if reads.is_multiple_of(19) {
                    return Ok(0);
                }
                let offset = offset as usize;
                let count = dst.len().min(512 - offset % 512).min(data.len() - offset);
                dst[..count].copy_from_slice(&data[offset..][..count]);
                Ok(count)
            });
        }
        progress = track.poll_traced(&mut check);
        if let Progress::HaltFault { outcome, error } = progress {
            assert_eq!(outcome, Outcome::Stopped);
            assert_eq!(error, dma::Error::Halt);
            assert_eq!(scenario, Scenario::Halt);
            assert_eq!(track.poll(), progress);
            blocked.set(false);
            track.retry_halt();
            halt_fault = true;
        }
        if matches!(progress, Progress::Complete(_)) {
            break;
        }
        now.set(now.get() + SERVICE_US);
    }
    let expected = match scenario {
        Scenario::Eof => Outcome::End,
        Scenario::ReadFault => Outcome::Failed(Fault::Worker(Status::SourceFault)),
        Scenario::CorruptFrame => Outcome::Failed(Fault::Worker(Status::DecodeFault)),
        Scenario::Stop | Scenario::Halt => Outcome::Stopped,
        Scenario::Starve => Outcome::Failed(Fault::Starved),
    };
    assert_eq!(progress, Progress::Complete(expected));
    assert!(track.worker_status().is_terminal());
    assert_eq!(halt_fault, scenario == Scenario::Halt);
    assert_eq!(
        saw_stop_pending,
        matches!(scenario, Scenario::Stop | Scenario::Halt)
    );
    let counters = track.counters();
    drop(track);
    assert_eq!(io.get(ENABLE), 0);
    assert_eq!(io.get(XFER), 0);
    assert_eq!(io.get(REQUEST), 0x001f_0000);
    restore.restore(&mut io).unwrap();
    assert_eq!(io.get(CRU + 0x54), 0x0bb8_ea60);
    // Model the clock transaction in the verified idle window separately
    // from the stock-parent native playback path.
    let mut clocks = clocks::Controller::from_idle(&mut io).unwrap();
    let boundary = Boundary {
        audio_stopped: true,
        storage_idle: true,
        worker_parked: true,
        other_clients_ready: true,
    };
    for rate in [clocks::Rate::Playback, clocks::Rate::Idle] {
        clocks
            .set_rate(rate, boundary, |actual| actual == Some(rate))
            .unwrap();
    }
    (counters, io.submissions)
}

#[test]
fn dma_arena_rejects_misalignment_overlap_and_out_of_range_addresses() {
    let now = Cell::new(0);
    let blocked = Cell::new(false);
    let stalled = Cell::new(false);
    let mut io = RegistersModel::new(&now, &blocked, &stalled, 96_000);
    let alignment = align_of::<dma::Block>() as u32;
    for addresses in [
        [ADDRESSES[0] + 1, ADDRESSES[1]],
        [ADDRESSES[0], ADDRESSES[0] + alignment],
        [ADDRESSES[0], opendac_board::memory::SYSRAM0.end - alignment],
    ] {
        let buffers = Box::leak(Box::new([[[0; 2]; BLOCK_FRAMES]; 2]));
        let result = Playback::attach_model(
            &mut io,
            || now.get(),
            dma::Rate::Hz96000,
            buffers,
            addresses,
        );
        assert!(matches!(result, Err(dma::Error::Memory)));
    }
    assert_eq!(io.submissions, 0);
}

#[test]
fn real_modules_cover_eof_stop_and_faults() {
    for rate in [44_100, 48_000, 88_200, 96_000] {
        let short = small_flac(rate, 1);
        let mut count = 0;
        let (counters, submitted) = run(&short, Scenario::Eof, |words| {
            assert!(
                words
                    .iter()
                    .all(|&frame| frame == [0xe000_0000, 0x1fff_ffc0])
            );
            count += words.len();
        });
        assert_eq!(count, 512);
        assert_eq!(counters.frames, 512);
        assert_eq!(counters.underflows, 0);
        assert_eq!(submitted, 3); // Full, partial, and silent guard.

        // Corrupt the first frame CRC. The decoder must not publish that frame.
        let mut corrupt = short.clone();
        *corrupt.last_mut().unwrap() ^= 1;
        for (source, scenario) in [
            (&short, Scenario::ReadFault),
            (&corrupt, Scenario::CorruptFrame),
        ] {
            let (counters, submitted) = run(source, scenario, |_| panic!("unvalidated PCM"));
            assert_eq!(counters.frames, 0);
            assert_eq!(submitted, 0);
        }
        let longer = small_flac(rate, 8);
        for scenario in [Scenario::Stop, Scenario::Halt, Scenario::Starve] {
            let (counters, submitted) = run(&longer, scenario, |_| {});
            assert_eq!(counters.underflows, u32::from(scenario == Scenario::Starve));
            if matches!(scenario, Scenario::Stop | Scenario::Halt) {
                assert_eq!(submitted, 1, "Stop must suppress rearm");
            }
        }
    }
}

// A sparse FAT32 image with one file and a sector-sized cluster chain.
const ROOT_LBA: u32 = 513;
const FILE_LBA: u32 = ROOT_LBA + 1;
const STALL_US: u32 = 6_000;

struct StallingSd<'a> {
    now: &'a Cell<u32>,
    stall: &'a Cell<Option<u32>>,
    image: BTreeMap<u32, [u8; 512]>,
    command: sd::Command,
    word: usize,
    stall_commands: usize,
    aborts: usize,
}

impl<'a> StallingSd<'a> {
    fn new(now: &'a Cell<u32>, stall: &'a Cell<Option<u32>>, data: &[u8]) -> Self {
        let mut boot = [0; 512];
        boot[11..13].copy_from_slice(&512u16.to_le_bytes());
        boot[13] = 1;
        boot[14] = 1;
        boot[16] = 1;
        boot[32..36].copy_from_slice(&(ROOT_LBA + 65_525).to_le_bytes());
        boot[36..40].copy_from_slice(&512u32.to_le_bytes());
        boot[44..48].copy_from_slice(&2u32.to_le_bytes());
        boot[510..].copy_from_slice(&[0x55, 0xaa]);
        let mut root = [0; 512];
        root[..11].copy_from_slice(b"TRACK   FLA");
        root[26] = 3;
        root[28..32].copy_from_slice(&(data.len() as u32).to_le_bytes());
        let mut fat = [0; 512];
        let mut image = BTreeMap::from([(0, boot), (ROOT_LBA, root)]);
        let sectors = data.chunks(512);
        let last = sectors.len() - 1;
        for (i, chunk) in sectors.enumerate() {
            let next = if i == last { 0x0fff_ffff } else { i as u32 + 4 };
            fat[(i + 3) * 4..][..4].copy_from_slice(&next.to_le_bytes());
            let mut sector = [0; 512];
            sector[..chunk.len()].copy_from_slice(chunk);
            image.insert(FILE_LBA + i as u32, sector);
        }
        image.insert(1, fat);
        Self {
            now,
            stall,
            image,
            command: sd::Command::Idle,
            word: 0,
            stall_commands: 0,
            aborts: 0,
        }
    }
}

impl Host for StallingSd<'_> {
    fn present(&mut self) -> bool {
        true
    }

    fn poll_idle(&mut self) -> Result<Poll<()>, sd::Error> {
        Ok(Poll::Ready(()))
    }

    fn start(&mut self, command: sd::Command) -> Result<(), sd::Error> {
        if command == sd::Command::Read(FILE_LBA + 1) {
            self.stall_commands += 1;
            if self.stall.get().is_none() {
                self.stall.set(Some(self.now.get()));
            }
        }
        self.command = command;
        self.word = 0;
        Ok(())
    }

    fn poll_response(&mut self) -> Result<Poll<Response>, sd::Error> {
        use sd::Command::*;
        Ok(Poll::Ready(match self.command {
            Idle => Response::NoResponse,
            InterfaceCondition => Response::Short(0x1aa),
            App => Response::Short(0x20),
            OperatingCondition => Response::Short(0xc0ff_8000),
            AllSendCid => Response::Long([1, 2, 3, 4]),
            SendRca => Response::Short(1 << 16),
            SendCsd(1) => Response::Long([0, 0x1000_0000, 0x0009_0000, 0x4000_0000]),
            Select(1) | Status(1) => Response::Short(0x900),
            Read(_) => Response::Short(0),
            _ => unreachable!(),
        }))
    }

    fn poll_data(&mut self) -> Result<Poll<Data>, sd::Error> {
        let sd::Command::Read(lba) = self.command else {
            panic!("expected CMD17");
        };
        if lba == FILE_LBA + 1 && self.now.get() - self.stall.get().unwrap() < STALL_US {
            return Ok(Poll::Pending);
        }
        if self.word == 128 {
            return Ok(Poll::Ready(Data::Complete));
        }
        let start = self.word * 4;
        self.word += 1;
        let bytes = self.image[&lba][start..][..4].try_into().unwrap();
        Ok(Poll::Ready(Data::Word(u32::from_le_bytes(bytes))))
    }

    fn poll_data_into(&mut self, out: &mut [u8]) -> Result<Poll<usize>, sd::Error> {
        let mut bytes = 0;
        for _ in 0..16 {
            if self.word == 128 && bytes != 0 {
                break;
            }
            match self.poll_data()? {
                Poll::Pending => {
                    assert_eq!(bytes, 0);
                    return Ok(Poll::Pending);
                }
                Poll::Ready(Data::Complete) => return Ok(Poll::Ready(0)),
                Poll::Ready(Data::Word(word)) => {
                    out[bytes..][..4].copy_from_slice(&word.to_le_bytes());
                    bytes += 4;
                }
            }
        }
        Ok(Poll::Ready(bytes))
    }

    fn abort(&mut self) {
        self.aborts += 1;
    }
}

#[test]
fn sd_data_stall_allows_dma_rearm_while_cmd17_is_pending() {
    let data = small_flac(96_000, 72);
    let info = StreamInfo::parse(&data).unwrap();
    let profile = Profile::from_stream(info).unwrap();
    let now = Cell::new(0);
    let stall = Cell::new(None);
    let card = OwnedCard::init_owned(StallingSd::new(&now, &stall, &data), sd::NATIVE_LIMITS)
        .unwrap_or_else(|(error, _)| panic!("init: {error:?}"));
    let mut volume = OwnedFat32::mount(StreamingCard::new(card)).unwrap();
    let mut root = volume.root_cursor();
    let DirectoryStep::Entry(entry) = volume.poll_dir(&mut root).unwrap() else {
        panic!("missing test FLAC");
    };
    let mut file = volume.file_cursor(entry).unwrap();
    let blocked = Cell::new(false);
    let stalled = Cell::new(false);
    let mut io = RegistersModel::new(&now, &blocked, &stalled, info.rate);
    let _restore = profile.format().configure_i2s(&mut io).unwrap();
    let buffers = Box::leak(Box::new([[[0; 2]; BLOCK_FRAMES]; 2]));
    let transport = Playback::attach_model(
        &mut io,
        || now.get(),
        profile.dma_rate(),
        buffers,
        ADDRESSES,
    )
    .unwrap();
    let size = data.len() as u32;
    let mut mailbox = Mailbox::new();
    let (client, mut worker) = mailbox.split(size);
    let mut workspace = Box::new(Workspace::ZERO);
    let mut decoder = NativeFlac::new(info, size, &mut workspace);
    let mut staged = Box::new([[0; 2]; BLOCK_FRAMES]);
    let mut track = Track::new(client, transport, &mut staged).unwrap();
    let mut progress = Progress::Priming;
    let mut frames = 0;
    let mut rearmed_during_stall = false;
    while now.get() < 500_000 {
        worker.poll(&mut decoder);
        track.poll_sd(&mut volume, &mut file);
        let before = track.counters().frames;
        progress = track.poll_traced(|dma| {
            for &frame in dma {
                let index = (frames / 512) as u32;
                assert_eq!(
                    frame,
                    [0xe000_0000 + (index << 6), 0x1fff_ffc0 - (index << 6)]
                );
                frames += 1;
            }
        });
        if stall
            .get()
            .is_some_and(|start| now.get() - start < STALL_US)
            && track.counters().frames > before
        {
            assert_eq!(progress, Progress::Running);
            rearmed_during_stall = true;
        }
        if matches!(progress, Progress::Complete(_)) {
            break;
        }
        now.set(now.get() + SERVICE_US);
    }
    assert!(rearmed_during_stall, "CMD17 must straddle a DMA completion");
    assert_eq!(progress, Progress::Complete(Outcome::End));
    assert_eq!(frames, 72 * 512);
    assert_eq!(track.counters().frames, frames as u64);
    assert_eq!(track.counters().underflows, 0);
    let host = volume.into_device().shutdown();
    assert_eq!(host.stall_commands, 1);
    assert_eq!(host.aborts, 1);
}

#[test]
#[ignore = "requires target/hires/{88200,96000}.flac originals and ffmpeg"]
fn both_originals_match_independent_pcm_at_dma_boundary() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/hires");
    println!(
        "Working storage: workspace {}, mailbox {}, staging {}, DMA {} bytes",
        size_of::<Workspace>(),
        size_of::<Mailbox>(),
        size_of::<Staging>(),
        size_of::<Buffers>()
    );
    for rate in [88_200, 96_000] {
        let path = root.join(format!("{rate}.flac"));
        let compressed = fs::read(&path).unwrap();
        assert_recording_matches_reference(&path, &compressed, rate);
    }
}

#[test]
#[ignore = "requires local target/fault/taylor.flac and ffmpeg"]
fn taylor_matches_independent_pcm_at_dma_boundary() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/fault/taylor.flac");
    let compressed = match fs::read(&path) {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("skipping missing fixture {}", path.display());
            return;
        }
        Err(error) => panic!("failed to read {}: {error}", path.display()),
    };
    let info = StreamInfo::parse(&compressed).unwrap();
    assert_eq!(info.rate, 44_100);
    assert_eq!(info.source_frames(), Some(7_525_720));
    assert_recording_matches_reference(&path, &compressed, 44_100);
}

#[cfg(feature = "audio-engine-output-irq")]
#[test]
#[ignore = "requires local target/fault/gracie.flac and ffmpeg"]
fn gracie_flac16_matches_independent_pcm_at_dma_boundary() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/fault/gracie.flac");
    let compressed = fs::read(&path).unwrap();
    let info = StreamInfo::parse(&compressed).unwrap();
    assert_eq!(info.rate, 44_100);
    assert_eq!(info.bits_per_sample(), 16);
    assert_eq!(info.source_frames(), Some(7_262_976));
    let reference = reference_pcm(&path);
    let profile = Profile::from_stream(info).unwrap();
    let now: &'static Cell<u32> = Box::leak(Box::new(Cell::new(0)));
    let blocked = Box::leak(Box::new(Cell::new(false)));
    let stalled = Box::leak(Box::new(Cell::new(false)));
    let io = Box::leak(Box::new(RegistersModel::new(
        now, blocked, stalled, info.rate,
    )));
    let _clock_restore = profile.format().configure_i2s(io).unwrap();
    let buffers = Box::leak(Box::new([[[0; 2]; BLOCK_FRAMES]; 2]));
    let clock: Box<dyn FnMut() -> u32> = Box::new(|| now.get());
    let playback =
        Playback::attach_model(io, clock, profile.dma_rate(), buffers, ADDRESSES).unwrap();
    let dma = Dma {
        playback,
        rendered: Vec::new(),
    };
    let staged = Box::leak(Box::new([[0; 2]; BLOCK_FRAMES]));
    let reserve = Box::leak(Box::new([[0; 3]; RESERVE_FRAMES]));
    let mut profile = [u16::MAX; 2];
    let mut render = render::Render::new(dma, staged, reserve);
    let size = compressed.len() as u32;
    let mut workspace = Box::new(Workspace::ZERO);
    let mut decoder = NativeFlac::new(info, size, &mut workspace);
    let mut mailbox = Mailbox::new();
    let (mut client, mut worker) = mailbox.split(size);

    let start = Instant::now();
    let expected_frames = info.source_frames().unwrap();
    let blocks = expected_frames.div_ceil(BLOCK_FRAMES as u64);
    let max_us = blocks * u64::from(block_us(info.rate).next_multiple_of(SERVICE_US)) + 500_000;
    let mut drained = false;
    while u64::from(now.get()) <= max_us {
        for _ in 0..8 {
            let state = worker.poll(&mut decoder);
            assert!(matches!(state, Status::Running | Status::End));
            client.poll_input(|offset, dst| {
                let offset = offset as usize;
                let count = dst
                    .len()
                    .min(512 - offset % 512)
                    .min(compressed.len() - offset);
                dst[..count].copy_from_slice(&compressed[offset..][..count]);
                Ok::<_, ()>(count)
            });
        }
        let eof = client.status() == Status::End;
        let eof = render.receive(&mut client, eof);
        if render.service_pcm(eof, false, &mut profile).unwrap() {
            drained = true;
            break;
        }
        now.set(now.get() + SERVICE_US);
    }
    assert!(drained, "firmware renderer did not complete");
    assert_eq!(u64::from(render.frames()), expected_frames);
    assert_eq!(render.underflows(), 0);
    assert_eq!(render.direct().rendered.len() * 8, reference.len());
    for (index, (frame, bytes)) in render
        .direct()
        .rendered
        .iter()
        .zip(reference.chunks_exact(8))
        .enumerate()
    {
        let expected = std::array::from_fn(|channel| {
            u32::from_le_bytes(bytes[channel * 4..][..4].try_into().unwrap())
        });
        assert_eq!(*frame, expected, "44.1 kHz frame {index}");
    }
    println!(
        "44.1 kHz/16-bit: {expected_frames} frames through firmware Render in {:.3}s host",
        start.elapsed().as_secs_f64()
    );
}

#[cfg(feature = "audio-engine-output-irq")]
#[test]
fn peq_playback_feedback_tracks_dma_retirement_across_worker_handoff() {
    let now = Box::leak(Box::new(Cell::new(0)));
    let io = Box::leak(Box::new(RegistersModel::new(
        now,
        Box::leak(Box::new(Cell::new(false))),
        Box::leak(Box::new(Cell::new(false))),
        96_000,
    )));
    let _restore = Format::Hz96000.configure_i2s(io).unwrap();
    let buffers = Box::leak(Box::new([[[0; 2]; BLOCK_FRAMES]; 2]));
    let clock: Box<dyn FnMut() -> u32> = Box::new(|| now.get());
    let playback =
        Playback::attach_model(io, clock, dma::Rate::Hz96000, buffers, ADDRESSES).unwrap();
    let mut render = render::Render::new(
        Dma {
            playback,
            rendered: Vec::new(),
        },
        Box::leak(Box::new([[0; 2]; BLOCK_FRAMES])),
        Box::leak(Box::new([[0; 3]; RESERVE_FRAMES])),
    );
    let mut profile = [u16::MAX; 2];
    let mut service = |render: &mut render::Render, eof, paused| {
        let done = render.service_pcm(eof, paused, &mut profile).unwrap();
        now.set(now.get() + SERVICE_US);
        done
    };
    let block = BLOCK_FRAMES as u32;
    let primed = RESERVE_FRAMES as u32;

    assert!(render.push_pcm(&[[0x100; 2]; BLOCK_FRAMES]));
    service(&mut render, false, false);
    assert_eq!(render.peq_playback(true), (0, false, block));
    assert!(render.push_pcm(&vec![[0x100; 2]; RESERVE_FRAMES - BLOCK_FRAMES]));
    for _ in 0..1000 {
        if render.peq_playback(true).0 == block {
            break;
        }
        service(&mut render, false, false);
    }
    assert_eq!(render.peq_playback(true), (block, true, primed - block));

    // A worker handoff restarts PEQ history while DMA keeps playing.
    render.peq.restart();
    assert_eq!(render.peq_playback(true), (block, true, primed - block));
    assert!(render.push_pcm(&[[0x200; 2]; 17]));
    let accepted = primed + 17;
    for _ in 0..200 {
        if render.peq_playback(true).0 == 2 * block {
            break;
        }
        service(&mut render, false, false);
    }
    assert_eq!(
        render.peq_playback(true),
        (2 * block, true, accepted - 2 * block)
    );

    service(&mut render, false, true);
    assert_eq!(
        render.peq_playback(true),
        (2 * block, false, accepted - 2 * block)
    );
    service(&mut render, false, false);
    assert_eq!(
        render.peq_playback(true),
        (2 * block, false, accepted - 2 * block)
    );

    for _ in 0..4000 {
        let done = service(&mut render, true, false);
        let (retired, active, queued) = render.peq_playback(false);
        assert!(!active);
        assert_eq!(retired + queued, accepted);
        if done {
            assert_eq!((retired, queued), (accepted, 0));
            return;
        }
    }
    panic!("modeled DMA did not retire the final PCM");
}

#[cfg(feature = "audio-engine-output-irq")]
#[test]
fn wav_staging_survives_pause_and_drains_partial_dma_tail() {
    use opendac_board::wav::{PcmRange, PcmSource, PcmStep};

    let frames = 2 * RESERVE_FRAMES + 17;
    let range = PcmRange {
        offset: 19,
        frames: frames as u32,
    };
    let expected: Vec<_> = (0..frames)
        .map(|frame| [frame as i16 + 1, -(frame as i16 + 2)])
        .collect();
    let file: Vec<_> = [0; 19]
        .into_iter()
        .chain(
            expected
                .iter()
                .flatten()
                .flat_map(|sample| sample.to_le_bytes()),
        )
        .collect();

    let now = Box::leak(Box::new(Cell::new(0)));
    let blocked = Box::leak(Box::new(Cell::new(false)));
    let stalled = Box::leak(Box::new(Cell::new(false)));
    let io = Box::leak(Box::new(RegistersModel::new(now, blocked, stalled, 48_000)));
    let _restore = Format::Hz48000.configure_i2s(io).unwrap();
    let buffers = Box::leak(Box::new([[[0; 2]; BLOCK_FRAMES]; 2]));
    let clock: Box<dyn FnMut() -> u32> = Box::new(|| now.get());
    let playback =
        Playback::attach_model(io, clock, dma::Rate::Hz48000, buffers, ADDRESSES).unwrap();
    let dma = Dma {
        playback,
        rendered: Vec::new(),
    };
    let staged = Box::leak(Box::new([[0; 2]; BLOCK_FRAMES]));
    let reserve = Box::leak(Box::new([[0; 3]; RESERVE_FRAMES]));
    let mut profile = [u16::MAX; 2];
    let mut render = render::Render::new(dma, staged, reserve);
    assert!(!render.refresh_reserve());
    let mut refresh_admitted = false;
    let mut source = PcmSource::new(range, 7);
    let mut stage = [0; 512];
    let mut eof = false;
    let mut drained = false;
    let mut pause = None;
    let mut settled_pause_frames = None;
    let mut unmuted = false;
    let mut unmute_count = 0;
    for visit in 0..18_000 {
        let tick = now.get();
        if pause.is_none() && render.frames() >= BLOCK_FRAMES as u32 {
            pause = Some(tick + 45_000);
        }
        let paused = pause.is_some_and(|until| tick < until);
        for _ in 0..8 {
            if eof {
                break;
            }
            eof = source
                .poll(
                    &mut stage,
                    |offset, dst| {
                        let start = offset as usize;
                        let count = dst.len().min(512 - start % 512).min(63);
                        dst[..count].copy_from_slice(&file[start..start + count]);
                        Ok::<_, ()>(Some(count))
                    },
                    |chunk| {
                        assert_eq!(chunk.generation, 7);
                        render.push_pcm(chunk.frames)
                    },
                )
                .unwrap()
                == PcmStep::End;
        }
        refresh_admitted |= render.refresh_reserve();
        if paused && pause.unwrap() - tick <= 20_000 {
            let sent = render.frames();
            assert_eq!(*settled_pause_frames.get_or_insert(sent), sent);
        }
        if paused {
            unmuted = false;
        } else if !unmuted && render.has_pcm() {
            let submitted = render.direct().rendered.len();
            unmuted = render
                .unmute(eof, |service| {
                    // Simulate the unmute readback with TX service through it.
                    service()?;
                    unmute_count += 1;
                    Ok(())
                })
                .unwrap();
            assert_eq!(render.direct().rendered.len(), submitted);
            if !unmuted {
                now.set((visit + 1) * SERVICE_US);
                continue;
            }
        }
        if render.service_pcm(eof, paused, &mut profile).unwrap() {
            drained = true;
            break;
        }
        now.set((visit + 1) * SERVICE_US);
    }
    assert!(refresh_admitted);
    assert!(!render.refresh_reserve());
    assert!(drained);
    assert_eq!(profile[1], 0);
    assert_ne!(profile[0], u16::MAX);
    assert!(settled_pause_frames.is_some_and(|n| n < frames as u32));
    assert_eq!(unmute_count, 2);
    assert_eq!(render.frames(), frames as u32);
    assert_eq!(render.underflows(), 0);
    let slots: Vec<_> = expected
        .into_iter()
        .map(|frame| frame.map(|sample| ((sample as i32) << 16) as u32))
        .collect();
    assert_eq!(render.direct().rendered, slots);
}

#[cfg(feature = "audio-engine-output-irq")]
#[test]
fn short_eof_preserves_first_pcm_until_verified_unmute() {
    let now = Box::leak(Box::new(Cell::new(0)));
    let io = Box::leak(Box::new(RegistersModel::new(
        now,
        Box::leak(Box::new(Cell::new(false))),
        Box::leak(Box::new(Cell::new(false))),
        48_000,
    )));
    let _restore = Format::Hz48000.configure_i2s(io).unwrap();
    let buffers = Box::leak(Box::new([[[0; 2]; BLOCK_FRAMES]; 2]));
    let clock: Box<dyn FnMut() -> u32> = Box::new(|| now.get());
    let playback =
        Playback::attach_model(io, clock, dma::Rate::Hz48000, buffers, ADDRESSES).unwrap();
    let mut profile = [u16::MAX; 2];
    let mut render = render::Render::new(
        Dma {
            playback,
            rendered: Vec::new(),
        },
        Box::leak(Box::new([[0; 2]; BLOCK_FRAMES])),
        Box::leak(Box::new([[0; 3]; RESERVE_FRAMES])),
    );
    let frames = [[0x100, -0x100], [0x1234_5600, -0x1234_5600]];
    assert!(render.push_pcm(&frames));

    let mut failed = false;
    for _ in 0..4000 {
        let step = render.unmute(true, |service| {
            service()?;
            Err(67)
        });
        assert!(render.has_pcm());
        assert!(render.direct().rendered.is_empty());
        now.set(now.get() + SERVICE_US);
        match step {
            Ok(false) => (),
            Err(67) => {
                failed = true;
                break;
            }
            other => panic!("unexpected unmute result {other:?}"),
        }
    }
    assert!(failed);
    assert!(render.unmute(true, |service| service()).unwrap());
    assert!(render.direct().rendered.is_empty());

    for _ in 0..4000 {
        if render.service_pcm(true, false, &mut profile).unwrap() {
            let expected = frames.map(|frame| frame.map(|sample| sample as u32));
            assert_eq!(render.direct().rendered, expected);
            assert_eq!(render.frames(), frames.len() as u32);
            assert_eq!(render.underflows(), 0);
            return;
        }
        now.set(now.get() + SERVICE_US);
    }
    panic!("verified unmute never delivered the short track");
}

fn reference_pcm(path: &Path) -> Vec<u8> {
    let reference = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(path)
        .args(["-f", "s32le", "-acodec", "pcm_s32le", "-"])
        .output()
        .unwrap();
    assert!(
        reference.status.success(),
        "{}",
        String::from_utf8_lossy(&reference.stderr)
    );
    reference.stdout
}

fn reference_frame(bytes: &[u8]) -> [u32; 2] {
    std::array::from_fn(|channel| {
        (i32::from_le_bytes(bytes[channel * 4..][..4].try_into().unwrap()) >> 2) as u32
    })
}

fn assert_recording_matches_reference(path: &Path, compressed: &[u8], rate: u32) {
    let reference = reference_pcm(path);
    let mut frames = 0;
    let start = Instant::now();
    let (counters, submitted) = run(compressed, Scenario::Eof, |words| {
        for frame in words {
            let bytes = &reference[frames * 8..][..8];
            assert_eq!(*frame, reference_frame(bytes), "{rate} Hz frame {frames}");
            frames += 1;
        }
    });
    let elapsed = start.elapsed().as_secs_f64();
    assert_eq!(frames * 8, reference.len());
    assert_eq!(counters.frames, frames as u64);
    assert_eq!(submitted, frames.div_ceil(BLOCK_FRAMES) + 1);
    assert_eq!(counters.underflows, 0);
    let duration = frames as f64 / f64::from(rate);
    println!(
        "{rate} Hz: {frames} frames, {submitted} DMA blocks, {duration:.3}s audio in {elapsed:.3}s host ({:.1}× real time)",
        duration / elapsed
    );
}
