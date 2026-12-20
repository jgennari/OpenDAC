//! Admit an MPEG stream before arming native playback. Legacy profiles
//! decode through the foreground PCM FIFO.
#[cfg(feature = "audio-engine")]
use super::{FileCursor, Volume};
#[cfg(feature = "audio-engine")]
use echolab_board::decode_core::{hardware::CompressedPlan, mp3::OutputPolicy};
#[cfg(feature = "audio-engine")]
use echolab_board::fat::FileStep;
#[cfg(feature = "audio-engine")]
use echolab_board::mp3::{DURATION_PREFIX, audio_start, playback_duration};

#[cfg(feature = "audio-engine")]
pub(super) struct Admission {
    filled: usize,
    offset: u32,
}

#[cfg(feature = "audio-engine")]
impl Admission {
    pub(super) fn new(prefix: &[u8], size: u32) -> Option<Self> {
        let offset = audio_start(prefix, size)?;
        Some(Self { filled: 0, offset })
    }

    pub(super) fn poll(
        &mut self,
        volume: &mut Volume,
        file: &mut FileCursor,
        stage: &mut [u8; 512],
    ) -> Result<Option<(CompressedPlan, u32)>, ()> {
        let size = file.byte_len() as u32;
        let left = size - self.offset;
        let want = (left as usize).min(DURATION_PREFIX);
        let n = match volume
            .poll_file(
                file,
                u64::from(self.offset) + self.filled as u64,
                &mut stage[self.filled..want],
            )
            .map_err(|_| ())?
        {
            FileStep::Pending => return Ok(None),
            FileStep::Read(0) => return Err(()),
            FileStep::Read(n) => n,
        };
        self.filled += n;
        if self.filled < want {
            return Ok(None);
        }
        let (rate, frames) = playback_duration(&stage[..want], left).ok_or(())?;
        let policy = match rate {
            44_100 | 48_000 => OutputPolicy::Native,
            _ => OutputPolicy::Convert48k,
        };
        let plan = CompressedPlan::mp3(self.offset, size, rate, policy).map_err(|_| ())?;
        Ok(Some((plan, frames)))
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
