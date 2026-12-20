//! Native FLAC session. Core A owns storage service, DMA and the codec.
use super::native_output::Output;
use echolab_board::{
    clocks::playback::{self, Boundary, Rate},
    codec::native::ClockRestore,
    core_start::capture_hardware,
    decode_core::{Status, hardware},
    flac::StreamInfo,
    i2s::dma::{self, Playback, State},
    native_pipeline::{Profile, Staging},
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
use timing::{Mmio, now_us, settle};

#[repr(C)]
pub struct Scratch {
    buffers: dma::Buffers,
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
    size_of::<Scratch>() == 11_532
        && core::mem::offset_of!(Arena, reserve) == size_of::<Scratch>()
        && core::mem::offset_of!(Arena, input) == size_of::<Scratch>() + size_of::<Reserve>()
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

const QUIET: Boundary = Boundary {
    audio_stopped: true,
    storage_idle: true,
    worker_parked: true,
    other_clients_ready: true,
};

pub struct Player {
    clocks: Option<Clocks>,
    route: Option<ClockRestore>,
    worker: Option<hardware::HardwareWorker>,
    output: Option<Output>,
    render: Option<Render>,
    source: Option<source::Source>,
    stats: [u32; 14],
    last: u32,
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
            route: None,
            worker: None,
            output: None,
            render: None,
            source: None,
            stats: [0; 14],
            last: 0,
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
        info: StreamInfo,
        size: u32,
        digital_only: bool,
        _volume: u8,
    ) -> Result<(), u8> {
        if self.busy() {
            return Err(1);
        }
        *self = Self::new();
        self.stats[1] = info.rate;
        self.digital_only = digital_only;
        self.stats[3] = info.source_frames().unwrap_or(0).min(u64::from(u32::MAX)) as u32;
        let result = unsafe { self.arm(scratch, info, size, digital_only) };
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
        info: StreamInfo,
        size: u32,
        digital_only: bool,
    ) -> Result<(), u8> {
        let profile = Profile::from_stream(info)
            .filter(|_| size > 42)
            .ok_or(2u8)?;
        let arena = timing::arena();
        let arena_scratch = unsafe { &raw mut (*arena).scratch };
        if scratch != arena_scratch || unsafe { capture_hardware() }.validate().is_err() {
            return Err(3);
        }
        let scratch = arena_scratch;
        if !timing::ready() || !timing::audio_idle() {
            return Err(4);
        }

        let mut clocks =
            playback::Controller::from_idle(unsafe { playback::Mmio::new() }).map_err(|_| 5u8)?;
        if clocks
            .set_rate(Rate::Playback, QUIET, timing::verify)
            .is_err()
        {
            if clocks.confirmed().is_none() {
                self.stats[0] = QUARANTINE;
                self.clocks = Some(clocks);
            }
            return Err(6);
        }
        self.clocks = Some(clocks);

        let format = profile.format();
        self.route = match format.configure_i2s_for_rate(&mut Mmio, Rate::Playback) {
            Ok(route) => Some(route),
            Err(error) => {
                if error == echolab_board::codec::native::ClockError::Restore {
                    self.stats[0] = QUARANTINE;
                }
                return Err(7);
            }
        };

        match unsafe { hardware::start(info, size, settle) } {
            Ok(worker) => self.worker = Some(worker),
            Err(mut error) => {
                self.stats[13] = error.fault.code();
                if error.cleanup.is_err() && error.retry_retire(settle).is_err() {
                    self.quarantine(12);
                }
                return Err(8);
            }
        }

        // SAFETY: the caller excludes the legacy and USB arena overlays.
        // Initialize before creating any references. All subsequent borrows
        // are of disjoint fields. Core B uses its own workspace and mailbox.
        unsafe { arena.write_bytes(0, 1) };
        timing::rebase();
        let dma = unsafe {
            Playback::attach(
                &mut (*scratch).io,
                now_us as fn() -> u32,
                profile.dma_rate(),
                &mut (*scratch).buffers,
            )
        }
        .map_err(|error| {
            self.stats[12] = error as u32 + 1;
            9u8
        })?;
        self.render = Some(Render::new(
            dma,
            unsafe { &mut (*scratch).staged },
            unsafe { &mut (*arena).reserve },
            digital_only,
        ));
        self.source = Some(source::Source::new(unsafe { &mut (*arena).input }, size));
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
        let worker = self.worker.as_mut().unwrap();
        if let Err(fault) = worker.check() {
            self.stats[13] = worker_detail(fault);
            self.fault(10);
            self.stopping = true;
            return;
        }
        let start = now_us();
        let stats = &mut self.stats;
        let source = self.source.as_mut().unwrap();
        worker
            .client()
            .poll_input(|offset, dst| source.deliver(offset, dst));
        source.poll(|offset, dst| {
            let result = read(offset, dst);
            stats[11] = stats[11].saturating_add(1);
            stats[10] = stats[10].max(now_us().wrapping_sub(start));
            result
        });
        worker
            .client()
            .poll_input(|offset, dst| source.deliver(offset, dst));
    }

    pub fn service(&mut self, stop: bool, paused: bool, volume: u8) {
        if self.stats[0] == QUARANTINE {
            if let Some(render) = self.render.as_mut() {
                if render.dma.state() == State::Fault {
                    render.dma.service_fault_silence();
                } else {
                    let _ = render.silence();
                }
            }
            return;
        }
        if !matches!(self.stats[0], OPENING | PLAYING | CLOSING) {
            return;
        }
        self.stopping |= stop;
        let now = now_us();
        if self.started && self.last != 0 {
            self.stats[7] = self.stats[7].max(now.wrapping_sub(self.last));
        }
        self.last = now;
        let result = match self.stats[0] {
            OPENING => self.open(),
            PLAYING => self.play(paused, if self.digital_only { 100 } else { volume }),
            _ => self.close(),
        };
        if let Some(render) = self.render.as_mut() {
            self.stats[2] = render.frames();
            self.stats[5] = render.submissions;
            self.stats[6] = render.dma.counters().underflows;
            // Preserve the original DMA fault in the low byte on abort timeout.
            self.stats[12] = render.error;
            if result == Err(11) {
                self.stats[12] |= render.dma.halt_detail() << 8;
            }
        }
        if let Err(error) = result {
            self.fault(error);
            if !self.digital_only
                && !self.output_stopped
                && let Some(render) = self.render.as_mut()
                && render.dma.state() == State::Fault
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
            self.output
                .as_mut()
                .unwrap()
                .start(&mut || render.silence())?;
            self.started = true;
        }
        self.stats[0] = if self.stopping { CLOSING } else { PLAYING };
        self.last = now_us();
        Ok(())
    }

    fn play(&mut self, paused: bool, volume: u8) -> Result<(), u8> {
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
        let render = self.render.as_mut().unwrap();
        if self.stopping {
            client.request_stop();
            self.stats[0] = CLOSING;
        } else if render.play(client, status == Status::End, paused, volume)? {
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
            let was_faulted = render.dma.state() == State::Fault;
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
                if !self.digital_only && render.dma.state() == State::Fault {
                    if was_faulted {
                        render.dma.service_fault_silence();
                    } else {
                        mute_dma_fault(render, output);
                    }
                }
                output.stop(&mut || {
                    if self.digital_only && !clocked {
                        Ok(())
                    } else if render.dma.state() != State::Fault {
                        render.silence()
                    } else if render.dma.service_fault_silence() {
                        Ok(())
                    } else {
                        Err(24)
                    }
                })?;
            }
            self.output_stopped = true;
        }
        if !render.dma.abort().map_err(|_| 11u8)? {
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
        self.stats[0] = STORAGE;
        Ok(())
    }

    /// Caller has disabled pending storage activity and must keep audio,
    /// storage and all other APLL clients quiescent through the transition.
    pub fn storage_idle(&mut self) {
        if self.stats[0] != STORAGE {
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
        self.stats[9] = u32::from(error);
        self.stats[0] = QUARANTINE;
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.as_mut() {
            worker.client().request_stop();
        }
        // DMA cleanup can write MMIO or stop clocks the codec still needs.
        if let Some(render) = self.render.take() {
            core::mem::forget(render);
        }
    }
}

#[inline(never)]
fn mute_dma_fault(render: &mut Render, output: &mut Output) {
    render.dma.service_fault_silence();
    output.mute_fault(&mut || {
        render.dma.service_fault_silence();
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
