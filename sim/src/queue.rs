//! macOS AudioToolbox binding, scoped to interleaved stereo PCM.
//! ABI from AudioQueue.h and CoreAudioTypes.h in the macOS SDK.
use crate::stream::{Block, FRAMES, Stream};
use echolab::{SAMPLE_RATE, signal::Signal};
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI32, AtomicPtr, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

type Queue = *mut c_void;
#[repr(C)]
struct Format {
    sample_rate: f64,
    format: u32,
    flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels: u32,
    bits: u32,
    reserved: u32,
}

// Only access the prefix of the system-owned AudioQueueBuffer.
#[repr(C)]
struct Buffer {
    capacity: u32,
    data: *mut Block,
    size: u32,
}

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioQueueNewOutput(
        format: *const Format,
        callback: unsafe extern "C" fn(*mut c_void, Queue, *mut Buffer),
        user: *mut c_void,
        run_loop: *const c_void,
        mode: *const c_void,
        flags: u32,
        queue: *mut Queue,
    ) -> i32;
    fn AudioQueueAllocateBuffer(queue: Queue, size: u32, buffer: *mut *mut Buffer) -> i32;
    fn AudioQueueEnqueueBuffer(
        queue: Queue,
        buffer: *mut Buffer,
        packets: u32,
        descriptions: *const c_void,
    ) -> i32;
    fn AudioQueueStart(queue: Queue, time: *const c_void) -> i32;
    fn AudioQueueStop(queue: Queue, immediate: u8) -> i32;
    fn AudioQueueGetProperty(queue: Queue, id: u32, value: *mut u32, size: *mut u32) -> i32;
    fn AudioQueueDispose(queue: Queue, immediate: u8) -> i32;
}

const BYTES: u32 = size_of::<Block>() as u32;

struct Context {
    stream: AtomicPtr<Stream>,
    hz: AtomicU32,
    stop: AtomicBool,
    draining: AtomicBool,
    error: AtomicI32,
}

impl Context {
    fn new(stream: Stream) -> Self {
        Self {
            hz: AtomicU32::new(stream.frequency()),
            stream: AtomicPtr::new(Box::into_raw(Box::new(stream))),
            stop: AtomicBool::new(false),
            draining: AtomicBool::new(false),
            error: AtomicI32::new(0),
        }
    }

    fn render(&self, block: &mut Block) -> Option<bool> {
        if self.draining.load(Ordering::Acquire) || self.error.load(Ordering::Relaxed) != 0 {
            return None;
        }
        // Take exclusive access without waiting, even on unexpected reentry.
        let stream = self.stream.swap(null_mut(), Ordering::Acquire);
        if stream.is_null() {
            self.error.store(-1, Ordering::Relaxed);
            return None;
        }
        // SAFETY: only the callback that removed the pointer can access Stream.
        let more = unsafe { &mut *stream }.render(
            block,
            self.hz.load(Ordering::Relaxed),
            self.stop.load(Ordering::Relaxed),
        );
        if !more {
            self.draining.store(true, Ordering::Release);
        }
        self.stream.store(stream, Ordering::Release);
        Some(more)
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: the queue is disposed synchronously before the last Arc
        // drops. No callback can still have the stream checked out.
        let stream = *self.stream.get_mut();
        if !stream.is_null() {
            unsafe { drop(Box::from_raw(stream)) }
        }
    }
}

unsafe extern "C" fn fill(user: *mut c_void, queue: Queue, buffer: *mut Buffer) {
    // SAFETY: open retains the context until AudioQueueDispose returns. The
    // queue supplies one writable buffer previously allocated with BYTES.
    let ctx = unsafe { &*user.cast::<Context>() };
    let mut block = [[0; 2]; FRAMES];
    let Some(more) = ctx.render(&mut block) else {
        return;
    };
    // SAFETY: AudioQueue owns the backing memory. Write all samples before
    // enqueueing, then leave the buffer alone until it is returned to us.
    let mut code = unsafe {
        (*buffer).data.write_unaligned(block);
        (*buffer).size = BYTES;
        AudioQueueEnqueueBuffer(queue, buffer, 0, null())
    };
    if code == 0 && !more {
        // SAFETY: non-immediate stop from the callback drains the last fade.
        code = unsafe { AudioQueueStop(queue, 0) };
    }
    if code != 0 {
        ctx.error.store(code, Ordering::Relaxed);
    }
}

pub struct DesktopSound {
    queue: Queue,
    ctx: Arc<Context>,
}

fn check(code: i32) -> Result<(), String> {
    if code == 0 {
        Ok(())
    } else {
        Err(format!("AudioQueue status {code}"))
    }
}

impl DesktopSound {
    pub fn open(signal: Signal) -> Result<Self, String> {
        let stream = Stream::new(signal)?;
        let ctx = Arc::new(Context::new(stream));
        let format = Format {
            sample_rate: SAMPLE_RATE.into(),
            format: u32::from_be_bytes(*b"lpcm"),
            flags: (1 << 2) | (1 << 3), // signed integer, packed
            bytes_per_packet: 4,
            frames_per_packet: 1,
            bytes_per_frame: 4,
            channels: 2,
            bits: 16,
            reserved: 0,
        };
        let user = Arc::as_ptr(&ctx).cast_mut().cast();
        let mut queue = null_mut();
        // SAFETY: all out parameters live through the call. The context has
        // a stable address and is retained by the guard on every exit path.
        unsafe {
            check(AudioQueueNewOutput(
                &format,
                fill,
                user,
                null(),
                null(),
                0,
                &mut queue,
            ))?;
            let sound = Self { queue, ctx };
            for _ in 0..3 {
                let mut buffer = null_mut();
                check(AudioQueueAllocateBuffer(queue, BYTES, &mut buffer))?;
                fill(user, queue, buffer);
                check(sound.ctx.error.load(Ordering::Relaxed))?;
            }
            check(AudioQueueStart(queue, null()))?;
            Ok(sound)
        }
    }

    pub fn set_frequency(&self, hz: u32) {
        self.ctx.hz.store(hz, Ordering::Relaxed);
    }

    pub fn running(&self) -> Result<bool, String> {
        check(self.ctx.error.load(Ordering::Relaxed))?;
        if !self.ctx.draining.load(Ordering::Acquire) {
            return Ok(true);
        }
        let mut running = 0;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: kAudioQueueProperty_IsRunning returns a UInt32.
        let code = unsafe {
            AudioQueueGetProperty(
                self.queue,
                u32::from_be_bytes(*b"aqrn"),
                &mut running,
                &mut size,
            )
        };
        check(code)?;
        Ok(running != 0)
    }

    pub fn fade_out(&self) {
        self.ctx.stop.store(true, Ordering::Relaxed);
        // Wait only on the control thread. Bound shutdown if output stalls.
        let deadline = Instant::now() + Duration::from_millis(120);
        while matches!(self.running(), Ok(true)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

impl Drop for DesktopSound {
    fn drop(&mut self) {
        self.ctx.draining.store(true, Ordering::Release);
        // SAFETY: synchronous disposal from the owner thread ends all
        // callbacks before releasing their context and the queue buffers.
        if unsafe { AudioQueueDispose(self.queue, 1) } != 0 {
            // If disposal fails, late callbacks must still find a live context.
            std::mem::forget(self.ctx.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_reads_latest_pitch_and_drains_once_without_opening_a_queue() {
        let ctx = Context::new(Stream::new(Signal::Sine(441)).unwrap());
        let mut block = [[0; 2]; FRAMES];
        assert_eq!(ctx.render(&mut block), Some(true));
        assert_eq!(block[0], [0; 2]);
        ctx.hz.store(500, Ordering::Relaxed);
        ctx.hz.store(1000, Ordering::Relaxed);
        assert_eq!(ctx.render(&mut block), Some(true)); // crossfade
        assert_eq!(ctx.render(&mut block), Some(true));
        assert_eq!(block[12], [819; 2]);
        assert_eq!(block[..48], block[48..96]);
        ctx.stop.store(true, Ordering::Relaxed);
        assert_eq!(ctx.render(&mut block), Some(false));
        assert!(block[12][0] > block[FRAMES - 36][0]);
        assert_eq!(block[FRAMES - 1], [0; 2]);
        assert_eq!(ctx.render(&mut block), None);
        assert_eq!(ctx.error.load(Ordering::Relaxed), 0);
    }
}
