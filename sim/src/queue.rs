//! macOS AudioToolbox binding, scoped to interleaved stereo PCM.
//! ABI from AudioQueue.h and CoreAudioTypes.h in the macOS SDK.
use crate::stream::{Block, FRAMES};
use opendac::SAMPLE_RATE;
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI32, AtomicPtr, Ordering},
    },
};

type Queue = *mut c_void;
type Callback = unsafe extern "C" fn(*mut c_void, Queue, *mut Buffer);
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

#[cfg(test)]
use tests::backend::{
    AudioQueueAllocateBuffer, AudioQueueDispose, AudioQueueEnqueueBuffer, AudioQueueNewOutput,
    AudioQueueStart,
};

#[cfg(not(test))]
#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioQueueNewOutput(
        format: *const Format,
        callback: Callback,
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
    fn AudioQueueDispose(queue: Queue, immediate: u8) -> i32;
}

const BYTES: u32 = size_of::<Block>() as u32;
type Renderer = Box<dyn FnMut(&mut Block) + Send>;

struct Context {
    renderer: AtomicPtr<Renderer>,
    closed: AtomicBool,
    error: AtomicI32,
}

impl Context {
    fn new(render: Renderer) -> Self {
        Self {
            renderer: AtomicPtr::new(Box::into_raw(Box::new(render))),
            closed: AtomicBool::new(false),
            error: AtomicI32::new(0),
        }
    }

    fn render(&self, block: &mut Block) -> bool {
        if self.closed.load(Ordering::Acquire) || self.error.load(Ordering::Relaxed) != 0 {
            return false;
        }
        // Take exclusive access without waiting, even on unexpected reentry.
        let render = self.renderer.swap(null_mut(), Ordering::Acquire);
        if render.is_null() {
            self.error.store(-1, Ordering::Relaxed);
            return false;
        }
        // SAFETY: only the callback that removed the pointer can use the renderer.
        unsafe { (*render)(block) };
        self.renderer.store(render, Ordering::Release);
        true
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: the queue is disposed synchronously before the last Arc
        // drops. No callback can still have the renderer checked out.
        let render = *self.renderer.get_mut();
        if !render.is_null() {
            unsafe { drop(Box::from_raw(render)) }
        }
    }
}

unsafe extern "C" fn fill(user: *mut c_void, queue: Queue, buffer: *mut Buffer) {
    // SAFETY: open retains the context until disposal succeeds. The
    // queue supplies one writable buffer previously allocated with BYTES.
    let ctx = unsafe { &*user.cast::<Context>() };
    let mut block = [[0; 2]; FRAMES];
    if !ctx.render(&mut block) {
        return;
    }
    // SAFETY: AudioQueue owns the backing memory. Write all samples before
    // enqueueing, then leave the buffer alone until it is returned to us.
    let code = unsafe {
        (*buffer).data.write_unaligned(block);
        (*buffer).size = BYTES;
        AudioQueueEnqueueBuffer(queue, buffer, 0, null())
    };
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
    #[doc(hidden)]
    pub fn open_pcm(render: impl FnMut(&mut Block) + Send + 'static) -> Result<Self, String> {
        let ctx = Arc::new(Context::new(Box::new(render)));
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

    pub fn running(&self) -> Result<bool, String> {
        check(self.ctx.error.load(Ordering::Relaxed))?;
        Ok(true)
    }
}

impl Drop for DesktopSound {
    fn drop(&mut self) {
        self.ctx.closed.store(true, Ordering::Release);
        // SAFETY: synchronous disposal from the owner thread ends all
        // callbacks before releasing their context and the queue buffers.
        if unsafe { AudioQueueDispose(self.queue, 1) } != 0 {
            // If disposal fails, late callbacks must still find a live context.
            let _ = Arc::into_raw(self.ctx.clone());
        }
    }
}

#[cfg(test)]
mod tests;
