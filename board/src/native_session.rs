//! Checked lifecycle for a permanently isolated native PCM bench session.

use core::mem::ManuallyDrop;

use crate::{
    clocks::playback::{self, Boundary, Rate},
    codec::{native, receiver, shutdown},
    core_start::{self, Handoff},
    decode_core::{Client, Mailbox, Worker, flac::NativeFlac},
    flac::{StreamInfo, Workspace},
    i2s::dma,
    native_pipeline::{self, Profile},
    panel_bus,
};

/// Scheduler-facing operations of an armed native pipeline.
pub trait Transport {
    fn poll(&mut self) -> native_pipeline::Progress;
    fn poll_input<E>(&mut self, read: impl FnOnce(u32, &mut [u8]) -> Result<usize, E>) -> bool;
    /// Publish cancellation without touching hardware. Drop may call this.
    fn request_stop(&mut self);
    /// The outcome once DMA and TX are confirmed idle after a stop or fault.
    /// May be available while the worker mailbox is still nonterminal.
    fn halted_outcome(&self) -> Option<native_pipeline::Outcome>;
    fn retry_halt(&mut self);
}

impl<R: panel_bus::Registers, C: FnMut() -> u32> Transport
    for native_pipeline::Track<'_, '_, '_, R, C>
{
    fn poll(&mut self) -> native_pipeline::Progress {
        self.poll()
    }

    fn poll_input<E>(&mut self, read: impl FnOnce(u32, &mut [u8]) -> Result<usize, E>) -> bool {
        self.poll_input(read)
    }

    fn request_stop(&mut self) {
        self.request_stop();
    }

    fn halted_outcome(&self) -> Option<native_pipeline::Outcome> {
        self.halted_outcome()
    }

    fn retry_halt(&mut self) {
        self.retry_halt();
    }
}

/// Initialize the matching endpoints before handing the worker and decoder
/// to the board's qualified Core B launcher. Split only after the prior
/// worker and client have retired.
pub fn prepare_worker<'a>(
    mailbox: &'a mut Mailbox,
    workspace: &'a mut Workspace,
    info: StreamInfo,
    file_size: u32,
) -> (Client<'a>, Worker<'a>, NativeFlac<'a>) {
    let (client, worker) = mailbox.split(file_size);
    (client, worker, NativeFlac::new(info, file_size, workspace))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AttachError {
    Dma(dma::Error),
    Track(native_pipeline::Fault),
}

/// Attach and arm the pipeline at the selected native rate. Keep the worker
/// launch reserved and retire it independently if this returns an error.
///
/// # Safety
/// The caller must uphold DMA Playback::attach's exclusive MMIO, clock,
/// timebase, SYSRAM and lifetime requirements. Keep the output isolated.
#[allow(unsafe_code)]
pub unsafe fn attach_track<'m, 'io, 's, R: panel_bus::Registers, C: FnMut() -> u32>(
    profile: Profile,
    mut client: Client<'m>,
    io: &'io mut R,
    now_us: C,
    buffers: &'static mut dma::Buffers,
    staged: &'s mut native_pipeline::Staging,
) -> Result<native_pipeline::Track<'m, 'io, 's, R, C>, AttachError> {
    // SAFETY: the caller holds the Playback::attach hardware reservation.
    let playback = unsafe { dma::Playback::attach(io, now_us, profile.dma_rate(), buffers) }
        .inspect_err(|_| client.request_stop())
        .map_err(AttachError::Dma)?;
    native_pipeline::Track::new(client, playback, staged).map_err(AttachError::Track)
}

/// Board-specific ownership and physical qualification. Hold the reservation
/// from admission through complete cleanup. In particular keep the analog
/// output isolated, HP down and PCM manually muted throughout.
pub trait Board {
    type Error: Copy;
    type Codec: shutdown::Io<Error = Self::Error>;
    type Registers: panel_bus::Registers;
    type Track: Transport;
    /// Backend's read-back I²S route snapshot for the optional 192 MHz parent.
    /// Use core::convert::Infallible for a Loader-only backend.
    type BoostRestore;

    /// Check this boot path, format, PLL choice, resource reservations and
    /// measured service budgets before any session configuration writes.
    fn qualified(&mut self, profile: Profile, rate: Rate) -> bool;

    /// Fresh check while storage, the worker, audio and other clock clients
    /// are serialized. Audio stopped includes isolation and disconnected pads.
    fn boundary(&mut self) -> Boundary;

    fn verify_timing(&mut self, rate: Option<Rate>) -> bool;
    fn registers(&mut self) -> &mut Self::Registers;
    fn codec(&mut self) -> &mut Self::Codec;

    /// This is checked before changing the PLL.
    fn supports_boost(&self) -> bool {
        false
    }

    /// Verify the boosted parent and preserve the 48 MHz fractional input.
    /// A backend can use `Format::configure_i2s_for_rate` with
    /// `Rate::Playback` to capture and verify the route. On failure after
    /// any write verify rollback or return ClockError::Restore.
    fn configure_boosted_i2s(
        &mut self,
        _profile: Profile,
    ) -> Result<Self::BoostRestore, native::ClockError> {
        Err(native::ClockError::ParentClock)
    }

    /// Restore the boosted route snapshot with the transport stopped and the
    /// PLL still in playback mode. Preserve the snapshot on failure for retry.
    fn restore_boosted_i2s(
        &mut self,
        _restore: &Self::BoostRestore,
    ) -> Result<(), native::ClockError> {
        Err(native::ClockError::Restore)
    }

    /// Prepare the verified crystal and direct clock path and leave the
    /// receiver at power byte 0xf6 with PCM mute asserted and pads disconnected.
    fn prepare_codec(&mut self) -> Result<(), Self::Error>;

    /// Bind one file to the matching decoder and DMA profile. Reserve Core B
    /// SRAM, launch the worker with the corresponding mailbox, and attach and
    /// arm the pipeline while output stays isolated. On error the board
    /// retains responsibility for any partial launch, pad or DMA ownership.
    fn arm_track(
        &mut self,
        profile: Profile,
        info: StreamInfo,
        file_size: u32,
    ) -> Result<Self::Track, Self::Error>;

    /// Advance retirement by one bounded step. After a track has halted,
    /// DMA and TX are already idle, even if the worker never acknowledged
    /// Stop. For partial launch failures, establish transport idle first.
    ///
    /// Use a bounded grace period if waiting for the worker, then use a
    /// qualified park/reset path independent of its mailbox. Return true
    /// only after DMA and TX are idle, pads are disconnected and worker
    /// access to its arena and stack has been revoked. Return false while
    /// the deadline is still pending, or an error if retirement cannot be
    /// confirmed by the deadline. Preserve the reservation on false/error.
    fn retire_track(&mut self) -> Result<bool, Self::Error>;

    /// Recover a possibly partially prepared receiver, with TX already stopped.
    /// Confirm isolation, hardware mute and HP/ASP down before returning
    /// success. The isolated session keeps HP/ASP powered down during TX.
    fn recover_codec(&mut self) -> Result<(), Self::Error>;

    /// Latch the reservation out of use after a dropped incomplete session.
    /// Make the latch visible to any other owner that could reuse the
    /// hardware or memory. Preserve isolation without MMIO. The session
    /// skips the quarantined resources' destructors.
    fn quarantine(&mut self);
}

#[derive(Debug, Eq, PartialEq)]
pub enum StartError<E> {
    Busy,
    Format,
    Unqualified,
    Boundary,
    CoreHandoff(core_start::Refusal),
    Clock(playback::Error),
    I2s(native::ClockError),
    PrepareCodec(E),
    Codec(receiver::Error<E>),
    Arm(E),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Track(native_pipeline::Outcome),
    Startup,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CleanupError<E> {
    RetireTrack(E),
    RecoverCodec(E),
    Boundary,
    I2s(native::ClockError),
    Clock(playback::Error),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Progress<E> {
    Idle,
    Track(native_pipeline::Progress),
    Cleaning(Outcome),
    CleanupFault(Outcome, CleanupError<E>),
    Complete(Outcome),
}

enum RouteRestore<R> {
    Loader(native::ClockRestore),
    Boost(R),
}

struct Reservation<B: Board, R: playback::Registers> {
    board: B,
    clocks: playback::Controller<R>,
    track: Option<B::Track>,
    restore: Option<RouteRestore<B::BoostRestore>>,
}

/// Owns the lifecycle. Retain it and service cleanup after every admitted
/// start, including failed starts. Drop quarantines incomplete reservations
/// without running hardware cleanup.
#[must_use]
pub struct Session<B: Board, R: playback::Registers> {
    reservation: Option<Reservation<B, R>>,
    retire: bool,
    recover: bool,
    route_lost: bool,
    progress: Progress<B::Error>,
}

impl<B: Board, R: playback::Registers> Session<B, R> {
    pub fn new(board: B, clocks: playback::Controller<R>) -> Self {
        Self {
            reservation: Some(Reservation {
                board,
                clocks,
                track: None,
                restore: None,
            }),
            retire: false,
            recover: false,
            route_lost: false,
            progress: Progress::Idle,
        }
    }

    pub fn progress(&self) -> Progress<B::Error> {
        self.progress
    }

    pub fn start(
        &mut self,
        info: StreamInfo,
        file_size: u32,
        rate: Rate,
    ) -> Result<(), StartError<B::Error>> {
        if !matches!(self.progress, Progress::Idle | Progress::Complete(_)) {
            return Err(StartError::Busy);
        }
        let profile = Profile::from_stream(info).ok_or(StartError::Format)?;
        if file_size < 42 {
            return Err(StartError::Format);
        }
        let reservation = self.reservation.as_mut().unwrap();
        if (rate == Rate::Playback && !reservation.board.supports_boost())
            || !reservation.board.qualified(profile, rate)
        {
            return Err(StartError::Unqualified);
        }
        let boundary = reservation.board.boundary();
        if !ready(boundary) {
            return Err(StartError::Boundary);
        }
        Handoff::capture(&mut CoreRegisters(reservation.board.registers()))
            .validate()
            .map_err(StartError::CoreHandoff)?;
        self.progress = Progress::Cleaning(Outcome::Startup);
        self.configure(profile, info, file_size, rate, boundary)?;
        self.progress = Progress::Track(native_pipeline::Progress::Priming);
        Ok(())
    }

    fn configure(
        &mut self,
        profile: Profile,
        info: StreamInfo,
        file_size: u32,
        rate: Rate,
        boundary: Boundary,
    ) -> Result<(), StartError<B::Error>> {
        let reservation = self.reservation.as_mut().unwrap();
        if reservation.clocks.confirmed() != Some(Rate::Idle) {
            return Err(StartError::Clock(playback::Error::Unknown));
        }
        reservation
            .clocks
            .set_rate(rate, boundary, |rate| reservation.board.verify_timing(rate))
            .map_err(StartError::Clock)?;
        let route = match rate {
            Rate::Idle => profile
                .format()
                .configure_i2s(reservation.board.registers())
                .map(RouteRestore::Loader),
            Rate::Playback => reservation
                .board
                .configure_boosted_i2s(profile)
                .map(RouteRestore::Boost),
        };
        match route {
            Ok(restore) => reservation.restore = Some(restore),
            Err(error) => {
                self.route_lost = error == native::ClockError::Restore;
                return Err(StartError::I2s(error));
            }
        }

        self.recover = true;
        reservation
            .board
            .prepare_codec()
            .map_err(StartError::PrepareCodec)?;
        profile
            .format()
            .configure_codec(reservation.board.codec())
            .map_err(StartError::Codec)?;

        self.retire = true;
        reservation.track = Some(
            reservation
                .board
                .arm_track(profile, info, file_size)
                .map_err(StartError::Arm)?,
        );
        Ok(())
    }

    /// Service bounded transport work. Schedule file I/O separately.
    pub fn poll(&mut self) -> Progress<B::Error> {
        let reservation = self.reservation.as_mut().unwrap();
        if let Some(track) = &mut reservation.track {
            let progress = track.poll();
            let outcome = match progress {
                native_pipeline::Progress::Complete(outcome) => Some(outcome),
                native_pipeline::Progress::Stopping => track.halted_outcome(),
                _ => None,
            };
            self.progress = if let Some(outcome) = outcome {
                reservation.track = None;
                Progress::Cleaning(Outcome::Track(outcome))
            } else {
                Progress::Track(progress)
            };
            return self.progress;
        }
        if let Progress::Cleaning(outcome) = self.progress {
            self.progress = match self.cleanup() {
                Ok(true) => Progress::Complete(outcome),
                Ok(false) => self.progress,
                Err(error) => Progress::CleanupFault(outcome, error),
            };
        }
        self.progress
    }

    pub fn poll_input<E>(&mut self, read: impl FnOnce(u32, &mut [u8]) -> Result<usize, E>) -> bool {
        self.reservation
            .as_mut()
            .unwrap()
            .track
            .as_mut()
            .is_some_and(|track| track.poll_input(read))
    }

    pub fn request_stop(&mut self) {
        if let Some(track) = &mut self.reservation.as_mut().unwrap().track {
            track.request_stop();
        }
    }

    /// Retry a failed DMA halt or a verified-safe cleanup checkpoint. An
    /// unknown clock or lost route snapshot stays blocked pending board recovery.
    pub fn retry_cleanup(&mut self) {
        if let Some(track) = &mut self.reservation.as_mut().unwrap().track {
            track.retry_halt();
        } else if let Progress::CleanupFault(outcome, _) = self.progress {
            self.progress = Progress::Cleaning(outcome);
        }
    }

    fn cleanup(&mut self) -> Result<bool, CleanupError<B::Error>> {
        let reservation = self.reservation.as_mut().unwrap();
        if self.retire {
            if !reservation
                .board
                .retire_track()
                .map_err(CleanupError::RetireTrack)?
            {
                return Ok(false);
            }
            self.retire = false;
        }
        if self.recover {
            reservation
                .board
                .recover_codec()
                .map_err(CleanupError::RecoverCodec)?;
            self.recover = false;
        }
        if self.route_lost {
            return Err(CleanupError::I2s(native::ClockError::Restore));
        }
        let boundary = reservation.board.boundary();
        if !ready(boundary) {
            return Err(CleanupError::Boundary);
        }
        if let Some(restore) = &reservation.restore {
            let rate = reservation
                .clocks
                .confirmed()
                .ok_or(CleanupError::Clock(playback::Error::Unknown))?;
            reservation
                .clocks
                .set_rate(rate, boundary, |_| true)
                .map_err(CleanupError::Clock)?;
            match restore {
                RouteRestore::Loader(restore) => restore.restore(reservation.board.registers()),
                RouteRestore::Boost(restore) => reservation.board.restore_boosted_i2s(restore),
            }
            .map_err(CleanupError::I2s)?;
            reservation.restore = None;
        }
        reservation
            .clocks
            .set_rate(Rate::Idle, boundary, |rate| {
                reservation.board.verify_timing(rate)
            })
            .map_err(CleanupError::Clock)?;
        Ok(true)
    }
}

impl<B: Board, R: playback::Registers> Drop for Session<B, R> {
    fn drop(&mut self) {
        if !matches!(self.progress, Progress::Idle | Progress::Complete(_)) {
            // Track, board and clock backend destructors may touch hardware.
            // Disarm them before quarantine, including if the latch unwinds.
            let mut reservation = ManuallyDrop::new(self.reservation.take().unwrap());
            if let Some(track) = &mut reservation.track {
                track.request_stop();
            }
            reservation.board.quarantine();
        }
    }
}

fn ready(boundary: Boundary) -> bool {
    boundary.audio_stopped
        && boundary.storage_idle
        && boundary.worker_parked
        && boundary.other_clients_ready
}

struct CoreRegisters<'a, R>(&'a mut R);

impl<R: panel_bus::Registers> core_start::ReadRegisters for CoreRegisters<'_, R> {
    fn read_register(&mut self, address: u32) -> u32 {
        self.0.read(address)
    }
}
