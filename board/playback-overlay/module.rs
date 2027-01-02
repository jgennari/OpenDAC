#![no_std]
#![no_main]

#[cfg(overlay_eq)]
use opendac::ui::EqSnapshot as Snapshot;
use opendac::ui::Framebuffer;
#[cfg(overlay_settings)]
use opendac::ui::SettingsSnapshot as Snapshot;

// The resident caller passes a live, matching snapshot and exclusive frame
// for this synchronous call only. No data or service pointer escapes.
#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.play.render")]
unsafe extern "C" fn play_render(
    input: *const Snapshot,
    frame: *mut Framebuffer,
    service: extern "C" fn(u32),
    context: u32,
) {
    unsafe {
        (*input).render(&mut *frame, &mut || service(context));
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    unsafe { core::arch::asm!("udf #0", options(noreturn, nostack)) }
}
