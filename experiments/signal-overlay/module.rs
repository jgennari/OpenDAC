#![no_std]
#![no_main]

#[cfg(not(any(overlay_sustained, overlay_finite)))]
compile_error!("select a signal overlay family");
#[cfg(all(overlay_sustained, overlay_finite))]
compile_error!("select only one signal overlay family");

#[allow(dead_code)]
#[path = "src/abi.rs"]
mod abi;

use abi::*;
use opendac::signal::Live;

#[cfg(overlay_sustained)]
const KIND: u32 = SUSTAINED;
#[cfg(overlay_finite)]
const KIND: u32 = FINITE;

#[repr(C)]
struct State {
    kind: u32,
    frames: Option<u32>,
    drained: bool,
    live: Live,
}

// The linker places these two words after the fixed descriptor prefix.
#[used]
#[unsafe(link_section = ".signal.state")]
static STATE_LAYOUT: [u32; 2] = [size_of::<State>() as u32, align_of::<State>() as u32];

type Service = extern "C" fn(u32);

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.signal.init")]
unsafe extern "C" fn signal_init(state: *mut State, bytes: u32, id: u32, hz: u32) -> u32 {
    if !usable(state) || bytes < size_of::<State>() as u32 {
        return BAD_STORAGE;
    }
    let Some(signal) = signal(KIND, id, hz) else {
        return BAD_REQUEST;
    };
    let Some(live) = Live::new(signal) else {
        return BAD_REQUEST;
    };
    // SAFETY: the caller provides exclusive, writable storage of this layout.
    unsafe {
        state.write(State {
            kind: KIND,
            frames: signal.live_frames(),
            drained: false,
            live,
        });
    }
    0
}

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.signal.render")]
unsafe extern "C" fn signal_render(
    state: *mut State,
    request: *const Request,
    out: *mut Block,
    service: Option<Service>,
) -> u32 {
    if !usable(state) || !usable(request) || !usable(out) {
        return BAD_STORAGE;
    }
    // SAFETY: the caller provides a zeroed state allocation or an initialized
    // state. Only read the integer tag until the selected family is established.
    if unsafe { core::ptr::addr_of!((*state).kind).read() } != KIND {
        return BAD_STATE;
    }
    // SAFETY: the caller guarantees disjoint live regions for this call.
    let request = unsafe { request.read() };
    let Some(desired) = signal(KIND, request.id, request.hz) else {
        return BAD_REQUEST;
    };
    let state = unsafe { &mut *state };
    if request.flags & !(PAUSE | STOP) != 0 || desired.live_frames() != state.frames {
        return BAD_REQUEST;
    }
    if state.drained {
        return DRAIN;
    }

    let (count, drain) = state.live.render_serviced(
        desired,
        request.flags & PAUSE != 0,
        request.flags & STOP != 0,
        unsafe { &mut *out },
        &mut || {
            if let Some(service) = service {
                service(request.service_context);
            }
        },
    );
    state.drained = drain;
    result(count, drain)
}

fn usable<T>(ptr: *const T) -> bool {
    !ptr.is_null() && ptr.is_aligned()
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    unsafe { core::arch::asm!("udf #0", options(noreturn, nostack)) }
}
