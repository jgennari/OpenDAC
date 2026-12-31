//! NanoD CAL worker for FLAC and, with audio-engine, MPEG Layer III.
//!
//! The loader image supplies code and constants in SYSRAM1. Core A mirrors
//! low RX to HIGHRAM1 before releasing CAL.
//! With split-player, Reset retains the separately delivered module above
//! the catalog and Core A stages it from there.
//! HIGHRAM0 contains the reset image, CAL stack and writable worker state.

use core::ops::Range;

use crate::core_start::{Handoff, ReadRegisters, Refusal};

use super::boot::{BootImage, FAULT_LATCH_OFFSET, VECTOR_BASE};

const CRU: u32 = 0x4018_0000;
const CLKSEL1: u32 = CRU + 0x18;
const GATE: u32 = CRU + 0x80;
const RESET: u32 = CRU + 0xcc;
const CAL: u32 = 1 << 2;
const CAL_MASK: u32 = CAL << 16;
const CAL_STATUS: u32 = 0x5001_00e4;
const CAL_FAULT: u32 = 0xc;
const START_POLLS: usize = 2_000;
const STACK_GUARD: u32 = 0x4361_6c42;
const STACK_FILL: u32 = 0x7e5a_93c1;
#[cfg(feature = "audio-engine-output-irq")]
const PEQ_GUARD: u32 = DSP.end - 8;
#[cfg(feature = "audio-engine-output-irq")]
const DSP_GUARD: u32 = 0x5065_7142;

pub const VECTORS: Range<u32> = VECTOR_BASE..VECTOR_BASE + 0x1000;
pub const STACK: Range<u32> = VECTORS.end..VECTORS.end + 0x2000;
pub const SHARED: Range<u32> = STACK.end..STACK.end + 0x1000;
pub const WORKSPACE: Range<u32> = SHARED.end..SHARED.end + 37 * 1024;
#[cfg(feature = "audio-engine-output-irq")]
const DSP: Range<u32> = WORKSPACE.end..WORKSPACE.end + 2048;
#[cfg(feature = "audio-engine-output-irq")]
pub const RESERVATION: Range<u32> = VECTORS.start..DSP.end;
#[cfg(not(feature = "audio-engine-output-irq"))]
pub const RESERVATION: Range<u32> = VECTORS.start..WORKSPACE.end;

const _: () = {
    assert!(core::mem::size_of::<BootImage>() as u32 <= VECTORS.end - VECTORS.start);
    assert!(RESERVATION.end <= crate::memory::HIGHRAM0.end);
    assert!(
        core::mem::size_of::<crate::flac::Workspace>() as u32 == WORKSPACE.end - WORKSPACE.start
    );
    assert!(STACK.end.is_multiple_of(8) && SHARED.start.is_multiple_of(32));
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WorkerFault {
    Retired,
    Reset(u32),
    Gate(u32),
    Core(u32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartFault {
    Format,
    Handoff(Refusal),
    SramReadback(u32),
    SramOccupied(u32),
    Hardware(WorkerFault),
    Timeout,
}

impl StartFault {
    pub fn code(self) -> u32 {
        match self {
            Self::Format => 1,
            Self::Handoff(reason) => 2 + reason as u32,
            Self::SramReadback(_) => 10,
            Self::SramOccupied(_) => 16,
            Self::Hardware(WorkerFault::Retired) => 11,
            Self::Hardware(WorkerFault::Reset(_)) => 12,
            Self::Hardware(WorkerFault::Gate(_)) => 13,
            Self::Hardware(WorkerFault::Core(_)) => 14,
            Self::Timeout => 15,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetireError {
    Handoff(Refusal),
    Reset(u32),
    Gate(u32),
    StackGuard(u32),
    DspGuard(u32),
}

/// Reuse the probe's guarded power, reset and memory-path validation, then
/// admit the exact boosted tuple from clocks::playback.
fn preflight(io: &mut impl ReadRegisters) -> Result<u32, StartFault> {
    let handoff = Handoff::capture(io);
    match handoff.validate() {
        Err(Refusal::ClockProfile) => {}
        Ok(()) => return Err(StartFault::Handoff(Refusal::ClockProfile)),
        Err(fault) => return Err(StartFault::Handoff(fault)),
    }
    if handoff.resets[1] & 2 != 0 {
        return Err(StartFault::Handoff(Refusal::MemoryPathGatedOrReset));
    }
    if handoff.apll != [0x4020, 0x9441, 1]
        || handoff.mode & 0x3f01 != 1
        || handoff.clock_select != 0x0333
        || io.read_register(CLKSEL1) != 0x0100
    {
        return Err(StartFault::Handoff(Refusal::ClockProfile));
    }
    Ok(handoff.gates[0] & CAL)
}

struct Vectors {
    reset: u32,
    fault: u32,
    entry: u32,
    context: u32,
}

impl Vectors {
    fn validate(&self) -> Result<(), StartFault> {
        #[cfg(not(feature = "split-player"))]
        let rx = crate::memory::SYSRAM1;
        #[cfg(feature = "split-player")]
        let rx = crate::memory::SYSRAM0;
        if !SHARED.contains(&self.context)
            || [self.reset, self.fault, self.entry]
                .into_iter()
                .any(|pc| pc & 1 == 0 || !rx.contains(&(pc & !1)))
        {
            return Err(StartFault::Handoff(Refusal::InvalidImage));
        }
        Ok(())
    }

    fn word(&self, index: usize) -> u32 {
        match index {
            0 => STACK.end,
            1 => self.reset,
            7..=10 | 13 => 0,
            256 => self.entry,
            257 => self.context,
            _ => self.fault,
        }
    }
}

trait CalIo: ReadRegisters {
    fn write_cru(&mut self, address: u32, masked: u32);
    fn settle(&mut self);
}

fn ungate(io: &mut impl CalIo, original_gate: u32) -> Result<(), WorkerFault> {
    if original_gate != 0 {
        io.write_cru(GATE, CAL_MASK);
        io.settle();
    }
    let gate = io.read_register(GATE);
    if gate & CAL != 0 {
        return Err(WorkerFault::Gate(gate));
    }
    let reset = io.read_register(RESET);
    if reset & CAL == 0 {
        return Err(WorkerFault::Reset(reset));
    }
    Ok(())
}

fn release(io: &mut impl CalIo) -> Result<(), WorkerFault> {
    io.write_cru(RESET, CAL_MASK);
    io.settle();
    check_running(io)
}

fn check_running(io: &mut impl ReadRegisters) -> Result<(), WorkerFault> {
    let reset = io.read_register(RESET);
    if reset & CAL != 0 {
        return Err(WorkerFault::Reset(reset));
    }
    let gate = io.read_register(GATE);
    if gate & CAL != 0 {
        return Err(WorkerFault::Gate(gate));
    }
    let status = io.read_register(CAL_STATUS);
    if status & CAL_FAULT != 0 {
        return Err(WorkerFault::Core(status));
    }
    // The software latch also covers a panic that parks without hardware lockup.
    let fault = io.read_register(VECTOR_BASE + FAULT_LATCH_OFFSET);
    if fault != 0 {
        return Err(WorkerFault::Core(fault));
    }
    Ok(())
}

fn restore(io: &mut impl CalIo, original_gate: u32) -> Result<(), RetireError> {
    if io.read_register(RESET) & CAL == 0 {
        io.write_cru(RESET, CAL_MASK | CAL);
        io.settle();
    }
    let reset = io.read_register(RESET);
    if reset & CAL == 0 {
        return Err(RetireError::Reset(reset));
    }

    if io.read_register(GATE) & CAL != original_gate {
        io.write_cru(GATE, CAL_MASK | original_gate);
        io.settle();
    }
    let gate = io.read_register(GATE);
    if gate & CAL != original_gate {
        return Err(RetireError::Gate(gate));
    }
    let reset = io.read_register(RESET);
    if reset & CAL == 0 {
        return Err(RetireError::Reset(reset));
    }
    Ok(())
}

/// Only sample when reset is verified and CAL cannot modify the stack.
fn retired_memory(io: &mut impl ReadRegisters) -> Result<u16, RetireError> {
    let reset = io.read_register(RESET);
    if reset & CAL == 0 {
        return Err(RetireError::Reset(reset));
    }
    let floor = io.read_register(STACK.start);
    if floor != STACK_GUARD {
        return Err(RetireError::StackGuard(floor));
    }
    #[cfg(feature = "audio-engine-output-irq")]
    {
        let guard = io.read_register(PEQ_GUARD);
        if guard != DSP_GUARD {
            return Err(RetireError::DspGuard(guard));
        }
    }
    let mut bottom = STACK.start + 4;
    while bottom < STACK.end && io.read_register(bottom) == STACK_FILL ^ bottom {
        bottom += 4;
    }
    Ok((STACK.end - bottom) as u16)
}

fn wait_ready(
    io: &mut impl CalIo,
    mut status: impl FnMut() -> super::Status,
) -> Result<(), StartFault> {
    for _ in 0..START_POLLS {
        check_running(io).map_err(StartFault::Hardware)?;
        if status() != super::Status::Starting {
            return Ok(());
        }
        io.settle();
    }
    Err(StartFault::Timeout)
}

#[cfg(all(target_arch = "arm", target_os = "none"))]
pub use arm::{HardwareWorker, StartError, prepare_local_rx, start};

#[cfg(all(
    target_arch = "arm",
    target_os = "none",
    feature = "audio-engine-output-irq"
))]
pub use arm::{CompressedPlan, PreparedRx, start_compressed, start_local};

#[cfg(all(
    target_arch = "arm",
    target_os = "none",
    feature = "audio-engine-output-irq"
))]
pub(crate) use arm::decode_ticks;

#[cfg(all(target_arch = "arm", target_os = "none"))]
#[allow(unsafe_code)]
mod arm {
    use core::{
        marker::PhantomData,
        mem::{align_of, size_of},
        ptr::{read_volatile, write_bytes, write_volatile},
        sync::atomic::Ordering,
    };

    use crate::flac::{StreamInfo, Workspace};

    use super::*;
    #[cfg(feature = "audio-engine-output-irq")]
    use crate::decode_core::mp3::OutputPolicy;
    use crate::decode_core::{Client, Mailbox, Worker, boot::synchronize_before_release};
    #[cfg(all(feature = "audio-engine-output-irq", not(feature = "split-player")))]
    use crate::decode_core::{DecodePoll, Decoder, Fault, Status, Stereo, mp3::CoreMp3};
    #[cfg(not(feature = "split-player"))]
    use crate::decode_core::{boot::park, flac::NativeFlac};

    #[cfg(feature = "audio-engine-output-irq")]
    pub(crate) fn decode_ticks() -> u32 {
        unsafe { read_volatile(crate::registers::SYSTICK_VAL as *const u32) }
    }

    #[cfg(not(feature = "split-player"))]
    const CPU_ID: u32 = 0x5001_00fc;
    const MAILBOX: *mut Mailbox = SHARED.start as *mut Mailbox;
    const CONTEXT_ADDR: u32 = SHARED.start + size_of::<Mailbox>() as u32;
    const CONTEXT: *mut Context = CONTEXT_ADDR as *mut Context;
    const ARENA: *mut Workspace = WORKSPACE.start as *mut Workspace;
    #[cfg(all(feature = "audio-engine-output-irq", not(feature = "split-player")))]
    const MP3_ARENA: *mut crate::mp3::Workspace = WORKSPACE.start as *mut crate::mp3::Workspace;

    #[cfg(feature = "audio-engine-output-irq")]
    const PEQ_CONTROL: *mut super::super::peq::Control = DSP.start as *mut _;
    #[cfg(feature = "audio-engine-output-irq")]
    const PEQ_RATE: *mut u32 = (DSP.end - 4) as *mut _;
    #[cfg(all(feature = "audio-engine-output-irq", not(feature = "split-player")))]
    const PEQ_RENDER: *mut super::super::peq::Renderer = (DSP.start + 512) as *mut _;

    #[cfg(feature = "audio-engine-output-irq")]
    const _: () = {
        use super::super::peq::{Control, Renderer};
        assert!(size_of::<Control>() <= 512);
        assert!(size_of::<Renderer>() <= 1528);
        assert!(DSP.start.is_multiple_of(align_of::<Control>() as u32));
        assert!((DSP.start + 512).is_multiple_of(align_of::<Renderer>() as u32));
    };

    #[cfg(not(feature = "audio-engine-output-irq"))]
    type Codec = StreamInfo;

    #[cfg(feature = "audio-engine-output-irq")]
    #[derive(Clone, Copy)]
    enum Codec {
        Flac(StreamInfo),
        Wav {
            #[cfg_attr(feature = "split-player", allow(dead_code))]
            offset: u32,
        },
        Mp3 {
            #[cfg_attr(
                feature = "split-player",
                expect(dead_code, reason = "read by the CAL ELF")
            )]
            audio_offset: u32,
            source_hz: u32,
            policy: OutputPolicy,
        },
    }

    #[cfg(feature = "audio-engine-output-irq")]
    #[derive(Clone, Copy)]
    pub struct CompressedPlan {
        codec: Codec,
        size: u32,
    }

    #[cfg(feature = "audio-engine-output-irq")]
    impl CompressedPlan {
        pub fn flac(info: StreamInfo, size: u32) -> Result<Self, StartFault> {
            validate_flac(info, size)?;
            Ok(Self {
                codec: Codec::Flac(info),
                size,
            })
        }

        pub fn wav(range: crate::wav::PcmRange) -> Result<Self, StartFault> {
            let offset = u32::try_from(range.offset).map_err(|_| StartFault::Format)?;
            let size = range
                .frames
                .checked_mul(4)
                .and_then(|len| offset.checked_add(len))
                .filter(|&end| end > offset)
                .ok_or(StartFault::Format)?;
            Ok(Self {
                codec: Codec::Wav { offset },
                size,
            })
        }

        pub fn mp3(
            audio_offset: u32,
            size: u32,
            expected_source_hz: u32,
            policy: OutputPolicy,
        ) -> Result<Self, StartFault> {
            let supported = match expected_source_hz {
                44_100 | 48_000 => true,
                8_000 | 11_025 | 12_000 | 16_000 | 22_050 | 24_000 | 32_000 => {
                    policy == OutputPolicy::Convert48k
                }
                _ => false,
            };
            if size.saturating_sub(audio_offset) < 4 || !supported {
                return Err(StartFault::Format);
            }
            Ok(Self {
                codec: Codec::Mp3 {
                    audio_offset,
                    source_hz: expected_source_hz,
                    policy,
                },
                size,
            })
        }

        pub const fn music_format(self) -> opendac::ui::MusicFormat {
            use opendac::ui::MusicFormat;
            match self.codec {
                Codec::Flac(info) => info.music_format(),
                Codec::Wav { .. } => MusicFormat::WavPcm16Stereo48k,
                Codec::Mp3 { .. } => MusicFormat::Mp3,
            }
        }

        pub const fn output_hz(self) -> u32 {
            match self.codec {
                Codec::Flac(info) => info.rate,
                Codec::Wav { .. } => 48_000,
                Codec::Mp3 {
                    source_hz,
                    policy: OutputPolicy::Native,
                    ..
                } => source_hz,
                Codec::Mp3 {
                    policy: OutputPolicy::Convert48k,
                    ..
                } => 48_000,
            }
        }

        pub const fn size(self) -> u32 {
            self.size
        }
    }

    #[cfg_attr(
        feature = "split-player",
        expect(dead_code, reason = "read by the CAL ELF")
    )]
    struct Context {
        worker: Worker<'static>,
        codec: Codec,
        size: u32,
    }

    #[cfg(any(feature = "cal-worker", feature = "split-player"))]
    core::arch::global_asm!(
        ".global __cal_abi_version",
        ".set __cal_abi_version, 2",
        ".global __cal_context_size",
        ".set __cal_context_size, {context_size}",
        ".global __cal_context_align",
        ".set __cal_context_align, {context_align}",
        ".global __cal_codec_size",
        ".set __cal_codec_size, {codec_size}",
        ".global __cal_codec_align",
        ".set __cal_codec_align, {codec_align}",
        context_size = const size_of::<Context>(),
        context_align = const align_of::<Context>(),
        codec_size = const size_of::<Codec>(),
        codec_align = const align_of::<Codec>(),
    );

    const _: () = {
        assert!(CONTEXT_ADDR.is_multiple_of(align_of::<Context>() as u32));
        assert!(CONTEXT_ADDR + size_of::<Context>() as u32 <= SHARED.end);
        assert!(
            WORKSPACE
                .start
                .is_multiple_of(align_of::<Workspace>() as u32)
        );
    };

    #[cfg(feature = "audio-engine-output-irq")]
    const _: () = {
        assert!(size_of::<crate::mp3::Workspace>() as u32 <= WORKSPACE.end - WORKSPACE.start);
        assert!(
            WORKSPACE
                .start
                .is_multiple_of(align_of::<crate::mp3::Workspace>() as u32)
        );
    };

    struct Mmio<S>(S);

    impl<S> ReadRegisters for Mmio<S> {
        fn read_register(&mut self, address: u32) -> u32 {
            // This adapter uses the documented register path qualified at start.
            unsafe { read_volatile(address as *const u32) }
        }
    }

    impl<S: FnMut()> CalIo for Mmio<S> {
        fn write_cru(&mut self, address: u32, masked: u32) {
            unsafe { write_volatile(address as *mut u32, masked) };
        }

        fn settle(&mut self) {
            synchronize_before_release();
            (self.0)();
        }
    }

    #[must_use = "retire CAL before releasing its hardware or SRAM reservation"]
    pub struct HardwareWorker {
        client: Client<'static>,
        reservation: Reservation,
    }

    #[derive(Debug)]
    struct Reservation {
        original_gate: u32,
        staged: bool,
        retired: bool,
        stack_watermark: u16,
        core_a: PhantomData<*mut ()>,
    }

    #[derive(Debug)]
    pub struct StartError {
        pub fault: StartFault,
        pub cleanup: Result<(), RetireError>,
        recovery: Option<Reservation>,
    }

    impl StartError {
        /// Retry failed cleanup while the hardware and SRAM remain reserved.
        /// The settle callback must wait at least 5 µs.
        pub fn retry_retire(&mut self, settle: impl FnMut()) -> Result<(), RetireError> {
            if let Some(reservation) = self.recovery.as_mut() {
                self.cleanup = reservation.retire(&mut Mmio(settle));
            }
            self.cleanup
        }
    }

    impl HardwareWorker {
        #[cfg(feature = "audio-engine-output-irq")]
        pub fn peak_decode_ticks(&self) -> u32 {
            self.client.shared.peak_decode_ticks.load(Ordering::Relaxed)
        }

        pub fn client(&mut self) -> &mut Client<'static> {
            &mut self.client
        }

        /// Read CAL state during playback, including during queued PCM drain.
        pub fn check(&self) -> Result<(), WorkerFault> {
            if self.reservation.retired {
                return Err(WorkerFault::Retired);
            }
            check_running(&mut Mmio(()))
        }

        /// Stop CAL independently of a mailbox acknowledgement. Verify reset
        /// before restoring the inherited gate. Retry while ownership holds.
        /// The settle callback must wait at least 5 µs.
        pub fn retire(&mut self, settle: impl FnMut()) -> Result<(), RetireError> {
            self.reservation.retire(&mut Mmio(settle))
        }

        /// Stack bytes overwritten during the retired run. A zero value
        /// means the worker did not retire with a measured watermark.
        pub fn stack_watermark(&self) -> u16 {
            self.reservation.stack_watermark
        }
    }

    impl Reservation {
        fn retire(&mut self, io: &mut impl CalIo) -> Result<(), RetireError> {
            if self.retired {
                return Ok(());
            }
            if self.staged {
                // Both endpoints share this atomic field until CAL reset.
                unsafe { (*MAILBOX).stop.store(true, Ordering::Release) };
            }
            restore(io, self.original_gate)?;
            if self.staged {
                self.stack_watermark = retired_memory(io)?;
            }
            self.retired = true;
            Ok(())
        }
    }

    /// Proof that this session staged the CAL image under reset at idle clocks.
    pub struct PreparedRx(());

    /// Validate the idle Loader handoff and stage the mirror with CAL held reset.
    ///
    /// # Safety
    /// The caller must exclusively own the mirror, CAL, both SRAM interfaces,
    /// the APLL and the bridge through launch and retirement. CAL_RX is
    /// uninitialized application RAM after Loader hands control to Core A.
    /// The activity check is supplemental. Never call while Loader or another
    /// processor owns this RAM.
    pub unsafe fn prepare_local_rx(handoff: Handoff) -> Result<PreparedRx, StartFault> {
        handoff.validate().map_err(StartFault::Handoff)?;
        if handoff.resets[1] & 2 != 0 {
            return Err(StartFault::Handoff(Refusal::MemoryPathGatedOrReset));
        }
        let source = &raw const __cal_rx_source as u32;
        let limit = &raw const __cal_rx_limit as u32;
        let base = &raw mut __cal_rx_base as u32;
        let end = base + (limit - source);
        let delta = source - base;
        let read = |address: u32| unsafe { read_volatile(address as *const u32) };
        let write = |address: u32, value| unsafe { write_volatile(address as *mut u32, value) };

        // SRAM is retained across warm resets and may contain an older image.
        // Check for unexpected writers before touching even the probe words.
        let mut sample = 0u32;
        let mut mirrored = true;
        for address in (base..end).step_by(4) {
            let word = read(address);
            sample = sample.rotate_left(5).wrapping_add(word);
            mirrored &= word == read(address + delta);
        }
        synchronize_before_release();
        let mut repeat = 0u32;
        for address in (base..end).step_by(4) {
            repeat = repeat.rotate_left(5).wrapping_add(read(address));
        }
        if sample != repeat || read(RESET) & CAL == 0 {
            return Err(StartFault::SramOccupied(base));
        }

        // Probe the final two words. Compare the corresponding SYSRAM and
        // HIGHRAM0 positions and the words just outside both ends of the
        // reservation. Restore the original probe words before returning.
        let last = end - 4;
        let first = last - 4;
        let aliases = [
            base - 4,
            end,
            limit - 8,
            limit - 4,
            VECTOR_BASE + (first & 0x1ffff),
            VECTOR_BASE + (last & 0x1ffff),
        ];
        let guards = aliases.map(read);
        let originals = [read(first), read(last)];
        let first_probe = !originals[0];
        let mut last_probe = originals[1] ^ 0x5aa5_5aa5;
        if last_probe == first_probe {
            last_probe ^= 1;
        }
        write(first, first_probe);
        write(last, last_probe);
        synchronize_before_release();
        let good =
            read(first) == first_probe && read(last) == last_probe && aliases.map(read) == guards;
        write(first, originals[0]);
        write(last, originals[1]);
        synchronize_before_release();
        if !good
            || read(first) != originals[0]
            || read(last) != originals[1]
            || aliases.map(read) != guards
        {
            return Err(StartFault::SramReadback(first));
        }

        if !mirrored {
            for address in (base..end).step_by(4) {
                write(address, read(address + delta));
            }
            synchronize_before_release();
            for address in (base..end).step_by(4) {
                if read(address) != read(address + delta) {
                    return Err(StartFault::SramReadback(address));
                }
            }
        }
        if aliases.map(read) != guards {
            return Err(StartFault::SramReadback(base));
        }
        Ok(PreparedRx(()))
    }

    /// Launch Core B under the already-settled 192 MHz playback profile.
    ///
    /// # Safety
    ///
    /// Core A must exclusively own CAL, the shared fabric configuration and
    /// RESERVATION and the HIGHRAM1 RX mirror. Both cores need coherent
    /// normal memory there. Low SYSRAM1 RX must contain the worker, its
    /// callees and its read-only data and support execution at a fixed delta.
    /// Preserve the original RX for absolute references. In split mode, Reset
    /// retains the module linked for HIGHRAM1 above the catalog instead. Keep
    /// the admitted clocks and power/fabric configuration until CAL retires.
    /// The settle callback must wait at least 5 µs without accessing these
    /// resources. Drop the previous client before reinitializing or
    /// reassigning the mailbox, and preserve ownership on failed cleanup or
    /// if the handle is dropped before retirement. The platform must qualify
    /// reset as a quiescent CAL boundary.
    pub unsafe fn start(
        info: StreamInfo,
        size: u32,
        rx: PreparedRx,
        settle: impl FnMut(),
    ) -> Result<HardwareWorker, StartError> {
        #[cfg(feature = "audio-engine-output-irq")]
        {
            let plan = CompressedPlan::flac(info, size).map_err(refused)?;
            unsafe { start_compressed(plan, &rx, settle) }
        }
        #[cfg(not(feature = "audio-engine-output-irq"))]
        {
            validate_flac(info, size).map_err(refused)?;
            unsafe { launch(info, size, 0, &rx, settle) }
        }
    }

    /// Launch a validated compressed plan with the same reservation as FLAC.
    ///
    /// # Safety
    /// The caller must meet the exclusivity, clock, RX and retirement
    /// requirements documented on [`start`].
    #[cfg(feature = "audio-engine-output-irq")]
    pub unsafe fn start_compressed(
        plan: CompressedPlan,
        rx: &PreparedRx,
        settle: impl FnMut(),
    ) -> Result<HardwareWorker, StartError> {
        unsafe { launch(plan.codec, plan.size, 0, rx, settle) }
    }

    /// Start a local playback worker gated on its first PEQ command.
    ///
    /// # Safety
    /// See the ownership, clock and retirement requirements on [`start`].
    #[cfg(feature = "audio-engine-output-irq")]
    pub unsafe fn start_local(
        plan: CompressedPlan,
        rx: &PreparedRx,
        settle: impl FnMut(),
    ) -> Result<HardwareWorker, StartError> {
        unsafe { launch(plan.codec, plan.size, plan.output_hz(), rx, settle) }
    }

    fn validate_flac(info: StreamInfo, size: u32) -> Result<(), StartFault> {
        if crate::native_pipeline::Profile::from_stream(info).is_none() || size <= 42 {
            return Err(StartFault::Format);
        }
        Ok(())
    }

    fn refused(fault: StartFault) -> StartError {
        StartError {
            fault,
            cleanup: match fault {
                StartFault::Handoff(reason) if reason != Refusal::ClockProfile => {
                    Err(RetireError::Handoff(reason))
                }
                _ => Ok(()),
            },
            recovery: None,
        }
    }

    unsafe fn launch(
        codec: Codec,
        size: u32,
        peq_rate: u32,
        _rx: &PreparedRx,
        settle: impl FnMut(),
    ) -> Result<HardwareWorker, StartError> {
        let mut io = Mmio(settle);
        let original_gate = preflight(&mut io).map_err(refused)?;
        let mut reservation = Reservation {
            original_gate,
            staged: false,
            retired: false,
            stack_watermark: 0,
            core_a: PhantomData,
        };
        let result = (|| {
            ungate(&mut io, original_gate).map_err(StartFault::Hardware)?;
            // The verified reset gives Core A exclusive access to CAL SRAM.
            let client = unsafe { stage(codec, size, peq_rate)? };
            reservation.staged = true;
            #[cfg(feature = "split-player")]
            verify_local_rx(&mut io)?;
            release(&mut io).map_err(StartFault::Hardware)?;
            wait_ready(&mut io, || client.status())?;
            Ok(client)
        })();
        match result {
            Ok(client) => Ok(HardwareWorker {
                client,
                reservation,
            }),
            Err(fault) => {
                let cleanup = reservation.retire(&mut io);
                Err(StartError {
                    fault,
                    cleanup,
                    recovery: cleanup.is_err().then_some(reservation),
                })
            }
        }
    }

    #[cfg(feature = "split-player")]
    fn verify_local_rx(io: &mut impl ReadRegisters) -> Result<(), StartFault> {
        let base = &raw mut __cal_rx_base as u32;
        let end = &raw const __cal_rx_end as u32;
        let expected: u32;
        // Load the absolute linker value as data, without treating it as
        // an address. Every 32-bit value is a possible checksum.
        unsafe {
            core::arch::asm!("ldr {}, =__cal_checksum", out(reg) expected, options(nostack));
        }
        let mut hash = 0x811c_9dc5u32;
        for address in (base..end).step_by(4) {
            hash = (hash ^ io.read_register(address)).wrapping_mul(0x0100_0193);
        }
        if hash != expected || io.read_register(RESET) & CAL == 0 {
            return Err(StartFault::SramOccupied(base));
        }
        Ok(())
    }

    // Split builds supply source aliases for the separate worker.
    // Unified builds take the local shim and worker addresses.
    unsafe extern "C" {
        static __cal_rx_source: u32;
        static __cal_rx_limit: u32;
        static mut __cal_rx_base: u32;
        #[cfg(feature = "split-player")]
        static __cal_rx_end: u32;
        #[cfg(feature = "split-player")]
        fn cal_payload_worker_entry() -> !;
        fn opendac_decode_core_reset() -> !;
        fn opendac_decode_core_fault() -> !;
    }

    unsafe fn stage(
        codec: Codec,
        size: u32,
        _peq_rate: u32,
    ) -> Result<Client<'static>, StartFault> {
        let mut vectors = Vectors {
            reset: opendac_decode_core_reset as *const () as u32,
            fault: opendac_decode_core_fault as *const () as u32,
            #[cfg(not(feature = "split-player"))]
            entry: worker_entry as *const () as u32,
            #[cfg(feature = "split-player")]
            entry: cal_payload_worker_entry as *const () as u32,
            context: CONTEXT_ADDR,
        };
        vectors.validate()?;
        let source = &raw const __cal_rx_source as u32;
        let limit = &raw const __cal_rx_limit as u32;
        let destination = &raw mut __cal_rx_base as u32;
        let delta = source - destination;
        for pc in [&mut vectors.reset, &mut vectors.fault, &mut vectors.entry] {
            if !(source..limit).contains(pc) {
                return Err(StartFault::Handoff(Refusal::InvalidImage));
            }
            *pc -= delta;
        }
        // Write BootImage directly to HIGHRAM to avoid materializing it
        // on Core A's stack.
        let word_count = size_of::<BootImage>() / size_of::<u32>();
        unsafe {
            for address in (STACK.start + 4..STACK.end).step_by(4) {
                write_volatile(address as *mut u32, STACK_FILL ^ address);
            }
            write_volatile(STACK.start as *mut u32, STACK_GUARD);
            for index in 0..word_count {
                write_volatile((VECTOR_BASE as *mut u32).add(index), vectors.word(index));
            }

            synchronize_before_release();
            for index in 0..word_count {
                let address = VECTOR_BASE + index as u32 * 4;
                if read_volatile(address as *const u32) != vectors.word(index) {
                    return Err(StartFault::SramReadback(address));
                }
            }
            if read_volatile(STACK.start as *const u32) != STACK_GUARD {
                return Err(StartFault::SramReadback(STACK.start));
            }

            // Clear the shared codec reservation in place. Both workspaces
            // accept all-zero bytes and only the selected type is borrowed.
            write_bytes(ARENA, 0, 1);
            // Mailbox contains integer arrays, bools, their atomic forms
            // and UnsafeCells. Zero is valid for each field. Split sets
            // the initial flags. In-place initialization avoids a 3 KiB
            // temporary on the Core A stack.
            write_bytes(MAILBOX, 0, 1);
            let (client, worker) = (&mut *MAILBOX).split(size);
            #[cfg(feature = "audio-engine-output-irq")]
            let client = {
                let mut client = client;
                PEQ_CONTROL.write(super::super::peq::Control::new());
                write_volatile(PEQ_GUARD as *mut u32, DSP_GUARD);
                write_volatile(PEQ_RATE, _peq_rate);
                if _peq_rate != 0 {
                    client.peq = Some(&*PEQ_CONTROL);
                }
                client
            };
            CONTEXT.write(Context {
                worker,
                codec,
                size,
            });
            synchronize_before_release();
            #[cfg(feature = "audio-engine-output-irq")]
            {
                if read_volatile(PEQ_GUARD as *const u32) != DSP_GUARD {
                    return Err(StartFault::SramReadback(PEQ_GUARD));
                }
                if read_volatile(PEQ_RATE) != _peq_rate {
                    return Err(StartFault::SramReadback(PEQ_RATE as u32));
                }
                if read_volatile(STACK.start as *const u32) != STACK_GUARD {
                    return Err(StartFault::SramReadback(STACK.start));
                }
            }
            Ok(client)
        }
    }

    #[cfg(not(feature = "split-player"))]
    #[cfg_attr(feature = "cal-worker", unsafe(no_mangle))]
    unsafe extern "C" fn worker_entry(context: u32) -> ! {
        if context != CONTEXT_ADDR || unsafe { read_volatile(CPU_ID as *const u32) } != 1 {
            park();
        }
        // The vector shim acquires Core A's staged writes before branching.
        let Context {
            mut worker,
            codec,
            size,
        } = unsafe { CONTEXT.read() };
        #[cfg(not(feature = "audio-engine-output-irq"))]
        let mut decoder = NativeFlac::new(codec, size, unsafe { &mut *ARENA });
        #[cfg(feature = "audio-engine-output-irq")]
        let mut decoder = match codec {
            Codec::Flac(info) => {
                CompressedDecoder::Flac(NativeFlac::new(info, size, unsafe { &mut *ARENA }))
            }
            Codec::Wav { offset } => {
                // WAV exclusively borrows the first sector of the decoder
                // workspace and leaves the private stack for call frames.
                let bytes = unsafe { &mut *ARENA.cast::<[u8; super::super::PCM_FRAMES * 4]>() };
                CompressedDecoder::Wav(super::super::wav::Wav::new(offset, size, bytes))
            }
            Codec::Mp3 {
                audio_offset,
                source_hz,
                policy,
            } => {
                match CoreMp3::new(audio_offset, size, source_hz, policy, unsafe {
                    &mut *MP3_ARENA
                }) {
                    Ok(decoder) => CompressedDecoder::Mp3(decoder),
                    Err(_) => {
                        worker.finish(Status::DecodeFault);
                        park();
                    }
                }
            }
        };
        #[cfg(feature = "audio-engine-output-irq")]
        {
            use crate::registers::{SYSTICK_CTRL, SYSTICK_LOAD, SYSTICK_VAL};
            // CAL has its own SysTick. Use the confirmed 192 MHz core clock
            // with no timer exception and leave Core A's timebase alone.
            unsafe {
                write_volatile(SYSTICK_CTRL as *mut u32, 0);
                write_volatile(SYSTICK_LOAD as *mut u32, 0xff_ffff);
                write_volatile(SYSTICK_VAL as *mut u32, 0);
                write_volatile(SYSTICK_CTRL as *mut u32, 5);
            }
        }
        #[cfg(feature = "audio-engine-output-irq")]
        let (rate, control, renderer) = unsafe {
            let rate = read_volatile(PEQ_RATE);
            PEQ_RENDER.write(super::super::peq::Renderer::new(rate));
            (rate, &*PEQ_CONTROL, &mut *PEQ_RENDER)
        };
        loop {
            #[cfg(feature = "audio-engine-output-irq")]
            let status = worker.poll_peq(&mut decoder, control, renderer, rate != 0, decode_ticks);
            #[cfg(not(feature = "audio-engine-output-irq"))]
            let status = worker.poll(&mut decoder);
            if status.is_terminal() {
                park();
            }
        }
    }

    #[cfg(all(feature = "audio-engine-output-irq", not(feature = "split-player")))]
    enum CompressedDecoder<'a> {
        Flac(NativeFlac<'a>),
        Mp3(CoreMp3<'a>),
        Wav(super::super::wav::Wav<'a>),
    }

    #[cfg(all(feature = "audio-engine-output-irq", not(feature = "split-player")))]
    impl Decoder for CompressedDecoder<'_> {
        fn sequential_input(&self) -> bool {
            matches!(self, Self::Flac(decoder) if decoder.sequential_input())
        }

        fn poll(
            &mut self,
            read: impl FnMut(u32, &mut [u8]) -> Result<usize, Fault>,
            pcm: &mut [Stereo],
        ) -> Result<DecodePoll, Fault> {
            match self {
                Self::Flac(decoder) => decoder.poll(read, pcm),
                Self::Mp3(decoder) => decoder.poll(read, pcm),
                Self::Wav(decoder) => decoder.poll(read, pcm),
            }
        }

        fn at_pcm_boundary(&self) -> bool {
            match self {
                Self::Flac(decoder) => decoder.at_pcm_boundary(),
                _ => true,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use self::std::{collections::BTreeMap, vec::Vec};

    use super::*;
    use crate::decode_core::Status;

    struct Model {
        registers: BTreeMap<u32, u32>,
        writes: Vec<(u32, u32)>,
        ignored: Option<(u32, u32)>,
        settling: bool,
        delays: usize,
    }

    impl Model {
        fn playback(gate: u32) -> Self {
            Self {
                registers: BTreeMap::from([
                    (CRU, 0x4020),
                    (CRU + 4, 0x9441),
                    (CRU + 8, 1),
                    (CRU + 0x10, 1),
                    (CRU + 0x14, 0x0333),
                    (CLKSEL1, 0x0100),
                    (GATE, gate | 1 << 14),
                    (RESET, CAL | 1 << 7),
                ]),
                writes: Vec::new(),
                ignored: None,
                settling: false,
                delays: 0,
            }
        }
    }

    impl ReadRegisters for Model {
        fn read_register(&mut self, address: u32) -> u32 {
            assert!(!self.settling);
            *self.registers.get(&address).unwrap_or(&0)
        }
    }

    impl CalIo for Model {
        fn write_cru(&mut self, address: u32, masked: u32) {
            assert!(!self.settling);
            assert!(matches!(address, GATE | RESET));
            assert_eq!(masked >> 16, CAL);
            if address == GATE {
                assert_ne!(self.registers[&RESET] & CAL, 0);
            }
            self.writes.push((address, masked));
            self.settling = true;
            if self.ignored != Some((address, masked)) {
                let value = self.registers.get_mut(&address).unwrap();
                *value = (*value & !CAL) | (masked & CAL);
            }
        }

        fn settle(&mut self) {
            self.settling = false;
            self.delays += 1;
        }
    }

    #[test]
    fn validates_only_the_settled_playback_handoff() {
        assert_eq!(preflight(&mut Model::playback(0)), Ok(0));
        assert_eq!(preflight(&mut Model::playback(CAL)), Ok(CAL));

        for (reg, value, refusal) in [
            (CRU + 4, 0x9041, Refusal::ClockProfile),
            (CRU + 4, 0x9501, Refusal::ClockProfile),
            (CRU + 0x14, 0x0330, Refusal::ClockProfile),
            (CLKSEL1, 0, Refusal::ClockProfile),
            (RESET, 0, Refusal::CoreAlreadyReleased),
            (GATE, 1 << 3, Refusal::MemoryPathGatedOrReset),
            (GATE, 1 << 6, Refusal::PmuOrGrfInaccessible),
            (0x5002_0010, 2, Refusal::HighDomainOff),
            (0x5001_00fc, 1, Refusal::WrongCore),
        ] {
            let mut io = Model::playback(0);
            io.registers.insert(reg, value);
            assert_eq!(preflight(&mut io), Err(StartFault::Handoff(refusal)));
            assert!(io.writes.is_empty());
        }
    }

    #[test]
    fn refuses_each_highram1_clock_gate() {
        for bit in 0..9 {
            let mut io = Model::playback(0);
            io.registers.insert(CRU + 0x90, 1 << bit);
            assert_eq!(
                preflight(&mut io),
                Err(StartFault::Handoff(Refusal::MemoryPathGatedOrReset))
            );
            assert!(io.writes.is_empty());
        }
    }

    #[test]
    fn vectors_match_boot_image_and_point_into_sysram1() {
        #[cfg(not(feature = "split-player"))]
        let rx = crate::memory::SYSRAM1;
        #[cfg(feature = "split-player")]
        let rx = crate::memory::SYSRAM0;
        let vectors = Vectors {
            reset: rx.start | 1,
            fault: rx.end - 1,
            entry: rx.start + 3,
            context: SHARED.start,
        };
        vectors.validate().unwrap();
        let image = BootImage::new(
            STACK.end,
            vectors.reset,
            vectors.fault,
            vectors.entry,
            vectors.context,
        )
        .unwrap();
        for (index, value) in image.words().iter().enumerate() {
            assert_eq!(*value, vectors.word(index));
        }
        for (entry, context) in [
            (rx.start, SHARED.start),
            (STACK.start | 1, SHARED.start),
            (rx.end | 1, SHARED.start),
            (rx.start | 1, WORKSPACE.start),
        ] {
            let invalid = Vectors {
                entry,
                context,
                ..vectors
            };
            assert_eq!(
                invalid.validate(),
                Err(StartFault::Handoff(Refusal::InvalidImage))
            );
        }
    }

    #[test]
    fn ready_and_retirement_restore_only_cal_bits() {
        for gate in [0, CAL] {
            let mut io = Model::playback(gate);
            let original = io.registers.clone();
            let inherited_gate = preflight(&mut io).unwrap();
            ungate(&mut io, inherited_gate).unwrap();
            release(&mut io).unwrap();
            let mut statuses = [Status::Starting, Status::Running].into_iter();
            assert_eq!(wait_ready(&mut io, || statuses.next().unwrap()), Ok(()));
            assert_eq!(restore(&mut io, inherited_gate), Ok(()));
            assert_eq!(io.registers, original);
            if gate == CAL {
                assert_eq!(
                    io.writes,
                    [
                        (GATE, CAL_MASK),
                        (RESET, CAL_MASK),
                        (RESET, CAL_MASK | CAL),
                        (GATE, CAL_MASK | CAL)
                    ]
                );
            } else {
                assert_eq!(io.writes, [(RESET, CAL_MASK), (RESET, CAL_MASK | CAL)]);
            }
        }
    }

    #[test]
    fn verifies_guards_and_measures_stack_after_cal_reset() {
        let mut io = Model::playback(CAL);
        io.registers.insert(STACK.start, STACK_GUARD);
        for address in (STACK.start + 4..STACK.end).step_by(4) {
            io.registers.insert(address, STACK_FILL ^ address);
        }
        #[cfg(feature = "audio-engine-output-irq")]
        io.registers.insert(PEQ_GUARD, DSP_GUARD);
        ungate(&mut io, CAL).unwrap();
        release(&mut io).unwrap();
        assert_eq!(retired_memory(&mut io), Err(RetireError::Reset(1 << 7)));
        io.registers.insert(STACK.end - 1240, 0);
        restore(&mut io, CAL).unwrap();
        assert_eq!(retired_memory(&mut io), Ok(1240));
        #[cfg(feature = "audio-engine-output-irq")]
        {
            io.registers.insert(PEQ_GUARD, 0);
            assert_eq!(retired_memory(&mut io), Err(RetireError::DspGuard(0)));
            io.registers.insert(PEQ_GUARD, DSP_GUARD);
        }
        io.registers.insert(STACK.start, 0);
        assert_eq!(retired_memory(&mut io), Err(RetireError::StackGuard(0)));
    }

    #[test]
    fn missing_ack_times_out_and_core_fault_preempts_ack() {
        let mut io = Model::playback(0);
        release(&mut io).unwrap();
        assert_eq!(
            wait_ready(&mut io, || Status::Starting),
            Err(StartFault::Timeout)
        );
        assert_eq!(io.delays, START_POLLS + 1);
        io.registers.insert(VECTOR_BASE + FAULT_LATCH_OFFSET, 1);
        assert_eq!(
            wait_ready(&mut io, || panic!("mailbox must follow CAL latch check")),
            Err(StartFault::Hardware(WorkerFault::Core(1)))
        );
        io.registers.insert(CAL_STATUS, CAL_FAULT);
        assert_eq!(
            wait_ready(&mut io, || panic!("mailbox must follow CAL status check")),
            Err(StartFault::Hardware(WorkerFault::Core(CAL_FAULT)))
        );
        assert_eq!(restore(&mut io, 0), Ok(()));
    }

    #[test]
    fn reset_failure_never_remasks_gate_and_gate_failure_can_retry() {
        let mut io = Model::playback(CAL);
        ungate(&mut io, CAL).unwrap();
        release(&mut io).unwrap();
        io.ignored = Some((RESET, CAL_MASK | CAL));
        assert_eq!(restore(&mut io, CAL), Err(RetireError::Reset(1 << 7)));
        assert_eq!(io.registers[&GATE] & CAL, 0);
        io.ignored = Some((GATE, CAL_MASK | CAL));
        assert_eq!(restore(&mut io, CAL), Err(RetireError::Gate(1 << 14)));
        assert_ne!(io.registers[&RESET] & CAL, 0);
        io.ignored = None;
        assert_eq!(restore(&mut io, CAL), Ok(()));
    }
}
