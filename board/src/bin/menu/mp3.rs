//! Admit an MPEG stream before arming native playback. Legacy profiles
//! decode through the foreground PCM FIFO.
#[cfg(feature = "audio-engine")]
use super::{FileCursor, Volume};
#[cfg(feature = "audio-engine")]
use echolab_board::decode_core::{
    Fault,
    hardware::CompressedPlan,
    mp3::{HeaderProbe, OutputPolicy},
};
#[cfg(feature = "audio-engine")]
use echolab_board::fat::FileStep;
#[cfg(feature = "audio-engine")]
use echolab_board::mp3::audio_start;

#[cfg(feature = "audio-engine")]
pub(super) struct Admission {
    probe: HeaderProbe,
    offset: u32,
}

#[cfg(feature = "audio-engine")]
impl Admission {
    pub(super) fn new(prefix: &[u8], size: u32) -> Option<Self> {
        let offset = audio_start(prefix, size)?;
        Some(Self {
            probe: HeaderProbe::new(offset, size),
            offset,
        })
    }

    pub(super) fn poll(
        &mut self,
        volume: &mut Volume,
        file: &mut FileCursor,
    ) -> Result<Option<CompressedPlan>, ()> {
        let Some(rate) = self
            .probe
            .poll(
                |offset, dst| match volume.poll_file(file, offset.into(), dst) {
                    Ok(FileStep::Read(0)) => Err(Fault::Decode),
                    Ok(FileStep::Read(count)) => Ok(count),
                    Ok(FileStep::Pending) => Ok(0),
                    Err(_) => Err(Fault::Source),
                },
            )
            .map_err(|_| ())?
        else {
            return Ok(None);
        };
        let policy = match rate {
            44_100 | 48_000 => OutputPolicy::Native,
            _ => OutputPolicy::Convert48k,
        };
        CompressedPlan::mp3(self.offset, file.byte_len() as u32, rate, policy)
            .map(Some)
            .map_err(|_| ())
    }
}

#[cfg(not(feature = "audio-engine"))]
use super::{__flac_fat, __flac_frame, CAP, FlacArena, Shared, Volume, ticks};
#[cfg(not(feature = "audio-engine"))]
use echolab_board::{
    fat::{FatLinkCache, FileCursor, FileStep},
    mp3::{Decoder, Invalid, Workspace},
};

#[cfg(all(feature = "live-native-full", not(feature = "audio-engine")))]
const FRAME_STEPS: usize = 12;
#[cfg(all(not(feature = "live-native-full"), not(feature = "audio-engine")))]
const FRAME_STEPS: usize = 1;

#[cfg(not(feature = "audio-engine"))]
const _: () = assert!(size_of::<Workspace>() <= 37 * 1024 && align_of::<Workspace>() <= 32);

#[cfg(not(feature = "audio-engine"))]
#[inline(never)]
pub(super) fn fill(
    arena: &mut FlacArena,
    volume: &mut Volume,
    file: &mut FileCursor,
    decoder: &mut Decoder,
    pcm: Shared,
) -> Result<(), ()> {
    if !arena.poll()? {
        return Ok(());
    }
    // SAFETY: the arena initializes and verifies both distinct allocations.
    // The foreground player selects one codec per track.
    let work = unsafe { &mut *(&raw mut __flac_frame).cast::<Workspace>() };
    let fat = unsafe { &mut *(&raw mut __flac_fat).cast::<FatLinkCache>() };
    if pcm.borrow().capacity() == CAP {
        fat.clear();
        pcm.borrow_mut().enable_compressed();
    }
    pcm.borrow_mut().service_refill()?;
    if decoder.needs_frame() {
        let mut last_usb = ticks();
        let playing = pcm.borrow().active;
        let size = file.byte_len() as u32;
        // Batch bounded FAT and byte-copy steps to avoid a full menu visit
        // between small pieces of the same frame.
        for _ in 0..FRAME_STEPS {
            if !decoder.needs_frame() {
                break;
            }
            let mut read = false;
            decoder
                .step(
                    work,
                    size,
                    |offset, dst| {
                        read = true;
                        match volume
                            .poll_file_cached(file, u64::from(offset), dst, fat)
                            .map_err(|_| Invalid)?
                        {
                            FileStep::Pending => Ok(0),
                            FileStep::Read(n) => Ok(n),
                        }
                    },
                    if playing {
                        if cfg!(feature = "live-native-full") {
                            96 * 48
                        } else {
                            80 * 48
                        }
                    } else {
                        u32::MAX
                    },
                    || {
                        let mut p = pcm.borrow_mut();
                        p.pump();
                        let now = ticks();
                        if (last_usb.wrapping_sub(now) & 0xffffff) >= 300 * 48 {
                            p.usb.progress();
                            last_usb = now;
                        }
                    },
                )
                .map_err(|_| ())?;
            if FRAME_STEPS > 1 && read {
                let mut p = pcm.borrow_mut();
                p.service_refill()?;
                if p.usb.control_pending() {
                    return Ok(());
                }
            }
        }
    }
    let mut p = pcm.borrow_mut();
    p.service_refill()?;
    if decoder.needs_frame() {
        return Ok(());
    }
    // Publish one decoded block without returning to the outer scheduler
    // for every sector-sized group. Keep each write under a FIFO deadline.
    let mut last_usb = ticks();
    let slice = if cfg!(feature = "live-native-full") {
        384
    } else {
        192
    };
    for _ in 0..80 {
        let n = p.produce(slice, |dst| decoder.output(work, dst));
        if n == 0 || decoder.needs_frame() || decoder.finished() {
            break;
        }
        p.service_refill()?;
        let now = ticks();
        if p.active && (last_usb.wrapping_sub(now) & 0xffffff) >= 250 * 48 {
            p.usb.progress();
            last_usb = now;
        }
    }
    p.end = decoder.finished();
    Ok(())
}
