//! Native PCM playback session. Core A owns storage service, DMA and the codec.
use super::native_output::Output;
#[cfg(feature = "audio-engine")]
use echolab_board::wav::{PcmRange, PcmSource, PcmStep};
use echolab_board::{
    clocks::playback::{self, Boundary, Rate},
    codec::native::ClockRestore,
    core_start::capture_hardware,
    decode_core::{Status, hardware},
    i2s::dma::{self, Playback, State},
    native_pipeline::Staging,
    panel_bus::Registers,
};

#[cfg(not(feature = "audio-engine"))]
use echolab_board::{flac::StreamInfo, native_pipeline::Profile};

#[path = "native/render.rs"]
mod render;
#[path = "native/ring.rs"]
mod ring;
#[path = "native/source.rs"]
mod source;
#[cfg(not(feature = "live-native-full"))]
#[path = "native/throughput.rs"]
mod throughput;
#[path = "native/timing.rs"]
mod timing;
use render::Render;
#[cfg(feature = "audio-engine-irq")]
#[path = "native/irq.rs"]
mod irq;

#[cfg(feature = "audio-engine-irq")]
#[repr(C)]
union DmaMemory {
    direct: core::mem::ManuallyDrop<dma::Buffers>,
    linked: core::mem::ManuallyDrop<irq::Storage>,
}

#[cfg(not(feature = "audio-engine-irq"))]
type DmaMemory = dma::Buffers;
#[cfg(not(feature = "live-native-full"))]
use throughput::Throughput;
use timing::{Mmio, now_us, settle};

#[repr(C)]
pub struct Scratch {
    buffers: DmaMemory,
    staged: Staging,
    timer: timing::Timer,
    io: Mmio,
}

core::arch::global_asm!(
    ".global __native_input_size",
    ".set __native_input_size, {bytes}",
    bytes = const source::BYTES,
);

// FlacArena validates this complete prefix through __flac_fat before start.
const FAT_OFFSET: usize = (37 + 32) * 1024;
const RESERVE_FRAMES: usize = (FAT_OFFSET - size_of::<Scratch>() - source::BYTES) / 8;
type Reserve = [[i32; 2]; RESERVE_FRAMES];

#[repr(C)]
struct Arena {
    scratch: Scratch,
    reserve: Reserve,
    input: [u8; source::BYTES],
}

const _: () = assert!(
    core::mem::offset_of!(Scratch, buffers) == 0
        && core::mem::offset_of!(Arena, scratch) == 0
        && core::mem::offset_of!(Arena, reserve) == size_of::<Scratch>()
        && core::mem::offset_of!(Arena, input) == size_of::<Scratch>() + size_of::<Reserve>()
        && size_of::<Arena>() <= FAT_OFFSET
);

#[cfg(not(feature = "audio-engine-irq"))]
const _: () = assert!(size_of::<Scratch>() == 11_532);

#[cfg(feature = "audio-engine-irq")]
core::arch::global_asm!(
    ".global __native_irq_scratch_size, __native_irq_storage_size",
    ".set __native_irq_scratch_size, {scratch}",
    ".set __native_irq_storage_size, {storage}",
    scratch = const size_of::<Scratch>(),
    storage = const size_of::<irq::Storage>(),
);

type Dma = Playback<'static, Mmio, fn() -> u32>;
type Clocks = playback::Controller<playback::Mmio>;

const OPENING: u32 = 1;
const PLAYING: u32 = 2;
const CLOSING: u32 = 3;
const FINISHED: u32 = 4;
const FAILED: u32 = 5;
const QUARANTINE: u32 = 6;
const STORAGE: u32 = 7;
const SHUTDOWN_TIMED: u32 = 1 << 31;

const GRF_INTER: u32 = 0x5001_00c4;
const HIGHRAM_RESPONSE: u32 = 3 << 14;

fn ram_timing(value: u32) -> bool {
    Mmio.write(GRF_INTER, HIGHRAM_RESPONSE << 16 | value);
    echolab_board::decode_core::boot::synchronize_before_release();
    Mmio.read(GRF_INTER) & HIGHRAM_RESPONSE == value
}

const QUIET: Boundary = Boundary {
    audio_stopped: true,
    storage_idle: true,
    worker_parked: true,
    other_clients_ready: true,
};

#[derive(Clone, Copy)]
pub(super) enum TrackPlan {
    #[cfg(not(feature = "audio-engine"))]
    Flac(StreamInfo, u32),
    #[cfg(feature = "audio-engine")]
    Compressed(hardware::CompressedPlan, u32),
    #[cfg(feature = "audio-engine")]
    Wav(PcmRange),
}

#[repr(u8)]
#[derive(Clone, Copy, Default)]
pub(super) enum OutputMode {
    Direct = 0,
    #[default]
    Digital = 1,
    #[cfg(feature = "audio-engine-output-irq")]
    CodecIrq = 2,
}

impl OutputMode {
    pub(super) fn from_request(value: u8) -> Self {
        match value {
            0 => Self::Direct,
            #[cfg(feature = "audio-engine-output-irq")]
            2 => Self::CodecIrq,
            _ => Self::Digital,
        }
    }
}

pub struct Player {
    clocks: Option<Clocks>,
    saved_ram_timing: u16,
    pacing_start: u32,
    route: Option<ClockRestore>,
    worker: Option<hardware::HardwareWorker>,
    output: Option<Output>,
    render: Option<Render>,
    source: Option<source::Source>,
    #[cfg(feature = "audio-engine")]
    wav: Option<(PcmSource, &'static mut [u8; 512])>,
    #[cfg(feature = "audio-engine")]
    generation: u32,
    #[cfg(feature = "audio-engine")]
    wav_eof: bool,
    stats: [u32; 14],
    #[cfg(not(feature = "live-native-full"))]
    throughput: Throughput,
    #[cfg(not(feature = "live-native-full"))]
    last: u32,
    #[cfg(not(feature = "live-native-full"))]
    started: bool,
    stopping: bool,
    output_stopped: bool,
    digital_only: bool,
    shutdown_timed: bool,
}

impl Player {
    pub const fn new() -> Self {
        Self {
            clocks: None,
            saved_ram_timing: 0,
            pacing_start: 0,
            route: None,
            worker: None,
            output: None,
            render: None,
            source: None,
            #[cfg(feature = "audio-engine")]
            wav: None,
            #[cfg(feature = "audio-engine")]
            generation: 0,
            #[cfg(feature = "audio-engine")]
            wav_eof: false,
            stats: [0; 14],
            #[cfg(not(feature = "live-native-full"))]
            throughput: Throughput::new(),
            #[cfg(not(feature = "live-native-full"))]
            last: 0,
            #[cfg(not(feature = "live-native-full"))]
            started: false,
            stopping: false,
            output_stopped: false,
            digital_only: true,
            shutdown_timed: false,
        }
    }

    pub fn status(&self) -> [u32; 14] {
        self.stats
    }

    #[cfg(not(feature = "live-native-full"))]
    pub fn throughput(&self) -> [u32; 14] {
        self.throughput.report()
    }

    pub fn busy(&self) -> bool {
        matches!(
            self.stats[0],
            OPENING | PLAYING | CLOSING | QUARANTINE | STORAGE
        )
    }

    /// The caller reserves scratch, Core B memory, DMAC1, SD, codec, I²S1,
    /// and the APLL transition boundary until busy() becomes false.
    /// The only admitted handoff is the observed USB Loader clock profile.
    pub unsafe fn start(
        &mut self,
        scratch: *mut Scratch,
        plan: TrackPlan,
        mode: OutputMode,
    ) -> Result<(), u8> {
        if self.busy() {
            return Err(1);
        }
        #[cfg(feature = "audio-engine")]
        let generation = self.generation.wrapping_add(1);
        *self = Self::new();
        #[cfg(feature = "audio-engine")]
        {
            self.generation = generation;
        }
        self.digital_only = matches!(mode, OutputMode::Digital);
        #[cfg(not(feature = "audio-engine"))]
        {
            let TrackPlan::Flac(info, _) = plan;
            self.stats[1] = info.rate;
            self.stats[3] = info.source_frames().unwrap_or(0).min(u64::from(u32::MAX)) as u32;
        }
        let result = unsafe { self.arm(scratch, plan, mode) };
        if let Err(code) = result {
            self.fault(code);
            if self.stats[0] != QUARANTINE {
                self.stats[0] = if self.clocks.is_some() {
                    STORAGE
                } else {
                    FAILED
                };
            }
        }
        result
    }

    unsafe fn arm(
        &mut self,
        scratch: *mut Scratch,
        plan: TrackPlan,
        _mode: OutputMode,
    ) -> Result<(), u8> {
        let digital_only = self.digital_only;
        #[cfg(not(feature = "audio-engine"))]
        let (format, dma_rate) = {
            let TrackPlan::Flac(info, size) = plan;
            let profile = Profile::from_stream(info)
                .filter(|_| size > 42)
                .ok_or(2u8)?;
            (profile.format(), profile.dma_rate())
        };
        #[cfg(feature = "audio-engine")]
        let (format, dma_rate) = match plan {
            TrackPlan::Compressed(plan, frames) => {
                use echolab_board::codec::native::Format;
                let (format, rate) = match plan.output_hz() {
                    44_100 => (Format::Hz44100, dma::Rate::Hz44100),
                    48_000 => (Format::Hz48000, dma::Rate::Hz48000),
                    88_200 => (Format::Hz88200, dma::Rate::Hz88200),
                    96_000 => (Format::Hz96000, dma::Rate::Hz96000),
                    _ => return Err(2),
                };
                self.stats[1] = rate.hz();
                self.stats[3] = frames;
                (format, rate)
            }
            TrackPlan::Wav(range) => {
                self.stats[1] = PcmSource::RATE_HZ;
                self.stats[3] = range.frames;
                (
                    echolab_board::codec::native::Format::Hz48000,
                    dma::Rate::Hz48000,
                )
            }
        };
        let arena = timing::arena();
        let arena_scratch = unsafe { &raw mut (*arena).scratch };
        if scratch != arena_scratch {
            return Err(3);
        }
        let handoff = unsafe { capture_hardware() };
        if handoff.validate().is_err() {
            return Err(3);
        }
        let scratch = arena_scratch;
        if !timing::ready() || !timing::audio_idle() {
            return Err(4);
        }

        let mut clocks =
            playback::Controller::from_idle(unsafe { playback::Mmio::new() }).map_err(|_| 5u8)?;
        #[cfg(feature = "audio-engine")]
        let compressed = matches!(plan, TrackPlan::Compressed(..));
        #[cfg(not(feature = "audio-engine"))]
        let compressed = true;
        let rx = if compressed {
            Some(
                unsafe { hardware::prepare_local_rx(handoff) }.map_err(|fault| {
                    self.stats[13] = fault.code();
                    if matches!(fault, hardware::StartFault::SramReadback(_)) {
                        self.stats[0] = QUARANTINE;
                    }
                    8u8
                })?,
            )
        } else {
            None
        };
        self.saved_ram_timing = (Mmio.read(GRF_INTER) & HIGHRAM_RESPONSE) as u16;
        if !ram_timing(HIGHRAM_RESPONSE) {
            if !ram_timing(self.saved_ram_timing.into()) {
                self.stats[0] = QUARANTINE;
            }
            return Err(6);
        }
        if clocks
            .set_rate(Rate::Playback, QUIET, timing::verify)
            .is_err()
        {
            if clocks.confirmed().is_none() {
                self.stats[0] = QUARANTINE;
                self.clocks = Some(clocks);
            } else if !ram_timing(self.saved_ram_timing.into()) {
                self.stats[0] = QUARANTINE;
            }
            return Err(6);
        }
        self.clocks = Some(clocks);

        self.route = match format.configure_i2s_for_rate(&mut Mmio, Rate::Playback) {
            Ok(route) => Some(route),
            Err(error) => {
                if error == echolab_board::codec::native::ClockError::Restore {
                    self.stats[0] = QUARANTINE;
                }
                return Err(7);
            }
        };

        if let Some(rx) = rx {
            #[cfg(not(feature = "audio-engine"))]
            let start = {
                let TrackPlan::Flac(info, size) = plan;
                unsafe { hardware::start(info, size, rx, settle) }
            };
            #[cfg(feature = "audio-engine")]
            let start = {
                let TrackPlan::Compressed(plan, _) = plan else {
                    unreachable!();
                };
                unsafe { hardware::start_compressed(plan, rx, settle) }
            };
            match start {
                Ok(worker) => self.worker = Some(worker),
                Err(mut error) => {
                    self.stats[13] = error.fault.code();
                    if error.cleanup.is_err() && error.retry_retire(settle).is_err() {
                        self.quarantine(12);
                    }
                    return Err(8);
                }
            }
        }

        // SAFETY: the caller excludes the legacy and USB arena overlays.
        // Initialize before creating any references. All subsequent borrows
        // are of disjoint fields. Core B uses its own workspace and mailbox.
        unsafe { arena.write_bytes(0, 1) };
        timing::rebase();
        #[cfg(feature = "audio-engine-irq")]
        let linked = !matches!(_mode, OutputMode::Direct)
            && matches!(plan, TrackPlan::Compressed(..))
            && dma_rate.hz() >= 88_200;
        #[cfg(not(feature = "audio-engine-irq"))]
        let linked = false;
        // Only one transport borrows the buffer overlay and its MMIO owner.
        let render = if linked {
            #[cfg(feature = "audio-engine-irq")]
            {
                unsafe { irq::Stream::attach(&mut (*scratch).io, dma_rate) }.map(|stream| {
                    Render::new_linked(
                        stream,
                        unsafe { &mut (*scratch).staged },
                        unsafe { &mut (*arena).reserve },
                        digital_only,
                    )
                })
            }
            #[cfg(not(feature = "audio-engine-irq"))]
            unreachable!()
        } else {
            #[cfg(feature = "audio-engine-irq")]
            let buffers = unsafe { &mut *(*scratch).buffers.direct };
            #[cfg(not(feature = "audio-engine-irq"))]
            let buffers = unsafe { &mut (*scratch).buffers };
            unsafe {
                Playback::attach(&mut (*scratch).io, now_us as fn() -> u32, dma_rate, buffers)
            }
            .map(|dma| {
                Render::new(
                    dma,
                    unsafe { &mut (*scratch).staged },
                    unsafe { &mut (*arena).reserve },
                    digital_only,
                )
            })
        }
        .map_err(|error| {
            self.stats[12] = error as u32 + 1;
            9u8
        })?;
        self.render = Some(render);
        match plan {
            #[cfg(not(feature = "audio-engine"))]
            TrackPlan::Flac(_, size) => {
                self.source = Some(source::Source::new(unsafe { &mut (*arena).input }, size));
            }
            #[cfg(feature = "audio-engine")]
            TrackPlan::Compressed(plan, _) => {
                self.source = Some(source::Source::new(
                    unsafe { &mut (*arena).input },
                    plan.size(),
                ));
            }
            #[cfg(feature = "audio-engine")]
            TrackPlan::Wav(range) => {
                // WAV owns this part of the unused compressed read-ahead arena.
                let stage = unsafe { (&mut (*arena).input)[..512].first_chunk_mut().unwrap() };
                self.wav = Some((PcmSource::new(range, self.generation), stage));
            }
        }
        self.output = Some(Output::new(format, digital_only));
        if let Err(error) = self.output.as_mut().unwrap().prepare() {
            self.fault(error);
            self.stopping = true;
        }
        self.stats[0] = OPENING;
        Ok(())
    }

    pub fn input(&mut self, read: impl FnOnce(u32, &mut [u8]) -> Result<usize, ()>) {
        if self.stats[0] != PLAYING || self.stopping {
            return;
        }
        // play() validates CAL before each bounded foreground input burst.
        // The mailbox still checks STOP, terminal status and request ownership.
        let stats = &mut self.stats;
        let source = self.source.as_mut().unwrap();
        #[cfg(not(feature = "live-native-full"))]
        let throughput = &mut self.throughput;
        source.poll(|offset, dst| {
            #[cfg(not(feature = "live-native-full"))]
            let start = timing::ticks();
            let result = read(offset, dst);
            #[cfg(not(feature = "live-native-full"))]
            let elapsed = timing::elapsed_us(start);
            stats[11] = stats[11].saturating_add(1);
            #[cfg(not(feature = "live-native-full"))]
            {
                stats[10] = stats[10].max(elapsed);
                if let Ok(bytes) = result {
                    throughput.file_read(bytes);
                }
            }
            result
        });
        #[cfg(not(feature = "live-native-full"))]
        let now = throughput.input_tick(now_us());
        let client = self.worker.as_mut().unwrap().client();
        #[cfg(feature = "live-native-full")]
        client.poll_input(|offset, dst| source.deliver(offset, dst));
        #[cfg(not(feature = "live-native-full"))]
        client.poll_input(|offset, dst| {
            let result = source.deliver(offset, dst);
            if let Ok(bytes) = result {
                throughput.delivered(bytes);
                throughput.input_wait(now, bytes);
            }
            result
        });
    }

    #[cfg(feature = "audio-engine")]
    pub(super) fn wav_input(
        &mut self,
        read: impl FnOnce(u64, &mut [u8]) -> Result<Option<usize>, ()>,
    ) -> bool {
        if self.stopping || self.wav_eof {
            return false;
        }
        let generation = self.generation;
        let render = self.render.as_mut().unwrap();
        let (source, stage) = self.wav.as_mut().unwrap();
        let result = source.poll(
            stage,
            |offset, dst| {
                self.stats[11] = self.stats[11].saturating_add(1);
                read(offset, dst)
            },
            |chunk| chunk.generation == generation && render.push_pcm(chunk.frames),
        );
        match result {
            Ok(PcmStep::Progress | PcmStep::Pending) => true,
            Ok(PcmStep::End) => {
                self.wav_eof = true;
                false
            }
            Ok(PcmStep::Backpressure | PcmStep::Stopped) => false,
            Ok(PcmStep::Faulted) | Err(_) => {
                self.fault(26);
                self.stopping = true;
                false
            }
        }
    }

    #[cfg(feature = "audio-engine")]
    pub(super) fn can_browse(&self, paused: bool) -> bool {
        self.stats[0] == PLAYING
            && !self.stopping
            && (paused || self.render.as_ref().is_some_and(Render::browse_reserve))
    }

    pub fn service(&mut self, stop: bool, paused: bool, volume: u8) {
        if !matches!(self.stats[0], OPENING | PLAYING | CLOSING) {
            return;
        }
        self.stopping |= stop;
        #[cfg(not(feature = "live-native-full"))]
        let now = {
            let now = now_us();
            if self.started && self.last != 0 {
                self.stats[7] = self.stats[7].max(now.wrapping_sub(self.last));
            }
            self.last = now;
            now
        };
        let result = match self.stats[0] {
            OPENING => self.open(),
            PLAYING => self.play(
                #[cfg(not(feature = "live-native-full"))]
                now,
                paused,
                if self.digital_only { 100 } else { volume },
            ),
            _ => self.close(),
        };
        if let Some(render) = self.render.as_mut() {
            self.stats[2] = render.frames();
            self.stats[5] = render.submissions;
            self.stats[6] = render.underflows();
            #[cfg(feature = "audio-engine-irq")]
            {
                self.stats[7] = render.irq_timing();
            }
            // Preserve the original DMA fault in the low byte on abort timeout.
            self.stats[12] = render.error;
            if result == Err(11) {
                self.stats[12] |= render.halt_detail() << 8;
            }
        }
        if let Err(error) = result {
            self.fault(error);
            if !self.digital_only
                && !self.output_stopped
                && let Some(render) = self.render.as_mut()
                && render.state() == State::Fault
                && let Some(output) = self.output.as_mut().filter(|o| o.owned())
            {
                mute_dma_fault(render, output);
            }
            if self.stats[0] == CLOSING {
                self.quarantine(error);
            } else {
                self.stopping = true;
                self.stats[0] = CLOSING;
            }
        }
    }

    fn open(&mut self) -> Result<(), u8> {
        let render = self.render.as_mut().unwrap();
        render.silence()?;
        if !timing::tx_running() {
            return Ok(());
        }
        if !self.stopping {
            // A matching divider readback does not prove the active LRCK.
            // Compare equal DMA boundaries after the initial FIFO prefill
            // while the codec is still muted. Continue servicing USB.
            const _: () = assert!(dma::BLOCK_FRAMES == 480);
            let frames = render.wire_frames();
            if frames < 480 {
                return Ok(());
            }
            if self.pacing_start == 0 {
                self.pacing_start = now_us() | 1;
            }
            if frames < 5 * 480 {
                return Ok(());
            }
            let elapsed = now_us().wrapping_sub(self.pacing_start);
            // Four complete blocks at the validated native stream rate.
            let expected = 1_920_000_000 / self.stats[1];
            if elapsed.abs_diff(expected) > 500 {
                self.stats[13] = elapsed;
                return Err(25);
            }
            self.output
                .as_mut()
                .unwrap()
                .start(&mut || render.silence())?;
            #[cfg(not(feature = "live-native-full"))]
            {
                self.started = true;
            }
        }
        self.stats[0] = if self.stopping { CLOSING } else { PLAYING };
        #[cfg(not(feature = "live-native-full"))]
        {
            self.last = now_us();
            self.throughput.begin(self.last);
        }
        Ok(())
    }

    fn play(
        &mut self,
        #[cfg(not(feature = "live-native-full"))] now: u32,
        paused: bool,
        volume: u8,
    ) -> Result<(), u8> {
        #[cfg(feature = "audio-engine")]
        if let Some((source, _)) = self.wav.as_mut() {
            if self.stopping {
                source.stop();
                self.stats[0] = CLOSING;
            } else if self
                .render
                .as_mut()
                .unwrap()
                .service_pcm(self.wav_eof, paused, volume)?
            {
                self.stats[0] = CLOSING;
            }
            return Ok(());
        }
        #[cfg(not(feature = "live-native-full"))]
        let sample_cal = self.throughput.play_tick(now);
        let worker = self.worker.as_mut().unwrap();
        worker.check().map_err(|fault| {
            self.stats[13] = worker_detail(fault);
            10u8
        })?;
        let client = worker.client();
        #[cfg(not(feature = "live-native-full"))]
        if sample_cal {
            self.throughput.cal(client.timing());
        }
        let status = client.status();
        self.stats[8] = status as u32;
        if status.is_terminal() && status != Status::End {
            return Err(16 + status as u8);
        }
        let render = self.render.as_mut().unwrap();
        if self.stopping {
            client.request_stop();
            self.stats[0] = CLOSING;
        } else if render.play(
            client,
            status == Status::End,
            paused,
            volume,
            #[cfg(not(feature = "live-native-full"))]
            &mut self.throughput,
        )? {
            self.stats[0] = CLOSING;
        }
        Ok(())
    }

    fn close(&mut self) -> Result<(), u8> {
        if let Some(worker) = self.worker.as_mut() {
            worker.client().request_stop();
        }
        let render = self.render.as_mut().unwrap();
        if !self.output_stopped {
            let was_faulted = render.state() == State::Fault;
            let clocked = match render.silence() {
                Ok(()) => true,
                Err(code) => {
                    if self.stats[4] == 0 {
                        self.stats[4] = u32::from(code);
                    }
                    false
                }
            };
            if clocked && !render.tail_complete() {
                return Ok(());
            }
            if let Some(output) = self.output.as_mut().filter(|o| o.owned()) {
                if !self.digital_only && render.state() == State::Fault {
                    if was_faulted {
                        render.service_fault_silence();
                    } else {
                        mute_dma_fault(render, output);
                    }
                }
                output.stop(&mut || {
                    if self.digital_only && !clocked {
                        Ok(())
                    } else if render.state() != State::Fault {
                        render.silence()
                    } else if render.service_fault_silence() {
                        Ok(())
                    } else {
                        Err(24)
                    }
                })?;
            }
            self.output_stopped = true;
        }
        if !render.abort().map_err(|_| 11u8)? {
            return Ok(());
        }
        if let Some(output) = self.output.as_mut().filter(|o| o.owned()) {
            let timed = output.shutdown_timed();
            output.release()?;
            self.shutdown_timed = timed;
        }
        self.output = None;
        self.render = None;
        self.source = None;
        #[cfg(feature = "audio-engine")]
        {
            self.wav = None;
        }
        self.stats[0] = STORAGE;
        Ok(())
    }

    /// Caller has disabled pending storage activity and must keep audio,
    /// storage and all other APLL clients quiescent through the transition.
    pub fn storage_idle(&mut self) {
        if self.stats[0] != STORAGE {
            return;
        }
        if let Some(worker) = self.worker.as_mut() {
            #[cfg(not(feature = "live-native-full"))]
            self.throughput.cal(worker.client().timing());
            if worker.retire(settle).is_err() {
                self.quarantine(12);
                return;
            }
        }
        self.worker = None;
        if let Some(route) = &self.route
            && route.restore(&mut Mmio).is_err()
        {
            self.quarantine(13);
            return;
        }
        self.route = None;
        if let Some(clocks) = self.clocks.as_mut()
            && (!timing::audio_idle()
                || clocks.set_rate(Rate::Idle, QUIET, timing::verify).is_err())
        {
            self.quarantine(14);
            return;
        }
        if self.clocks.is_some() && !ram_timing(self.saved_ram_timing.into()) {
            self.quarantine(16);
            return;
        }
        self.clocks = None;
        self.stats[0] = if self.stats[4] == 0 {
            if self.shutdown_timed {
                self.stats[13] |= SHUTDOWN_TIMED;
            }
            FINISHED
        } else {
            FAILED
        };
    }

    /// Retain the hardware reservation if SD retirement cannot be verified.
    pub(super) fn storage_failed(&mut self) {
        if self.stats[0] == STORAGE {
            self.quarantine(15);
        }
    }

    fn fault(&mut self, error: u8) {
        if self.stats[4] == 0 {
            self.stats[4] = u32::from(error);
        }
    }

    fn quarantine(&mut self, error: u8) {
        #[cfg(feature = "audio-engine-irq")]
        if let Some(render) = self.render.as_mut() {
            render.disarm();
        }
        self.stats[9] = u32::from(error);
        self.stats[0] = QUARANTINE;
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.as_mut() {
            worker.client().request_stop();
        }
        #[cfg(feature = "audio-engine-irq")]
        if let Some(render) = self.render.as_mut() {
            render.disarm();
        }
        // DMA cleanup can write MMIO or stop clocks the codec still needs.
        if let Some(render) = self.render.take() {
            core::mem::forget(render);
        }
    }
}

#[inline(never)]
fn mute_dma_fault(render: &mut Render, output: &mut Output) {
    render.service_fault_silence();
    output.mute_fault(&mut || {
        render.service_fault_silence();
    });
}

fn worker_detail(fault: hardware::WorkerFault) -> u32 {
    let detail = match fault {
        hardware::WorkerFault::Retired => 0x200,
        hardware::WorkerFault::Reset(value) => 0x1000_0000 | value,
        hardware::WorkerFault::Gate(value) => 0x2000_0000 | value,
        hardware::WorkerFault::Core(value) => 0x3000_0000 | value,
    };
    detail & !SHUTDOWN_TIMED
}
