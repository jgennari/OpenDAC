use crate::panel::{HEIGHT, WIDTH};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSView, NSWindow, NSWindowDelegate};
use objc2_foundation::{NSNotification, NSSize};
use std::time::{Duration, Instant};
use winit::dpi::PhysicalSize;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

#[allow(unsafe_code)]
fn content_view(window: &Window) -> Retained<NSView> {
    let _main_thread = MainThreadMarker::new().expect("AppKit requires the main thread");
    let handle = window.window_handle().expect("winit window has a handle");
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        unreachable!("macOS winit window has an AppKit handle");
    };

    // SAFETY: The borrowed window handle provides a live NSView pointer, and
    // we are on the main thread as required by AppKit.
    unsafe { Retained::<NSView>::retain(handle.ns_view.as_ptr().cast()) }
        .expect("AppKit handle has a non-null NSView")
}

fn lock_ratio(window: &NSWindow) {
    window.setContentAspectRatio(NSSize::new(f64::from(WIDTH), f64::from(HEIGHT)));
}

// winit 0.30 sets contentResizeIncrements at both ends of a live resize.
// AppKit treats increments and aspect ratio as mutually exclusive. Run the
// original callbacks first, then restore the constraint before AppKit sizes
// the window. All other delegate messages still belong to winit.
type Delegate = ProtocolObject<dyn NSWindowDelegate>;

#[allow(unsafe_code)]
mod native {
    use super::*;

    define_class!(
        // SAFETY: NSObject has no subclass requirements. The delegate and
        // its retained forwarding target are used only on the main thread.
        #[unsafe(super = NSObject)]
        #[thread_kind = MainThreadOnly]
        #[ivars = Retained<Delegate>]
        pub(crate) struct AspectDelegate;

        unsafe impl NSObjectProtocol for AspectDelegate {
            #[unsafe(method(respondsToSelector:))]
            fn responds(&self, selector: Sel) -> bool {
                // SAFETY: Call NSObject's implementation with its declared ABI.
                let own: bool = unsafe { msg_send![super(self), respondsToSelector: selector] };
                own || self.ivars().respondsToSelector(selector)
            }
        }

        impl AspectDelegate {
            #[unsafe(method(forwardingTargetForSelector:))]
            fn forward(&self, _: Sel) -> &AnyObject {
                (**self.ivars()).as_ref()
            }
        }

        unsafe impl NSWindowDelegate for AspectDelegate {
            #[unsafe(method(windowWillStartLiveResize:))]
            fn start(&self, note: &NSNotification) {
                if self.ivars().respondsToSelector(sel!(windowWillStartLiveResize:)) {
                    self.ivars().windowWillStartLiveResize(note);
                }
                restore(note);
            }

            #[unsafe(method(windowDidEndLiveResize:))]
            fn end(&self, note: &NSNotification) {
                if self.ivars().respondsToSelector(sel!(windowDidEndLiveResize:)) {
                    self.ivars().windowDidEndLiveResize(note);
                }
                restore(note);
            }
        }
    );

    fn restore(note: &NSNotification) {
        if let Some(window) = note
            .object()
            .and_then(|obj| obj.downcast::<NSWindow>().ok())
        {
            lock_ratio(&window);
        }
    }

    pub(crate) fn install(window: &Window) -> Retained<AspectDelegate> {
        let window = content_view(window).window().expect("attached winit view");
        let original = window.delegate().expect("winit window delegate");
        let this = AspectDelegate::alloc(window.mtm()).set_ivars(original);
        // SAFETY: NSObject's designated initializer takes no arguments.
        let delegate: Retained<AspectDelegate> = unsafe { msg_send![super(this), init] };
        window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        lock_ratio(&window);
        delegate
    }
}

pub(crate) use native::{AspectDelegate, install};

// Window managers and programmatic drags can bypass the native constraint.
// Coalesce them and correct only after AppKit releases the resize handle.
pub(crate) struct Resize {
    settled: PhysicalSize<u32>,
    deadline: Option<Instant>,
}

impl Resize {
    pub(crate) fn new(settled: PhysicalSize<u32>) -> Self {
        Self {
            settled,
            deadline: None,
        }
    }

    pub(crate) fn changed(&mut self, now: Instant) {
        self.deadline = Some(now + Duration::from_millis(100));
    }

    pub(crate) fn settle(&mut self, window: &Window, now: Instant) -> Option<Instant> {
        let deadline = self.deadline?;
        if now < deadline {
            return Some(deadline);
        }
        if content_view(window).inLiveResize() {
            self.changed(now);
            return self.deadline;
        }
        self.deadline = None;
        let size = window.inner_size();
        if window.fullscreen().is_none() && window.is_minimized() != Some(true) {
            if let Some(target) = correction(self.settled, size) {
                let _ = window.request_inner_size(target);
            }
            self.settled = window.inner_size();
        }
        None
    }
}

fn correction(previous: PhysicalSize<u32>, size: PhysicalSize<u32>) -> Option<PhysicalSize<f64>> {
    let ratio = f64::from(WIDTH) / f64::from(HEIGHT);
    let (w, h) = (f64::from(size.width), f64::from(size.height));
    if previous == size || w == 0. || h == 0. || (w / ratio - h).abs() <= 1. {
        return None;
    }
    let dx = size.width.abs_diff(previous.width);
    let dy = size.height.abs_diff(previous.height);
    Some(if f64::from(dx) >= f64::from(dy) * ratio {
        PhysicalSize::new(w, w / ratio)
    } else {
        PhysicalSize::new(h * ratio, h)
    })
}

#[test]
fn settled_resize_preserves_the_dominant_axis_and_ignores_repeated_sizes() {
    let old = PhysicalSize::new(WIDTH, HEIGHT);
    let small = PhysicalSize::new(WIDTH / 2, HEIGHT / 2);
    for size in [
        PhysicalSize::new(WIDTH / 2, HEIGHT),
        PhysicalSize::new(WIDTH, HEIGHT / 2),
    ] {
        assert_eq!(correction(old, size).unwrap().cast::<u32>(), small);
        assert_eq!(correction(size, size), None);
    }
    assert_eq!(correction(old, PhysicalSize::new(WIDTH, HEIGHT + 1)), None);
    assert_eq!(correction(old, PhysicalSize::new(0, HEIGHT)), None);
}
