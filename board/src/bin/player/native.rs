//! Native PCM playback session. Core A owns storage service, DMA and the codec.

use super::dynamic::Live;
use super::native_output::{EMERGENCY_MUTE_FAILED, Output};
use opendac_board::registers::GRF_INTER_CON;

use opendac::signal::Signal;
use opendac_board::wav::{PcmRange, PcmSource};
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
use render::{Peq, Render};
pub use render::{PeqMode, PeqRequest, PeqStatus};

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
    peq: core::mem::MaybeUninit<Peq>,
}

// FlacArena validates this complete prefix through __flac_fat before start.
const FAT_OFFSET: usize = (37 + 32) * 1024;
const RESERVE_FRAMES: usize = (FAT_OFFSET - size_of::<Scratch>() - source::BYTES) / 6;
type Reserve = [ring::PackedFrame; RESERVE_FRAMES];
// Retain ten 480-frame blocks in reserve, independent of staged and DMA PCM.
const _: () = assert!(RESERVE_FRAMES >= 4_800);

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
const LIVE_OFFSET: usize = INPUT_OFFSET.next_multiple_of(LIVE_ALIGN);
const ARENA_BASE: usize = opendac::nano_layout::CODEC_BASE as usize;

// Tools gives the SIG1 loader this window after the shared arena proof.
// The Tools renderer uses only Scratch and the separate Live state slot.
const TOOLS_WINDOW_START: usize = 0x0301_8000;
const TOOLS_WINDOW_END: usize = 0x0301_c000;

const _: () = assert!(
    LIVE_ALIGN == 8
        && size_of::<Live>() == 152
        && ARENA_BASE.is_multiple_of(LIVE_ALIGN)
        && LIVE_OFFSET + size_of::<Live>() <= INPUT_OFFSET + source::BYTES
        && ARENA_BASE + size_of::<Scratch>() <= TOOLS_WINDOW_START
        && TOOLS_WINDOW_START == ARENA_BASE + opendac::nano_layout::USB_BYTES as usize
        && TOOLS_WINDOW_END <= ARENA_BASE + LIVE_OFFSET
        && ARENA_BASE + LIVE_OFFSET == 0x0301_f400
        && core::mem::offset_of!(Scratch, buffers) == 0
        && align_of::<Peq>() == 8
        && core::mem::offset_of!(Scratch, peq) + size_of::<Peq>() == size_of::<Scratch>()
        && core::mem::offset_of!(Arena, scratch) == 0
        && core::mem::offset_of!(Arena, reserve) == size_of::<Scratch>()
        && INPUT_OFFSET == size_of::<Scratch>() + size_of::<Reserve>()
        && size_of::<Arena>() <= FAT_OFFSET
);

type Dma = Playback<'static, Mmio, fn() -> u32>;
type Clocks = playback::Controller<playback::Mmio>;

const OPENING: u8 = 1;
const PLAYING: u8 = 2;
const CLOSING: u8 = 3;
const FINISHED: u8 = 4;
const FAILED: u8 = 5;
const QUARANTINE: u8 = 6;
const STORAGE: u8 = 7;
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

// Reuse the inactive renderer slot for the diagnostic report so live state
// fits the existing player scratch partition and the codec arena can be reused.
enum Renderer {
    Idle,
    Active(Render),
    Retired([u32; 14]),
}

impl Renderer {
    fn as_mut(&mut self) -> Option<&mut Render> {
        if let Self::Active(render) = self {
            Some(render)
        } else {
            None
        }
    }

    fn as_ref(&self) -> Option<&Render> {
        if let Self::Active(render) = self {
            Some(render)
        } else {
            None
        }
    }

    fn take(&mut self) -> Option<Render> {
        if let Self::Active(render) = core::mem::replace(self, Self::Idle) {
            Some(render)
        } else {
            None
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
    render: Renderer,
    source: Option<source::Source>,

    wav: bool,
    tool: Option<Signal>,
    pub(super) overlay: [u32; 6],

    rate_hz: u32,
    frames: u32,
    track_frames: u32,
    submissions: u32,
    underflows: u32,
    irq_timing: u32,
    peak_source_us: u32,
    source_polls: u32,
    dma_detail: u32,
    output_detail: u32,
    phase: u8,
    fault_code: u8,
    worker_status: u8,
    cleanup_fault: u8,
    peak_decode_ticks: u32,
    peak_cal_stack: u16,
    peak_sd_ticks: u32,
    output_profile: [u16; 2],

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
            render: Renderer::Idle,
            source: None,

            wav: false,
            tool: None,
            overlay: [0; 6],

            rate_hz: 0,
            frames: 0,
            track_frames: 0,
            submissions: 0,
            underflows: 0,
            irq_timing: 0,
            peak_source_us: 0,
            source_polls: 0,
            dma_detail: 0,
            output_detail: 0,
            phase: 0,
            fault_code: 0,
            worker_status: 0,
            cleanup_fault: 0,
            peak_decode_ticks: 0,
            peak_cal_stack: 0,
            peak_sd_ticks: 0,
            output_profile: [u16::MAX; 2],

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
        [
            u32::from(self.phase),
            self.rate_hz,
            self.frames,
            self.track_frames,
            u32::from(self.fault_code),
            self.submissions,
            self.underflows,
            self.irq_timing,
            u32::from(self.worker_status),
            u32::from(self.cleanup_fault),
            self.peak_source_us,
            self.source_polls,
            self.dma_detail,
            self.output_detail,
        ]
    }

    pub(super) fn profile(&self) -> [u32; 4] {
        fn micros(encoded: u32, mhz: u32) -> u32 {
            encoded.checked_sub(1).map_or(u32::MAX, |ticks| ticks / mhz)
        }

        let decode = self.peak_decode_ticks.max(
            self.worker
                .as_ref()
                .map_or(0, hardware::HardwareWorker::peak_decode_ticks),
        );
        let [frames, misses] = self.output_profile;
        let reserve = if frames == u16::MAX {
            u32::MAX
        } else {
            (u64::from(frames) * 1_000_000)
                .checked_div(u64::from(self.rate_hz))
                .map_or(u32::MAX, |us| us as u32)
        };
        [
            micros(decode, 192),
            micros(self.peak_sd_ticks, 48),
            reserve,
            if misses == u16::MAX {
                u32::MAX
            } else {
                u32::from(misses)
            },
        ]
    }

    pub(super) fn set_peq(&mut self, request: PeqRequest) -> bool {
        matches!(self.phase, OPENING | PLAYING)
            && self
                .render
                .as_mut()
                .is_some_and(|render| render.peq.queue(request))
    }

    pub(super) fn peq_status(&self) -> PeqStatus {
        self.render
            .as_ref()
            .map_or_else(PeqStatus::default, |render| render.peq.status())
    }

    pub(super) fn peq_profile(&self) -> [u32; 14] {
        match &self.render {
            Renderer::Idle => [0; 14],
            Renderer::Active(render) => render.peq.report(self.output_profile, render.underflows()),
            Renderer::Retired(report) => *report,
        }
    }

    pub(super) fn note_sd_peak(&mut self, encoded_ticks: u32) {
        self.peak_sd_ticks = self.peak_sd_ticks.max(encoded_ticks);
    }

    pub(super) fn cal_stack_watermark(&self) -> u16 {
        self.peak_cal_stack
    }

    fn retire_worker(&mut self) -> Result<(), hardware::RetireError> {
        if let Some(worker) = &mut self.worker {
            worker.retire(settle)?;
            self.peak_decode_ticks = self.peak_decode_ticks.max(worker.peak_decode_ticks());
            self.peak_cal_stack = self.peak_cal_stack.max(worker.stack_watermark());
        }
        self.worker = None;
        Ok(())
    }

    pub(super) fn failed(&self) -> bool {
        self.fault_code != 0
    }

    pub fn busy(&self) -> bool {
        matches!(
            self.phase,
            OPENING | PLAYING | CLOSING | QUARANTINE | STORAGE
        )
    }

    pub(super) fn audio_released(&self) -> bool {
        self.render.as_ref().is_none() && self.output.is_none()
    }

    /// # Safety
    ///
    /// The caller reserves scratch, Core B memory, DMAC1, SD, codec, I²S1,
    /// and the APLL transition boundary until busy() becomes false.
    /// Tools requires the arena proof and exclusive SDMMC1 access at entry.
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

        *self = Self::new();
        self.chaining = chaining;

        self.digital_only = !mode.headphones();

        // SAFETY: start requires exclusive ownership through retirement.
        #[expect(unsafe_code)]
        let result = unsafe { self.arm(scratch, plan, mode) };
        if let Err(code) = result {
            self.retire_tool();
            self.fault(code);
            if self.phase != QUARANTINE {
                self.phase = if self.clocks.is_some() {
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
                self.rate_hz = rate.hz();
                self.track_frames = frames;
                (format, rate)
            }
            TrackPlan::Wav(range) => {
                self.rate_hz = PcmSource::RATE_HZ;
                self.track_frames = range.frames;
                (
                    opendac_board::codec::native::Format::Hz48000,
                    dma::Rate::Hz48000,
                )
            }
            TrackPlan::Tool(signal) => {
                self.rate_hz = opendac::SAMPLE_RATE;
                self.track_frames = signal.live_frames().unwrap_or(0);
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
            self.phase = QUARANTINE;
            return Err(4);
        }
        if !timing::ready() {
            return Err(4);
        }

        if let TrackPlan::Tool(signal) = plan {
            // SAFETY: start reserves the proved arena and SDMMC1, and the
            // handoff and idle audio checks passed above.
            unsafe { self.init_tool(signal)? };
        }
        let music = !matches!(plan, TrackPlan::Tool(_));

        // SAFETY: this player exclusively owns the clock tree during startup.
        #[expect(unsafe_code)]
        let clock_io = unsafe { playback::Mmio::new() };
        let mut clocks = playback::Controller::from_idle(clock_io).map_err(|_| 5u8)?;

        let rx = if music {
            // SAFETY: the handoff was validated and the caller reserves Core B RAM.
            #[expect(unsafe_code)]
            let prepared = unsafe { hardware::prepare_local_rx(handoff) };
            Some(prepared.map_err(|fault| {
                self.output_detail = fault.code();
                if matches!(fault, hardware::StartFault::SramReadback(_)) {
                    self.phase = QUARANTINE;
                }
                8u8
            })?)
        } else {
            None
        };
        self.saved_ram_timing = (Mmio.read(GRF_INTER) & HIGHRAM_RESPONSE) as u16;
        if !ram_timing(HIGHRAM_RESPONSE) {
            if !ram_timing(self.saved_ram_timing.into()) {
                self.phase = QUARANTINE;
            }
            return Err(6);
        }
        if clocks
            .set_rate(Rate::Playback, QUIET, timing::verify)
            .is_err()
        {
            if clocks.confirmed().is_none() {
                self.phase = QUARANTINE;
                self.clocks = Some(clocks);
            } else if !ram_timing(self.saved_ram_timing.into()) {
                self.phase = QUARANTINE;
            }
            return Err(6);
        }
        self.clocks = Some(clocks);

        self.route = match format.configure_i2s_for_rate(&mut Mmio, Rate::Playback) {
            Ok(route) => Some(route),
            Err(error) => {
                if error == opendac_board::codec::native::ClockError::Restore {
                    self.phase = QUARANTINE;
                }
                return Err(7);
            }
        };

        self.rx = rx;
        self.launch(plan)?;
        // SAFETY: the caller excludes the USB arena overlay. Music initializes
        // the full arena before borrowing its fields. Tools clears only the shared
        // scratch, preserving the loaded SIG1 window and initialized state.
        #[expect(unsafe_code)]
        unsafe {
            if music {
                arena.write_bytes(0, 1);
            } else {
                scratch.write_bytes(0, 1);
            }
        };
        timing::rebase();

        let linked = !music || mode.allows_linked_dma();

        // SAFETY: the PEQ field is disjoint from DMA buffers and staging.
        #[expect(unsafe_code)]
        let peq = unsafe { Peq::init(&mut (*scratch).peq) };
        if music {
            peq.rate = self.rate_hz;
        }
        let render = if linked {
            // SAFETY: linked DMA owns the storage union. Staging and the
            // music-only reserve are disjoint from the IRQ context.
            #[expect(unsafe_code)]
            unsafe {
                irq::Stream::attach(&mut (*scratch).io, dma_rate).map(|stream| {
                    let staged = &mut (*scratch).staged;
                    if music {
                        Render::new_linked(stream, staged, &mut (*arena).reserve, peq)
                    } else {
                        Render::new_tools(stream, staged, peq)
                    }
                })
            }
        } else {
            // SAFETY: direct DMA is the sole owner of the initialized union.
            // Its buffers, staging, timer and reserve occupy disjoint fields.
            #[expect(unsafe_code)]
            unsafe {
                let buffers = &mut *(*scratch).buffers.direct;
                Playback::attach(&mut (*scratch).io, now_us as fn() -> u32, dma_rate, buffers)
                    .map(|dma| Render::new(dma, &mut (*scratch).staged, &mut (*arena).reserve, peq))
            }
        }
        .map_err(|error| {
            self.dma_detail = error as u32 + 1;
            9u8
        })?;
        self.render = Renderer::Active(render);
        self.install_source(plan);
        self.output = Some(Output::new(format, digital_only));
        if let Err(error) = self.output.as_mut().unwrap().prepare() {
            self.fault(error);
            self.stopping = true;
            self.retire_tool();
        }
        self.phase = OPENING;
        Ok(())
    }

    fn launch(&mut self, plan: TrackPlan) -> Result<(), u8> {
        let local = match plan {
            TrackPlan::Compressed(plan, _) => plan,
            TrackPlan::Wav(range) => hardware::CompressedPlan::wav(range).map_err(|_| 2u8)?,
            TrackPlan::Tool(_) => return Ok(()),
        };
        let start = {
            let rx = self.rx.as_ref().ok_or(8u8)?;
            // SAFETY: rx owns the staged worker image and reserved memory.
            #[expect(unsafe_code)]
            unsafe {
                hardware::start_local(local, rx, settle)
            }
        };
        match start {
            Ok(worker) => self.worker = Some(worker),
            Err(mut error) => {
                self.output_detail = error.fault.code();
                if error.cleanup.is_err() && error.retry_retire(settle).is_err() {
                    // A handoff can fail with DMA still running. Close the
                    // output before quarantining the shared reservation.
                    if self.render.as_ref().is_some() {
                        self.cleanup_fault = 12;
                    } else {
                        self.quarantine(12);
                    }
                }
                return Err(8);
            }
        }

        Ok(())
    }

    fn live_slot() -> *mut Live {
        timing::arena()
            .cast::<u8>()
            .wrapping_add(LIVE_OFFSET)
            .cast()
    }

    // SAFETY: the caller reserves the proved arena and idle SDMMC1.
    #[inline(never)]
    #[expect(unsafe_code)]
    unsafe fn init_tool(&mut self, signal: Signal) -> Result<(), u8> {
        // SAFETY: arm verified the scratch and idle hardware. LiveTools owns
        // the proved arena and SDMMC1 until the loader closes its reader.
        let start = timing::ticks();
        let result = unsafe { Live::init(signal, Self::live_slot()) };
        self.overlay[3] = timing::elapsed_ticks(start, timing::ticks());
        match result {
            Ok(report) => {
                self.overlay[..3].copy_from_slice(&report);
                self.overlay[4] = 1;
                self.tool = Some(signal);
                Ok(())
            }
            Err(code) => {
                // Unverified reader retirement keeps the LiveTools session
                // reserved and prevents a clock transition on this path.
                self.overlay[5] = code.into();
                if code == 0xe7 {
                    self.quarantine(code);
                }
                Err(code)
            }
        }
    }

    fn retire_tool(&mut self) {
        if self.tool.take().is_some() {
            // SAFETY: rendering is synchronous and all Live borrows end before
            // retirement. DMA uses scratch only. The arena remains reserved.
            #[expect(unsafe_code)]
            unsafe {
                Live::clear();
                self.overlay[4] = 0;
            }
        }
    }

    fn install_source(&mut self, plan: TrackPlan) {
        let arena = timing::arena();
        self.wav = matches!(plan, TrackPlan::Wav(_));
        match plan {
            TrackPlan::Compressed(plan, _) => {
                // SAFETY: only the compressed source borrows this input field.
                #[expect(unsafe_code)]
                let input = unsafe { &mut (*arena).input };
                self.source = Some(source::Source::new(input, plan.size()));
            }

            TrackPlan::Wav(range) => {
                // SAFETY: the PCM worker has exclusive use of this input ring.
                #[expect(unsafe_code)]
                let input = unsafe { &mut (*arena).input };
                let end = range.offset as u32 + range.frames * 4;
                self.source = Some(source::Source::new(input, end));
            }
            TrackPlan::Tool(_) => {}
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
        if rate == self.rate_hz && rate <= 48_000 && !self.render.as_ref().unwrap().can_chain() {
            return;
        }
        self.chaining = false;
        if rate != self.rate_hz || self.rx.is_none() {
            return;
        }
        if self.retire_worker().is_err() {
            self.fault(12);
            self.stopping = true;
            return;
        }
        self.source = None;
        self.wav = false;
        if let Err(code) = self.launch(plan) {
            self.fault(code);
            self.stopping = true;
            return;
        }
        let render = self.render.as_mut().unwrap();
        self.boundary = Some(render.accepted);
        render.peq.restart();
        self.install_source(plan);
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
        self.frames = rendered.saturating_sub(end);
        self.track_frames = match plan {
            TrackPlan::Compressed(_, frames) => frames,
            TrackPlan::Wav(range) => range.frames,
            TrackPlan::Tool(_) => unreachable!(),
        };
        true
    }

    #[inline(never)]
    pub fn input(&mut self, read: impl FnOnce(u32, &mut [u8]) -> Result<usize, ()>) -> bool {
        let source = self.source.as_mut().unwrap();
        let client = self.worker.as_mut().unwrap().client();
        let mut polled = false;
        let (published, completed) = source.pump(client, now_us(), |offset, dst| {
            polled = true;
            self.source_polls = self.source_polls.saturating_add(1);
            read(offset, dst)
        });
        if let Some(start) = completed {
            self.peak_source_us = self.peak_source_us.max(now_us().wrapping_sub(start));
        }
        published || polled
    }

    pub(super) fn input_budget(&self) -> u32 {
        if self.rate_hz < 88_200 {
            // WAV needs more SD bandwidth during staged OLED refreshes.
            // Keep the shorter slice for lower-rate compressed playback.
            if self.wav { 200 * 48 } else { 144 * 48 }
        } else if self.source.as_ref().is_some_and(|s| s.urgent(now_us())) {
            1000 * 48
        } else {
            512 * 48
        }
    }

    pub(super) fn can_browse(&self, paused: bool) -> bool {
        self.phase == PLAYING
            && !self.stopping
            && (paused || self.render.as_ref().is_some_and(Render::browse_reserve))
    }

    pub(super) fn can_discover(&self, paused: bool) -> bool {
        self.can_browse(paused)
            && (paused
                || self.rate_hz < 88_200
                || self
                    .source
                    .as_ref()
                    .is_some_and(source::Source::discovery_reserve))
    }

    pub(super) fn peq_write_reserve(&self, paused: bool) -> bool {
        // Leave enough source before a handoff for the transaction's issue
        // window plus one in-flight eMMC command/programming timeout.
        self.boundary.is_none()
            && (paused || self.track_frames.saturating_sub(self.frames) >= self.rate_hz)
    }

    pub(super) fn can_refresh(&self, paused: bool) -> bool {
        self.phase != PLAYING
            || self.track_end
            || paused
            || self.render.as_ref().is_some_and(Render::refresh_reserve)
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
            || self.phase != PLAYING
            || self.stopping
            || self.fault_code != 0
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

    pub(super) fn service_tool(
        &mut self,
        desired: Signal,
        stop: bool,
        paused: bool,
        volume: u8,
        capture: &mut dyn FnMut(),
    ) {
        if let Some(current) = &mut self.tool {
            *current = desired;
        }
        self.service_capturing(stop, paused, volume, capture);
    }

    pub fn service(&mut self, stop: bool, paused: bool, volume: u8) {
        self.service_capturing(stop, paused, volume, &mut || {});
    }

    fn service_capturing(
        &mut self,
        stop: bool,
        paused: bool,
        volume: u8,
        capture: &mut dyn FnMut(),
    ) {
        if !matches!(self.phase, OPENING | PLAYING | CLOSING) {
            return;
        }
        self.stopping |= stop;
        #[cfg(feature = "bench-gain")]
        if self.stopping || paused || volume != 100 {
            self.clear_bench();
        }

        let result = match self.phase {
            OPENING => self.open(),
            PLAYING => self.play(paused, volume, capture),
            _ => self.close(),
        };
        let draining = self.draining();
        if let Some(render) = self.render.as_mut() {
            if self.rate_hz >= 88_200
                && let Some(worker) = self.worker.as_mut()
            {
                let active = result.is_ok()
                    && self.phase == PLAYING
                    && !self.stopping
                    && !paused
                    && !draining;
                render.publish_peq_playback(worker.client(), active);
            }
            self.frames = render.frames().saturating_sub(self.origin);
            self.submissions = render.submissions;
            self.underflows = render.underflows();

            {
                self.irq_timing = render.irq_timing();
            }
            // Preserve the original DMA fault in the low byte on abort timeout.
            self.dma_detail = render.error;
            if result == Err(11) {
                self.dma_detail |= render.halt_detail() << 8;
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
            if self.phase == CLOSING {
                self.quarantine(error);
            } else {
                self.stopping = true;
                self.phase = CLOSING;
            }
        }
    }

    fn open(&mut self) -> Result<(), u8> {
        let render = self.render.as_mut().unwrap();
        render.silence()?;
        if !self.stopping
            && let Some(worker) = self.worker.as_mut()
        {
            render.peq.dispatch(worker.client());
        }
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
            let expected = 1_920_000_000 / self.rate_hz;
            if elapsed.abs_diff(expected) > 500 {
                self.output_detail = elapsed;
                return Err(25);
            }
            self.output
                .as_mut()
                .unwrap()
                .start(&mut || render.silence())?;
        }
        self.phase = if self.stopping { CLOSING } else { PLAYING };

        Ok(())
    }

    fn draining(&self) -> bool {
        self.track_end && !self.chaining && self.boundary.is_none()
    }

    fn play(&mut self, paused: bool, volume: u8, capture: &mut dyn FnMut()) -> Result<(), u8> {
        if let Some(desired) = self.tool {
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
                    &mut self.output_detail,
                    &mut || render.silence(),
                )?;
                self.volume.applied(value, now_us());
            }
            let mut service = || {
                // SAFETY: tool is set only after successful init. No IRQ or
                // capture callback borrows the Live slot.
                #[expect(unsafe_code)]
                let generator = unsafe { &mut *Self::live_slot() };
                render.service_tool(generator, desired, paused, self.stopping, capture)
            };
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
                    &mut self.output_detail,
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
                self.phase = CLOSING;
            }
            return Ok(());
        }
        if self.stopping {
            if let Some(worker) = self.worker.as_mut() {
                worker.client().request_stop();
            }
            self.phase = CLOSING;
            return Ok(());
        }
        let high_rate = self.rate_hz >= 88_200;
        // CAL can still fault after publishing End. Monitor it until reset,
        // including while the renderer drains the final buffered frames.
        self.track_end = {
            let render = self.render.as_mut().unwrap();
            let worker = self.worker.as_mut().unwrap();
            worker.check().map_err(|fault| {
                self.output_detail = worker_detail(fault);
                10u8
            })?;
            let client = worker.client();
            let status = client.status();
            self.worker_status = status as u8;
            if status.is_terminal() && status != Status::End {
                return Err(16 + status as u8);
            }
            if !status.is_terminal() {
                render.peq.dispatch(client);
                // Audio-only callbacks also run during control and panel work.
                // They can feed CAL from the ring without touching SD.
                if high_rate && let Some(source) = &mut self.source {
                    source.publish(client);
                }
            }
            render.receive(client, status == Status::End)
        };

        // A gapless successor shares the same DMA retirement timeline.
        let eof = self.draining();
        let render = self.render.as_mut().unwrap();
        let percent = if paused { 0 } else { volume };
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
            let detail = &mut self.output_detail;
            if !render.unmute(eof, |service| output.set_volume(value, detail, service))? {
                return Ok(());
            }
            self.volume.applied(value, now_us());
        }

        let mut finished = render.service_pcm(eof, paused, &mut self.output_profile)?;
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
            let client = self.worker.as_mut().unwrap().client();
            let source = &mut self.source;
            self.output.as_mut().unwrap().set_volume(
                value,
                &mut self.output_detail,
                &mut || {
                    let now = timing::ticks();
                    if timing::elapsed_ticks(serviced_at, now) >= 100 * 48 {
                        serviced_at = now;
                        if high_rate && let Some(source) = source {
                            source.publish(client);
                        }
                        render.receive(client, eof);
                        let result = render.service_pcm(eof, paused, &mut self.output_profile);
                        if high_rate {
                            render.publish_peq_playback(
                                client,
                                result == Ok(false) && !eof && !paused,
                            );
                        }
                        finished |= result?;
                    }
                    Ok(())
                },
            )?;
            self.volume.applied(value, now_us());
        }
        if finished {
            self.phase = CLOSING;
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
                    if self.fault_code == 0 {
                        self.fault_code = code;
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
        self.render =
            Renderer::Retired(render.peq.report(self.output_profile, render.underflows()));
        self.output = None;
        self.source = None;
        self.retire_tool();

        {
            self.wav = false;
        }
        self.phase = STORAGE;
        Ok(())
    }

    /// Caller has disabled pending storage activity and must keep audio,
    /// storage and all other APLL clients quiescent through the transition.
    pub fn storage_idle(&mut self) {
        if self.phase != STORAGE {
            return;
        }
        if self.cleanup_fault == 12 {
            self.quarantine(12);
            return;
        }
        if self.retire_worker().is_err() {
            self.quarantine(12);
            return;
        }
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
        self.phase = if self.fault_code == 0 {
            if self.shutdown_timed {
                self.output_detail |= SHUTDOWN_TIMED;
            }
            FINISHED
        } else {
            FAILED
        };
    }

    /// Retain the hardware reservation if SD retirement cannot be verified.
    pub(super) fn storage_failed(&mut self) {
        if self.phase == STORAGE {
            self.quarantine(15);
        }
    }

    fn fault(&mut self, error: u8) {
        #[cfg(feature = "bench-gain")]
        self.clear_bench();
        if self.fault_code == 0 {
            self.fault_code = error;
        }
    }

    fn quarantine(&mut self, error: u8) {
        self.retire_tool();
        if let Some(render) = self.render.as_mut() {
            render.disarm();
        }
        self.cleanup_fault = error;
        self.phase = QUARANTINE;
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.retire_tool();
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
        ".global __native_input_size, __native_reserve_frames, __native_live_start, __native_live_end",
        ".set __native_input_size, {bytes}",
        ".set __native_reserve_frames, {frames}",
        ".set __native_live_start, {live_start}",
        ".set __native_live_end, {live_end}",
        bytes = const source::BYTES,
        frames = const RESERVE_FRAMES,
        live_start = const ARENA_BASE + LIVE_OFFSET,
        live_end = const ARENA_BASE + LIVE_OFFSET + size_of::<Live>(),
    );

    core::arch::global_asm!(
        ".global __native_irq_scratch_size, __native_irq_storage_size, __native_peq_size",
        ".set __native_irq_scratch_size, {scratch}",
        ".set __native_irq_storage_size, {storage}",
        ".set __native_peq_size, {peq}",
        scratch = const size_of::<Scratch>(),
        storage = const size_of::<irq::Storage>(),
        peq = const size_of::<Peq>(),
    );
}

pub(super) use timing::audio_idle;
