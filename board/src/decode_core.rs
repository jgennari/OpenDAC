//! Core A owns file I/O and audio transport. Core B owns the decoder and its
//! scratch. This polled shared-RAM mailbox transfers bytes and validated PCM.

#[cfg(all(
    target_arch = "arm",
    target_os = "none",
    feature = "audio-engine-output-irq"
))]
use core::sync::atomic::AtomicU32;

use core::{
    cell::UnsafeCell,
    sync::atomic::{AtomicBool, AtomicU8, Ordering},
};

pub mod boot;
#[cfg(any(feature = "player", not(target_arch = "arm")))]
pub mod flac;
#[cfg(any(test, all(target_arch = "arm", target_os = "none", feature = "player")))]
pub mod hardware;
#[cfg(feature = "player")]
pub mod mp3;
#[cfg(feature = "audio-engine-output-irq")]
pub mod peq;
#[cfg(all(
    feature = "audio-engine-output-irq",
    any(test, all(target_arch = "arm", not(feature = "split-player")))
))]
mod wav;

/// Signed stereo PCM, left-justified in each channel.
pub type Stereo = [i32; 2];
pub const INPUT_BYTES: usize = 1024;
pub const PCM_FRAMES: usize = 128;
const PCM_SLOTS: usize = 2;

const INPUT_FREE: u8 = 0;
const INPUT_REQUEST: u8 = 1;
const INPUT_READY: u8 = 2;
const INPUT_FAULT: u8 = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fault {
    Source,
    Decode,
    Protocol,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DecodePoll {
    Pending,
    Pcm(usize),
    End,
}

pub trait Decoder {
    /// Do a bounded amount of work. Reads can return zero while pending.
    /// Retry a pending read with the same offset and length before advancing
    /// to other input. Publish only validated stereo PCM at the selected output rate.
    fn poll(
        &mut self,
        read: impl FnMut(u32, &mut [u8]) -> Result<usize, Fault>,
        pcm: &mut [Stereo],
    ) -> Result<DecodePoll, Fault>;

    /// Whether subsequent reads consume consecutive file bytes through EOF.
    fn sequential_input(&self) -> bool {
        false
    }

    /// Called after producing PCM. Burst decoders report true only when
    /// their decoded frame is drained, so timing windows end at the same
    /// point in the decode cycle.
    #[cfg(all(
        feature = "audio-engine-output-irq",
        any(test, all(target_arch = "arm", not(feature = "split-player")))
    ))]
    fn at_pcm_boundary(&self) -> bool {
        true
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Status {
    Starting,
    Running,
    End,
    Stopped,
    SourceFault,
    DecodeFault,
    ProtocolFault,
}

impl Status {
    /// The worker has published its final status and released the mailbox.
    pub fn is_terminal(self) -> bool {
        !matches!(self, Self::Starting | Self::Running)
    }
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
struct ReadRequest {
    offset: u32,
    len: usize,
}

struct Input {
    request: ReadRequest,
    bytes: [u8; INPUT_BYTES],
    len: usize,
}

struct Pcm {
    samples: [Stereo; PCM_FRAMES],
    len: usize,
}

struct PcmSlot {
    ready: AtomicBool,
    data: UnsafeCell<Pcm>,
}

impl PcmSlot {
    const fn new() -> Self {
        Self {
            ready: AtomicBool::new(false),
            data: UnsafeCell::new(Pcm {
                samples: [[0; 2]; PCM_FRAMES],
                len: 0,
            }),
        }
    }
}

/// Shared storage for one track at a time. Place in normal, coherent SRAM
/// accessible by both processors at the same address and fully initialize it
/// before releasing Core B. The Rust atomics assume this memory contract.
#[repr(align(32))]
pub struct Mailbox {
    stop: AtomicBool,
    status: AtomicU8,
    input_state: AtomicU8,
    #[cfg(all(
        target_arch = "arm",
        target_os = "none",
        feature = "audio-engine-output-irq"
    ))]
    peak_decode_ticks: AtomicU32,
    input: UnsafeCell<Input>,
    pcm: [PcmSlot; PCM_SLOTS],
}

// SAFETY: split creates one non-cloneable endpoint per role. Each endpoint
// requires exclusive access to operate. Release/acquire hands input storage
// back and forth and prevents PCM writes while the client is reading.
#[allow(unsafe_code)]
unsafe impl Sync for Mailbox {}

// Virtual Nano's linked_core_b_serves_requests_and_publishes_pcm acts as
// the other endpoint of the target mailbox. Catch layout drift at build time.
#[cfg(all(
    target_arch = "arm",
    target_os = "none",
    feature = "audio-engine-output-irq"
))]
const _: () = {
    use core::mem::offset_of;
    assert!(offset_of!(Mailbox, pcm) == 0);
    assert!(size_of::<PcmSlot>() == 0x408);
    assert!(offset_of!(PcmSlot, ready) == 0x404);
    assert!(offset_of!(Pcm, len) == 0x400);
    assert!(offset_of!(Mailbox, input) == 0x814);
    assert!(offset_of!(Input, bytes) == 0);
    assert!(offset_of!(Input, request) == 1024);
    assert!(offset_of!(Input, len) == 1032);
    assert!(offset_of!(Mailbox, stop) == 0xc20);
    assert!(offset_of!(Mailbox, status) == 0xc21);
    assert!(offset_of!(Mailbox, input_state) == 0xc22);
};

impl Mailbox {
    pub const fn new() -> Self {
        Self {
            stop: AtomicBool::new(false),
            status: AtomicU8::new(Status::Starting as u8),
            input_state: AtomicU8::new(INPUT_FREE),
            #[cfg(all(
                target_arch = "arm",
                target_os = "none",
                feature = "audio-engine-output-irq"
            ))]
            peak_decode_ticks: AtomicU32::new(0),
            input: UnsafeCell::new(Input {
                request: ReadRequest { offset: 0, len: 0 },
                bytes: [0; INPUT_BYTES],
                len: 0,
            }),
            pcm: [const { PcmSlot::new() }; PCM_SLOTS],
        }
    }

    /// Begin a fresh track after both prior endpoint owners have retired.
    pub fn split(&mut self, size: u32) -> (Client<'_>, Worker<'_>) {
        *self.stop.get_mut() = false;
        *self.status.get_mut() = Status::Starting as u8;
        *self.input_state.get_mut() = INPUT_FREE;
        #[cfg(all(
            target_arch = "arm",
            target_os = "none",
            feature = "audio-engine-output-irq"
        ))]
        {
            *self.peak_decode_ticks.get_mut() = 0;
        }
        for slot in &mut self.pcm {
            *slot.ready.get_mut() = false;
        }
        (
            Client {
                shared: self,
                next_pcm: 0,
                #[cfg(feature = "audio-engine-output-irq")]
                peq: None,
            },
            Worker {
                shared: self,
                size,
                next_pcm: 0,
                pending: None,
                terminal: None,
            },
        )
    }

    fn status(&self) -> Status {
        match self.status.load(Ordering::Acquire) {
            n if n == Status::Starting as u8 => Status::Starting,
            n if n == Status::Running as u8 => Status::Running,
            n if n == Status::End as u8 => Status::End,
            n if n == Status::Stopped as u8 => Status::Stopped,
            n if n == Status::SourceFault as u8 => Status::SourceFault,
            n if n == Status::DecodeFault as u8 => Status::DecodeFault,
            _ => Status::ProtocolFault,
        }
    }
}

impl Default for Mailbox {
    fn default() -> Self {
        Self::new()
    }
}

pub struct Client<'a> {
    shared: &'a Mailbox,
    next_pcm: usize,
    #[cfg(feature = "audio-engine-output-irq")]
    peq: Option<&'a peq::Control>,
}

impl Client<'_> {
    pub fn status(&self) -> Status {
        self.shared.status()
    }

    /// Stop consumes no more input or PCM once acknowledged. Keep the arena
    /// and worker stack reserved until the worker has separately retired.
    pub fn request_stop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
    }

    /// Service at most one read request on Core A. A zero-length result leaves
    /// the request outstanding for the next FAT/SD poll. An error or oversized
    /// count terminates the decoder on its next poll.
    #[allow(unsafe_code)]
    pub fn poll_input<E>(&mut self, read: impl FnOnce(u32, &mut [u8]) -> Result<usize, E>) -> bool {
        if self.shared.stop.load(Ordering::Relaxed)
            || self.status().is_terminal()
            || self.shared.input_state.load(Ordering::Acquire) != INPUT_REQUEST
        {
            return false;
        }
        // SAFETY: REQUEST transfers the input to this endpoint. While it
        // stays REQUEST, Core B will neither access nor overwrite the data.
        let input = unsafe { &mut *self.shared.input.get() };
        let request = input.request;
        let next = match read(request.offset, &mut input.bytes[..request.len]) {
            Ok(0) => return false,
            Ok(len) if len <= request.len => {
                input.len = len;
                INPUT_READY
            }
            _ => INPUT_FAULT,
        };
        self.shared.input_state.store(next, Ordering::Release);
        true
    }

    #[cfg(feature = "audio-engine-output-irq")]
    pub fn submit_peq(&mut self, request: &peq::PeqRequest) -> bool {
        self.peq.is_some_and(|control| control.submit(request))
    }

    /// Publish actual PCM retired by DMA. Mark startup, pause and drain
    /// inactive. The caller enables accounting after priming the reserve.
    #[cfg(feature = "audio-engine-output-irq")]
    pub fn set_peq_playback(&mut self, retired: u32, active: bool, queued: u32) {
        if let Some(control) = self.peq {
            control.set_playback(retired, active, queued);
        }
    }

    #[cfg(feature = "audio-engine-output-irq")]
    pub fn poll_pcm_peq(&mut self, accept: impl FnOnce(&[Stereo], peq::PcmInfo) -> bool) -> bool {
        let control = self.peq;
        self.poll_pcm_slot(|slot, pcm| {
            // SAFETY: poll_pcm_slot acquired the corresponding PCM ready flag.
            #[expect(unsafe_code)]
            let info = control.map_or_else(peq::PcmInfo::default, |control| unsafe {
                control.info(slot)
            });
            accept(pcm, info)
        })
    }

    /// Borrow the oldest ready PCM block for one callback. Return true from
    /// the callback to release it, or false to leave it queued. Copy to a
    /// separate transport-owned block before releasing it to the decoder.
    pub fn poll_pcm(&mut self, accept: impl FnOnce(&[Stereo]) -> bool) -> bool {
        self.poll_pcm_slot(|_, pcm| accept(pcm))
    }

    #[allow(unsafe_code)]
    fn poll_pcm_slot(&mut self, accept: impl FnOnce(usize, &[Stereo]) -> bool) -> bool {
        if self.shared.stop.load(Ordering::Relaxed) {
            return false;
        }
        let slot = &self.shared.pcm[self.next_pcm];
        if !slot.ready.load(Ordering::Acquire) {
            return false;
        }
        // SAFETY: only this consumer releases a ready slot, after the borrow
        // ends. The producer acquires that release before writing again.
        let data = unsafe { &*slot.data.get() };
        if !accept(self.next_pcm, &data.samples[..data.len]) {
            return false;
        }
        slot.ready.store(false, Ordering::Release);
        self.next_pcm = (self.next_pcm + 1) % PCM_SLOTS;
        true
    }
}

#[derive(Clone, Copy)]
struct PendingRead {
    offset: u32,
    // Zero while CAL can still make progress on buffered data.
    demand: u16,
    consumed: u16,
}

#[cfg(all(target_arch = "arm", target_os = "none"))]
const _: () = {
    // Keep the split-player Context footprint and alignment.
    assert!(size_of::<Option<PendingRead>>() == size_of::<Option<ReadRequest>>());
    assert!(align_of::<Option<PendingRead>>() == align_of::<Option<ReadRequest>>());
};

pub struct Worker<'a> {
    shared: &'a Mailbox,
    size: u32,
    next_pcm: usize,
    pending: Option<PendingRead>,
    terminal: Option<Status>,
}

impl Worker<'_> {
    /// Run one bounded worker poll. Stop is checked even with a full PCM ring
    /// or an outstanding input request. Terminal publication is the worker's
    /// last mailbox access, and EOF may still have queued PCM to drain.
    pub fn poll(&mut self, decoder: &mut impl Decoder) -> Status {
        self.poll_inner(decoder, true, |_, _, _| Ok(()))
    }

    #[cfg(all(
        feature = "audio-engine-output-irq",
        any(test, all(target_arch = "arm", not(feature = "split-player")))
    ))]
    fn poll_peq(
        &mut self,
        decoder: &mut impl Decoder,
        control: &peq::Control,
        renderer: &mut peq::Renderer,
        local: bool,
        ticks: impl Fn() -> u32,
    ) -> Status {
        self.poll_inner(
            decoder,
            !local || renderer.can_decode(control),
            |decoder, slot, pcm| {
                if !local {
                    return Ok(());
                }
                let info = renderer.process(control, pcm, ticks)?;
                renderer.account_pcm(control, pcm.len(), || decoder.at_pcm_boundary());
                // SAFETY: poll_inner owns the free slot through publication.
                #[expect(unsafe_code)]
                unsafe {
                    control.publish(slot, info)
                };
                Ok(())
            },
        )
    }

    #[allow(unsafe_code)]
    fn poll_inner<D: Decoder>(
        &mut self,
        decoder: &mut D,
        enabled: bool,
        process: impl FnOnce(&D, usize, &mut [Stereo]) -> Result<(), Fault>,
    ) -> Status {
        if let Some(status) = self.terminal {
            return status;
        }
        if self.shared.stop.load(Ordering::Acquire) {
            return self.finish(Status::Stopped);
        }
        if self.shared.status() == Status::Starting {
            self.shared
                .status
                .store(Status::Running as u8, Ordering::Release);
        }
        if !enabled {
            return Status::Running;
        }
        match self.shared.input_state.load(Ordering::Acquire) {
            INPUT_REQUEST if self.pending.is_some_and(|pending| pending.demand != 0) => {
                return Status::Running;
            }
            INPUT_FAULT => {
                return self.finish(Status::SourceFault);
            }
            _ => {}
        }

        let slot = &self.shared.pcm[self.next_pcm];
        if slot.ready.load(Ordering::Acquire) {
            return Status::Running;
        }
        // SAFETY: this producer owns a free slot until it publishes it. The
        // client cannot access free slots, even while an input read is pending.
        let data = unsafe { &mut *slot.data.get() };
        #[cfg(all(
            target_arch = "arm",
            target_os = "none",
            feature = "audio-engine-output-irq"
        ))]
        let start = hardware::decode_ticks();
        let sequential = decoder.sequential_input();
        let result = decoder.poll(
            |offset, dst| self.read(offset, dst, sequential),
            &mut data.samples,
        );
        #[cfg(all(
            target_arch = "arm",
            target_os = "none",
            feature = "audio-engine-output-irq"
        ))]
        {
            // Zero marks an unsampled worker. CAL alone updates the peak.
            let sample = (start.wrapping_sub(hardware::decode_ticks()) & 0xff_ffff) + 1;
            let peak = &self.shared.peak_decode_ticks;
            if sample > peak.load(Ordering::Relaxed) {
                peak.store(sample, Ordering::Relaxed);
            }
        }
        match result {
            Ok(DecodePoll::Pending) => {}
            Ok(DecodePoll::Pcm(len)) if (1..=PCM_FRAMES).contains(&len) => {
                if process(decoder, self.next_pcm, &mut data.samples[..len]).is_err() {
                    return self.finish(Status::ProtocolFault);
                }
                data.len = len;
                slot.ready.store(true, Ordering::Release);
                self.next_pcm = (self.next_pcm + 1) % PCM_SLOTS;
            }
            result => {
                let status = match result {
                    Ok(DecodePoll::End) if self.pending.is_none() => Status::End,
                    Err(Fault::Source) => Status::SourceFault,
                    Err(Fault::Decode) => Status::DecodeFault,
                    _ => Status::ProtocolFault,
                };
                return self.finish(status);
            }
        }
        Status::Running
    }

    fn finish(&mut self, status: Status) -> Status {
        self.terminal = Some(status);
        self.shared.status.store(status as u8, Ordering::Release);
        status
    }

    #[allow(unsafe_code)]
    fn request(&mut self, offset: u32, len: usize, demand: u16) {
        // SAFETY: CAL owns the slot after acquiring READY or when no
        // request is outstanding. The release hands it to Core A.
        unsafe { (*self.shared.input.get()).request = ReadRequest { offset, len } };
        self.pending = Some(PendingRead {
            offset,
            demand,
            consumed: 0,
        });
        self.shared
            .input_state
            .store(INPUT_REQUEST, Ordering::Release);
    }

    #[allow(unsafe_code)]
    fn read(&mut self, offset: u32, dst: &mut [u8], sequential: bool) -> Result<usize, Fault> {
        if dst.is_empty() {
            return Ok(0);
        }
        let available = INPUT_BYTES.min(self.size.saturating_sub(offset) as usize);
        let len = dst.len().min(available);
        if len == 0 {
            return Err(Fault::Source);
        }
        let Some(mut pending) = self.pending else {
            self.request(offset, if sequential { available } else { len }, len as u16);
            return Ok(0);
        };
        if offset != pending.offset + u32::from(pending.consumed)
            || (pending.demand != 0 && len != usize::from(pending.demand))
        {
            return Err(Fault::Protocol);
        }
        match self.shared.input_state.load(Ordering::Acquire) {
            INPUT_REQUEST => {
                // An actual fill now depends on the speculative request.
                pending.demand = len as u16;
                self.pending = Some(pending);
                Ok(0)
            }
            INPUT_FAULT => Err(Fault::Source),
            INPUT_READY => {
                // SAFETY: READY hands ownership back to CAL. Core A only
                // accesses input storage again after the next REQUEST.
                let input = unsafe { &*self.shared.input.get() };
                let bytes = &input.bytes[usize::from(pending.consumed)..input.len];
                let count = len.min(bytes.len());
                dst[..count].copy_from_slice(&bytes[..count]);
                if count < bytes.len() {
                    pending.consumed += count as u16;
                    pending.demand = 0;
                    self.pending = Some(pending);
                } else {
                    let next = offset + count as u32;
                    if sequential && next < self.size {
                        let len = INPUT_BYTES.min((self.size - next) as usize);
                        self.request(next, len, 0);
                    } else {
                        self.pending = None;
                        self.shared.input_state.store(INPUT_FREE, Ordering::Relaxed);
                    }
                }
                Ok(count)
            }
            _ => Err(Fault::Protocol),
        }
    }
}

#[cfg(test)]
mod tests;
