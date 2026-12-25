//! Native PCM playback session. Core A owns storage service, DMA and the codec.

use super::native_output::{EMERGENCY_MUTE_FAILED, Output};
use opendac_board::registers::GRF_INTER_CON;

use opendac::signal::{Live, Signal};
use opendac_board::wav::{PcmRange, PcmSource, PcmStep};
use opendac_board::{
    clocks::playback::{self, Boundary, Rate},
    codec::native::ClockRestore,
    core_start::capture_hardware,
    decode_core::{Status, hardware},
    i2s::dma::{self, Playback, State},
    native_pipeline::Staging,
    panel_bus::Registers,
};

#[path = "native/render.rs"]
mod render;
#[path = "native/ring.rs"]
mod ring;
#[path = "native/source.rs"]
mod source;

#[path = "native/timing.rs"]
mod timing;
use render::Render;

#[path = "native/volume.rs"]
mod volume;
use volume::Volume;

#[path = "native/irq.rs"]
mod irq;

#[repr(C)]
union DmaMemory {
    direct: core::mem::ManuallyDrop<dma::Buffers>,
    linked: core::mem::ManuallyDrop<irq::Storage>,
}

use timing::{Mmio, now_us, settle};

#[repr(C)]
pub struct Scratch {
    buffers: DmaMemory,
    staged: Staging,
    timer: timing::Timer,
    io: Mmio,
}

// FlacArena validates this complete prefix through __flac_fat before start.
const FAT_OFFSET: usize = (37 + 32) * 1024;
const RESERVE_FRAMES: usize = (FAT_OFFSET - size_of::<Scratch>() - source::BYTES) / 6;
type Reserve = [ring::PackedFrame; RESERVE_FRAMES];

#[repr(C)]
struct Arena {
    scratch: Scratch,
    reserve: Reserve,
    input: [u8; source::BYTES],
}

// The linker places the arena at CODEC_BASE. Align Live inside the byte
// workspace without adding padding to the DMA scratch or moving the input.
const LIVE_ALIGN: usize = align_of::<Live>();
const INPUT_OFFSET: usize = core::mem::offset_of!(Arena, input);
const LIVE_OFFSET: usize = INPUT_OFFSET.next_multiple_of(LIVE_ALIGN) - INPUT_OFFSET;

const _: () = assert!(
    (opendac::nano_layout::CODEC_BASE as usize).is_multiple_of(LIVE_ALIGN)
        && LIVE_OFFSET + size_of::<Live>() <= source::BYTES
        && core::mem::offset_of!(Scratch, buffers) == 0
        && core::mem::offset_of!(Arena, scratch) == 0
        && core::mem::offset_of!(Arena, reserve) == size_of::<Scratch>()
        && INPUT_OFFSET == size_of::<Scratch>() + size_of::<Reserve>()
        && size_of::<Arena>() <= FAT_OFFSET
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

const GRF_INTER: u32 = GRF_INTER_CON;
const HIGHRAM_RESPONSE: u32 = 3 << 14;

fn ram_timing(value: u32) -> bool {
    Mmio.write(GRF_INTER, HIGHRAM_RESPONSE << 16 | value);
    opendac_board::decode_core::boot::synchronize_before_release();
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
    Compressed(hardware::CompressedPlan, u32),

    Wav(PcmRange),
    Tool(Signal),
}

#[repr(u8)]
#[derive(Clone, Copy, Default)]
pub(super) enum OutputMode {
    #[cfg(feature = "bench-gain")]
    Direct = 0,
    #[cfg(feature = "bench-gain")]
    #[default]
    Digital = 1,

    #[cfg_attr(not(feature = "bench-gain"), default)]
    CodecIrq = 2,
}

impl OutputMode {
    pub(super) fn headphones(self) -> bool {
        match self {
            #[cfg(feature = "bench-gain")]
            Self::Digital => false,
            _ => true,
        }
    }

    fn allows_linked_dma(self) -> bool {
        match self {
            #[cfg(feature = "bench-gain")]
            Self::Direct => false,
            _ => true,
        }
    }

    pub(super) fn from_request(value: u8) -> Option<Self> {
        match value {
            #[cfg(feature = "bench-gain")]
            0 => Some(Self::Direct),
            #[cfg(feature = "bench-gain")]
            1 => Some(Self::Digital),
            2 => Some(Self::CodecIrq),
            _ => None,
        }
    }
}

pub struct Player {
    clocks: Option<Clocks>,
    saved_ram_timing: u16,
    pacing_start: u32,
    route: Option<ClockRestore>,
    rx: Option<hardware::PreparedRx>,
    pub(super) chaining: bool,
    pub(super) probing: bool,
    pub(super) track_end: bool,
    origin: u32,
    boundary: Option<u32>,
    worker: Option<hardware::HardwareWorker>,
    output: Option<Output>,
    render: Option<Render>,
    source: Option<source::Source>,

    wav: Option<(PcmSource, &'static mut [u8; 512])>,
    tool: Option<(&'static mut Live, Signal)>,

    generation: u32,

    wav_eof: bool,
    stats: [u32; 14],

    stopping: bool,
    output_stopped: bool,
    digital_only: bool,
    volume: Volume,
    shutdown_timed: bool,
}

impl Player {
    pub const fn new() -> Self {
        Self {
            clocks: None,
            saved_ram_timing: 0,
            pacing_start: 0,
            route: None,
            rx: None,
            chaining: false,
            probing: false,
            track_end: false,
            origin: 0,
            boundary: None,
            worker: None,
            output: None,
            render: None,
            source: None,

            wav: None,
            tool: None,

            generation: 0,

            wav_eof: false,
            stats: [0; 14],

            stopping: false,
            output_stopped: false,
            digital_only: true,
            volume: Volume::new(),
            shutdown_timed: false,
        }
    }

    pub fn take_peaks(&mut self) -> [u16; 2] {
        self.render.as_mut().map_or([0; 2], Render::take_peaks)
    }

    pub fn status(&self) -> [u32; 14] {
        self.stats
    }

    pub fn busy(&self) -> bool {
        matches!(
            self.stats[0],
            OPENING | PLAYING | CLOSING | QUARANTINE | STORAGE
        )
    }

    pub(super) fn audio_released(&self) -> bool {
        self.render.is_none() && self.output.is_none()
    }

    /// # Safety
    ///
    /// The caller reserves scratch, Core B memory, DMAC1, SD, codec, I²S1,
    /// and the APLL transition boundary until busy() becomes false.
    /// The only admitted handoff is the observed USB Loader clock profile.
    #[expect(unsafe_code)]
    pub unsafe fn start(
        &mut self,
        scratch: *mut Scratch,
        plan: TrackPlan,
        mode: OutputMode,
        chaining: bool,
    ) -> Result<(), u8> {
        if self.busy() {
            return Err(1);
        }

        let generation = self.generation.wrapping_add(1);
        *self = Self::new();
        self.chaining = chaining;

        {
            self.generation = generation;
        }
        self.digital_only = !mode.headphones();

        // SAFETY: start requires exclusive ownership through retirement.
        #[expect(unsafe_code)]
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

    // SAFETY: inherits the hardware ownership and handoff contract of start.
    #[expect(unsafe_code)]
    unsafe fn arm(
        &mut self,
        scratch: *mut Scratch,
        plan: TrackPlan,
        mode: OutputMode,
    ) -> Result<(), u8> {
        let digital_only = self.digital_only;

        let mut tool = None;
        let (format, dma_rate) = match plan {
            TrackPlan::Compressed(plan, frames) => {
                use opendac_board::codec::native::Format;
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
                    opendac_board::codec::native::Format::Hz48000,
                    dma::Rate::Hz48000,
                )
            }
            TrackPlan::Tool(signal) => {
                tool = Some(Live::new(signal).ok_or(2u8)?);
                self.stats[1] = opendac::SAMPLE_RATE;
                self.stats[3] = signal.live_frames().unwrap_or(0);
                (
                    opendac_board::codec::native::Format::Hz48000,
                    dma::Rate::Hz48000,
                )
            }
        };
        let arena = timing::arena();
        // SAFETY: the linker reservation contains this aligned field.
        #[expect(unsafe_code)]
        let arena_scratch = unsafe { &raw mut (*arena).scratch };
        if scratch != arena_scratch {
            return Err(3);
        }
        // SAFETY: startup owns the aligned handoff registers read by the capture.
        #[expect(unsafe_code)]
        let handoff = unsafe { capture_hardware() };
        if handoff.validate().is_err() {
            return Err(3);
        }
        let scratch = arena_scratch;
        if !timing::audio_idle() {
            self.stats[0] = QUARANTINE;
            return Err(4);
        }
        if !timing::ready() {
            return Err(4);
        }

        // SAFETY: this player exclusively owns the clock tree during startup.
        #[expect(unsafe_code)]
        let clock_io = unsafe { playback::Mmio::new() };
        let mut clocks = playback::Controller::from_idle(clock_io).map_err(|_| 5u8)?;

        let compressed = matches!(plan, TrackPlan::Compressed(..));

        let rx = if compressed || self.chaining {
            // SAFETY: the handoff was validated and the caller reserves Core B RAM.
            #[expect(unsafe_code)]
            let prepared = unsafe { hardware::prepare_local_rx(handoff) };
            Some(prepared.map_err(|fault| {
                self.stats[13] = fault.code();
                if matches!(fault, hardware::StartFault::SramReadback(_)) {
                    self.stats[0] = QUARANTINE;
                }
                8u8
            })?)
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
                if error == opendac_board::codec::native::ClockError::Restore {
                    self.stats[0] = QUARANTINE;
                }
                return Err(7);
            }
        };

        self.rx = rx;
        self.launch(plan)?;
        // SAFETY: the caller excludes the USB arena overlay.
        // Initialize before creating any references. All subsequent borrows
        // are of disjoint fields. Core B uses its own workspace and mailbox.
        #[expect(unsafe_code)]
        unsafe {
            arena.write_bytes(0, 1)
        };
        timing::rebase();

        let linked = matches!(plan, TrackPlan::Tool(_))
            || mode.allows_linked_dma()
                && matches!(plan, TrackPlan::Compressed(..))
                && dma_rate.hz() >= 88_200;

        let render = if linked {
            // SAFETY: linked DMA owns the storage union. The renderer borrows
            // staging and reserve separately from the IRQ context.
            #[expect(unsafe_code)]
            unsafe {
                irq::Stream::attach(&mut (*scratch).io, dma_rate).map(|stream| {
                    Render::new_linked(stream, &mut (*scratch).staged, &mut (*arena).reserve)
                })
            }
        } else {
            // SAFETY: direct DMA is the sole owner of the initialized union.
            // Its buffers, staging, timer and reserve occupy disjoint fields.
            #[expect(unsafe_code)]
            unsafe {
                let buffers = &mut *(*scratch).buffers.direct;
                Playback::attach(&mut (*scratch).io, now_us as fn() -> u32, dma_rate, buffers)
                    .map(|dma| Render::new(dma, &mut (*scratch).staged, &mut (*arena).reserve))
            }
        }
        .map_err(|error| {
            self.stats[12] = error as u32 + 1;
            9u8
        })?;
        self.render = Some(render);
        self.install_source(plan, tool);
        self.output = Some(Output::new(format, digital_only));
        if let Err(error) = self.output.as_mut().unwrap().prepare() {
            self.fault(error);
            self.stopping = true;
        }
        self.stats[0] = OPENING;
        Ok(())
    }

    fn launch(&mut self, plan: TrackPlan) -> Result<(), u8> {
        if let TrackPlan::Compressed(plan, _) = plan {
            let start = {
                let rx = self.rx.as_ref().ok_or(8u8)?;
                // SAFETY: rx owns the staged worker image and reserved memory.
                #[expect(unsafe_code)]
                unsafe {
                    hardware::start_compressed(plan, rx, settle)
                }
            };
            match start {
                Ok(worker) => self.worker = Some(worker),
                Err(mut error) => {
                    self.stats[13] = error.fault.code();
                    if error.cleanup.is_err() && error.retry_retire(settle).is_err() {
                        // A handoff can fail with DMA still running. Close the
                        // output before quarantining the shared reservation.
                        if self.render.is_some() {
                            self.stats[9] = 12;
                        } else {
                            self.quarantine(12);
                        }
                    }
                    return Err(8);
                }
            }
        }

        Ok(())
    }

    fn install_source(&mut self, plan: TrackPlan, tool: Option<Live>) {
        let arena = timing::arena();
        match plan {
            TrackPlan::Compressed(plan, _) => {
                // SAFETY: only the compressed source borrows this input field.
                #[expect(unsafe_code)]
                let input = unsafe { &mut (*arena).input };
                self.source = Some(source::Source::new(input, plan.size()));
            }

            TrackPlan::Wav(range) => {
                // SAFETY: WAV alone owns this part of the unused compressed read-ahead arena.
                #[expect(unsafe_code)]
                let stage = unsafe { (&mut (*arena).input)[..512].first_chunk_mut().unwrap() };
                self.wav = Some((PcmSource::new(range, self.generation), stage));
            }
            TrackPlan::Tool(signal) => {
                // SAFETY: only the tool owns the input field. LIVE_OFFSET locates
                // an aligned slot within it, initialized before borrowing Live.
                #[expect(unsafe_code)]
                let live = unsafe {
                    let ptr = (&raw mut (*arena).input)
                        .cast::<u8>()
                        .add(LIVE_OFFSET)
                        .cast::<Live>();
                    ptr.write(tool.unwrap());
                    &mut *ptr
                };
                self.tool = Some((live, signal));
            }
        }
    }

    // Only switch producers after all mailbox PCM is in the shared reserve.
    // Keep the renderer, partial block, clocks and output gain intact.
    pub(super) fn chain(&mut self, plan: TrackPlan) {
        let rate = match plan {
            TrackPlan::Compressed(p, _) => p.output_hz(),
            TrackPlan::Wav(_) => PcmSource::RATE_HZ,
            TrackPlan::Tool(_) => unreachable!(),
        };
        // Direct DMA needs foreground service near the end of each 10 ms
        // block. Leave at least half a block for CAL reset and startup.
        if rate == self.stats[1]
            && rate <= 48_000
            && self
                .render
                .as_ref()
                .unwrap()
                .direct()
                .block_age_us(now_us())
                >= 5000
        {
            return;
        }
        self.chaining = false;
        if rate != self.stats[1] || self.rx.is_none() {
            return;
        }
        if let Some(worker) = &mut self.worker
            && worker.retire(settle).is_err()
        {
            self.fault(12);
            self.stopping = true;
            return;
        }
        self.worker = None;
        self.source = None;
        self.wav = None;
        if let Err(code) = self.launch(plan) {
            self.fault(code);
            self.stopping = true;
            return;
        }
        self.boundary = Some(self.render.as_ref().unwrap().accepted);
        self.generation = self.generation.wrapping_add(1);
        self.install_source(plan, None);
        self.wav_eof = false;
        self.track_end = false;
        self.probing = false;
    }

    pub(super) fn crossed(&mut self, plan: TrackPlan) -> bool {
        let Some(end) = self.boundary else {
            return false;
        };
        let rendered = self.render.as_ref().unwrap().frames();
        // A short successor can finish before the first block retires.
        // Release the single pending boundary then so we can fill that block.
        if rendered < end && !self.track_end {
            return false;
        }
        self.boundary = None;
        self.origin = end;
        self.stats[2] = rendered.saturating_sub(end);
        self.stats[3] = match plan {
            TrackPlan::Compressed(_, frames) => frames,
            TrackPlan::Wav(range) => range.frames,
            TrackPlan::Tool(_) => unreachable!(),
        };
        true
    }

    #[inline(never)]
    pub fn input(&mut self, read: impl FnOnce(u32, &mut [u8]) -> Result<usize, ()>) -> bool {
        let stats = &mut self.stats;
        let source = self.source.as_mut().unwrap();
        let client = self.worker.as_mut().unwrap().client();
        client.poll_input(|offset, dst| source.deliver(offset, dst));
        let now = now_us();
        let mut polled = false;
        if let Some(start) = source.poll(now, |offset, dst| {
            polled = true;
            stats[11] = stats[11].saturating_add(1);
            read(offset, dst)
        }) {
            stats[10] = stats[10].max(now_us().wrapping_sub(start));
        }
        polled
    }

    pub(super) fn input_budget(&self) -> u32 {
        if self.stats[1] < 88_200 {
            // Leave room for the final sector copy and DMA rearm after the
            // last budget check on the foreground-serviced path.
            40 * 48
        } else if self.source.as_ref().is_some_and(|s| s.urgent(now_us())) {
            320 * 48
        } else {
            192 * 48
        }
    }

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

    pub(super) fn can_browse(&self, paused: bool) -> bool {
        self.stats[0] == PLAYING
            && !self.stopping
            && (paused || self.render.as_ref().is_some_and(Render::browse_reserve))
    }

    #[cfg(feature = "bench-gain")]
    pub(super) fn clear_bench(&mut self) {
        self.volume.clear_bench();
    }

    #[cfg(feature = "bench-gain")]
    pub(super) fn bench_gain(
        &mut self,
        code: u8,
        percent: u8,
        mode: OutputMode,
        playing: bool,
    ) -> [u8; 3] {
        if !matches!(mode, OutputMode::CodecIrq)
            || self.stats[0] != PLAYING
            || self.stopping
            || self.stats[4] != 0
            || !playing
        {
            self.clear_bench();
            return [0xff, 0xff, u8::from(code != 0xff)];
        }
        if percent != 100 {
            self.clear_bench();
        }
        self.volume.bench_request(code, percent, now_us())
    }

    pub(super) fn service_tool(&mut self, desired: Signal, stop: bool, paused: bool, volume: u8) {
        if let Some((_, current)) = &mut self.tool {
            *current = desired;
        }
        self.service(stop, paused, volume);
    }

    pub fn service(&mut self, stop: bool, paused: bool, volume: u8) {
        if !matches!(self.stats[0], OPENING | PLAYING | CLOSING) {
            return;
        }
        self.stopping |= stop;
        #[cfg(feature = "bench-gain")]
        if self.stopping || paused || volume != 100 {
            self.clear_bench();
        }

        let result = match self.stats[0] {
            OPENING => self.open(),
            PLAYING => self.play(paused, volume),
            _ => self.close(),
        };
        if let Some(render) = self.render.as_mut() {
            self.stats[2] = render.frames().saturating_sub(self.origin);
            self.stats[5] = render.submissions;
            self.stats[6] = render.underflows();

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
            if error == EMERGENCY_MUTE_FAILED {
                self.quarantine(error);
                return;
            }
            if !self.digital_only
                && !self.output_stopped
                && let Some(render) = self.render.as_mut()
                && let Some(output) = self.output.as_mut().filter(|o| o.owned())
                && let Err(mute_error) = mute_output_fault(render, output)
            {
                self.quarantine(mute_error);
                return;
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
        }
        self.stats[0] = if self.stopping { CLOSING } else { PLAYING };

        Ok(())
    }

    fn play(&mut self, paused: bool, volume: u8) -> Result<(), u8> {
        if let Some((generator, desired)) = &mut self.tool {
            let render = self.render.as_mut().unwrap();
            if !self.digital_only
                && !self.stopping
                && self.volume.muted()
                && let Some(value) = self.volume.update(volume, now_us())
            {
                // Clear any in-flight tail while muted, then clock only
                // permanent zeros through the checked unmute transaction.
                render.silence()?;
                if !render.tail_complete() {
                    return Ok(());
                }
                self.output.as_mut().unwrap().set_volume(
                    value,
                    &mut self.stats[13],
                    &mut || render.silence(),
                )?;
                self.volume.applied(value, now_us());
            }
            let mut service = || render.service_tool(generator, *desired, paused, self.stopping);
            let mut finished = service()?;
            if !finished
                && !self.digital_only
                && !self.stopping
                && let Some(value) = self.volume.update(volume, now_us())
            {
                // The IRQ rearms TX. Poll and refill from foreground every
                // 100 us during codec I/O, well inside a 10 ms tool block.
                // Bus deadlines still check every edge, even on skipped polls.
                let mut serviced_at = timing::ticks();
                self.output.as_mut().unwrap().set_volume(
                    value,
                    &mut self.stats[13],
                    &mut || {
                        let now = timing::ticks();
                        if timing::elapsed_ticks(serviced_at, now) >= 100 * 48 {
                            serviced_at = now;
                            finished |= service()?;
                        }
                        Ok(())
                    },
                )?;
                self.volume.applied(value, now_us());
            }
            if finished {
                self.stats[0] = CLOSING;
            }
            return Ok(());
        }
        if self.stopping {
            if let Some((source, _)) = self.wav.as_mut() {
                source.stop();
                if self.stats[4] != 0 {
                    return Err(26);
                }
            } else if let Some(worker) = self.worker.as_mut() {
                worker.client().request_stop();
            }
            self.stats[0] = CLOSING;
            return Ok(());
        }
        let render = self.render.as_mut().unwrap();
        // CAL can still fault after publishing End. Monitor it until reset,
        // including while the renderer drains the final buffered frames.
        self.track_end = if self.wav.is_some() {
            self.wav_eof
        } else {
            let worker = self.worker.as_mut().unwrap();
            worker.check().map_err(|fault| {
                self.stats[13] = worker_detail(fault);
                10u8
            })?;
            let client = worker.client();
            let status = client.status();
            self.stats[8] = status as u32;
            if status.is_terminal() && status != Status::End {
                return Err(16 + status as u8);
            }
            render.receive(client, status == Status::End)
        };

        let eof = self.track_end && !self.chaining && self.boundary.is_none();
        let percent = if paused { 0 } else { volume };
        let high_rate = self.stats[1] >= 88_200;
        if !self.digital_only
            && self.volume.muted()
            && render.has_pcm()
            && let Some(value) = self.volume.update(percent, now_us())
        {
            if high_rate
                && !eof
                && let Some(source) = &self.source
                && !source
                    .prefilled()
                    .map_err(|()| 16 + Status::SourceFault as u8)?
            {
                render.silence()?;
                return Ok(());
            }
            let output = self.output.as_mut().unwrap();
            let detail = &mut self.stats[13];
            if !render.unmute(eof, |service| output.set_volume(value, detail, service))? {
                return Ok(());
            }
            self.volume.applied(value, now_us());
        }

        let mut finished = render.service_pcm(eof, paused)?;
        if !finished
            && !self.digital_only
            && !self.volume.muted()
            && let Some(value) = self.volume.update(percent, now_us())
            && (!high_rate
                || self.volume.quiets(value)
                || eof
                || self.volume.ramp_due(now_us(), render.browse_reserve()))
        {
            let mut serviced_at = timing::ticks();
            let mut client = self.worker.as_mut().map(|worker| worker.client());
            self.output
                .as_mut()
                .unwrap()
                .set_volume(value, &mut self.stats[13], &mut || {
                    let now = timing::ticks();
                    if timing::elapsed_ticks(serviced_at, now) >= 100 * 48 {
                        serviced_at = now;
                        if let Some(client) = client.as_deref_mut() {
                            render.receive(client, eof);
                        }
                        finished |= render.service_pcm(eof, paused)?;
                    }
                    Ok(())
                })?;
            self.volume.applied(value, now_us());
        }
        if finished {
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
                        mute_output_fault(render, output)?;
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
        self.tool = None;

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
        if self.stats[9] == 12 {
            self.quarantine(12);
            return;
        }
        if let Some(worker) = self.worker.as_mut()
            && worker.retire(settle).is_err()
        {
            self.quarantine(12);
            return;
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
        #[cfg(feature = "bench-gain")]
        self.clear_bench();
        if self.stats[4] == 0 {
            self.stats[4] = u32::from(error);
        }
    }

    fn quarantine(&mut self, error: u8) {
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
fn mute_output_fault(render: &mut Render, output: &mut Output) -> Result<(), u8> {
    let mut service = || {
        if render.state() == State::Fault {
            render.service_fault_silence();
        } else {
            let _ = render.silence();
        }
    };
    service();
    output.mute_fault(&mut service)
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

// SAFETY: these absolute symbols describe layout and emit no executable code.
#[expect(unsafe_code)]
mod image_symbols {
    use super::*;

    core::arch::global_asm!(
        ".global __native_input_size",
        ".set __native_input_size, {bytes}",
        bytes = const source::BYTES,
    );

    core::arch::global_asm!(
        ".global __native_irq_scratch_size, __native_irq_storage_size",
        ".set __native_irq_scratch_size, {scratch}",
        ".set __native_irq_storage_size, {storage}",
        scratch = const size_of::<Scratch>(),
        storage = const size_of::<irq::Storage>(),
    );
}

pub(super) use timing::audio_idle;
