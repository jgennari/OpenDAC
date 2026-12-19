use super::*;
use backend::{Call::*, STATE, State, buffer, callback, calls, fail};

#[test]
fn primes_and_refills_pcm_through_the_registered_callback() {
    let mut sample = 0;
    let sound = DesktopSound::open_pcm(move |block| {
        block.fill([sample, -sample]);
        sample += 1;
    })
    .unwrap();
    let ctx = Arc::downgrade(&sound.ctx);
    assert_eq!(
        calls(),
        [
            New, Allocate, Enqueue, Allocate, Enqueue, Allocate, Enqueue, Start
        ]
    );
    assert_eq!(buffer(0), ([[0; 2]; FRAMES], BYTES));
    assert_eq!(buffer(1), ([[1, -1]; FRAMES], BYTES));
    assert_eq!(buffer(2), ([[2, -2]; FRAMES], BYTES));
    assert_eq!(sound.running(), Ok(true));

    callback(0);
    assert_eq!(buffer(0), ([[3, -3]; FRAMES], BYTES));
    drop(sound);
    assert_eq!(calls().last(), Some(&Dispose(1)));
    assert!(ctx.upgrade().is_none());
}

#[test]
fn open_failure_disposes_only_after_successful_creation() {
    for (failure, expected) in [
        (New, vec![New]),
        (Allocate, vec![New, Allocate, Dispose(1)]),
        (Enqueue, vec![New, Allocate, Enqueue, Dispose(1)]),
        (
            Start,
            vec![
                New,
                Allocate,
                Enqueue,
                Allocate,
                Enqueue,
                Allocate,
                Enqueue,
                Start,
                Dispose(1),
            ],
        ),
    ] {
        STATE.with_borrow_mut(|state| *state = State::default());
        fail(failure);
        assert_eq!(
            DesktopSound::open_pcm(|_| {}).err().as_deref(),
            Some("AudioQueue status 42")
        );
        assert_eq!(calls(), expected);
    }
}

#[test]
fn callback_errors_reach_the_owner_and_suppress_later_callbacks() {
    let sound = DesktopSound::open_pcm(|_| {}).unwrap();
    fail(Enqueue);
    callback(0);
    assert_eq!(calls().last(), Some(&Enqueue));
    assert_eq!(sound.running(), Err("AudioQueue status 42".into()));
    let before = calls();
    callback(1);
    assert_eq!(calls(), before);
    drop(sound);
    assert_eq!(calls().last(), Some(&Dispose(1)));
}

#[test]
fn failed_disposal_retains_context_for_late_callbacks() {
    let sound = DesktopSound::open_pcm(|_| {}).unwrap();
    let ctx = Arc::downgrade(&sound.ctx);
    fail(Dispose(1));
    drop(sound);
    assert_eq!(calls().last(), Some(&Dispose(1)));
    assert_eq!(ctx.strong_count(), 1);
    let before = calls();
    callback(0);
    assert_eq!(calls(), before);

    // Stand in for the device finally releasing its callback and buffers.
    STATE.with_borrow_mut(|state| *state = State::default());
    // SAFETY: failed disposal left exactly one reference via Arc::into_raw.
    unsafe { drop(Arc::from_raw(ctx.as_ptr())) };
    assert!(ctx.upgrade().is_none());
}

pub(super) mod backend {
    #![allow(non_snake_case)]

    use super::super::*;
    use std::cell::{RefCell, UnsafeCell};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Call {
        New,
        Allocate,
        Enqueue,
        Start,
        Dispose(u8),
    }

    struct Allocation {
        buffer: UnsafeCell<Buffer>,
        samples: UnsafeCell<Block>,
    }

    #[derive(Default)]
    pub(crate) struct State {
        callback: Option<(Callback, *mut c_void)>,
        #[expect(
            clippy::vec_box,
            reason = "callback pointers must survive vector growth"
        )]
        buffers: Vec<Box<Allocation>>,
        calls: Vec<Call>,
        failure: Option<Call>,
    }

    thread_local! {
        pub(crate) static STATE: RefCell<State> = RefCell::default();
    }

    impl State {
        fn record(&mut self, call: Call) -> i32 {
            self.calls.push(call);
            if self.failure == Some(call) { 42 } else { 0 }
        }
    }

    pub(crate) fn calls() -> Vec<Call> {
        STATE.with_borrow(|state| state.calls.clone())
    }

    pub(crate) fn fail(call: Call) {
        STATE.with_borrow_mut(|state| state.failure = Some(call));
    }

    pub(crate) fn callback(index: usize) {
        let (callback, user, buffer) = STATE.with_borrow(|state| {
            let (callback, user) = state.callback.unwrap();
            (callback, user, state.buffers[index].buffer.get())
        });
        // Release the state borrow before invoking the callback, which can
        // call back into the fake device.
        unsafe { callback(user, user, buffer) };
    }

    pub(crate) fn buffer(index: usize) -> (Block, u32) {
        STATE.with_borrow(|state| {
            let allocation = &state.buffers[index];
            // The synchronous fake device has no callback in progress.
            unsafe { (*allocation.samples.get(), (*allocation.buffer.get()).size) }
        })
    }

    pub(crate) unsafe fn AudioQueueNewOutput(
        format: *const Format,
        callback: Callback,
        user: *mut c_void,
        _run_loop: *const c_void,
        _mode: *const c_void,
        _flags: u32,
        out: *mut Queue,
    ) -> i32 {
        STATE.with_borrow_mut(|state| {
            let status = state.record(Call::New);
            if status == 0 {
                assert_eq!(unsafe { (*format).bytes_per_frame }, 4);
                assert_eq!(unsafe { (*format).channels }, 2);
                state.callback = Some((callback, user));
                unsafe { *out = user };
            }
            status
        })
    }

    pub(crate) unsafe fn AudioQueueAllocateBuffer(
        _queue: Queue,
        size: u32,
        out: *mut *mut Buffer,
    ) -> i32 {
        STATE.with_borrow_mut(|state| {
            let status = state.record(Call::Allocate);
            if status == 0 {
                assert_eq!(size, BYTES);
                let allocation = Box::new(Allocation {
                    buffer: UnsafeCell::new(Buffer {
                        capacity: size,
                        data: null_mut(),
                        size: 0,
                    }),
                    samples: UnsafeCell::new([[0; 2]; FRAMES]),
                });
                let buffer = allocation.buffer.get();
                unsafe {
                    (*buffer).data = allocation.samples.get();
                    *out = buffer;
                }
                state.buffers.push(allocation);
            }
            status
        })
    }

    pub(crate) unsafe fn AudioQueueEnqueueBuffer(
        _queue: Queue,
        _buffer: *mut Buffer,
        _packets: u32,
        _descriptions: *const c_void,
    ) -> i32 {
        STATE.with_borrow_mut(|state| state.record(Call::Enqueue))
    }

    pub(crate) unsafe fn AudioQueueStart(_queue: Queue, _time: *const c_void) -> i32 {
        STATE.with_borrow_mut(|state| state.record(Call::Start))
    }

    pub(crate) unsafe fn AudioQueueDispose(_queue: Queue, immediate: u8) -> i32 {
        STATE.with_borrow_mut(|state| {
            let status = state.record(Call::Dispose(immediate));
            if status == 0 {
                state.callback = None;
                state.buffers.clear();
            }
            status
        })
    }
}
