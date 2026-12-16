use core::mem::MaybeUninit;

// SAFETY: offline.ld reserves a separate aligned word outside the stack.
#[unsafe(link_section = ".marker")]
static mut RESULT: MaybeUninit<u32> = MaybeUninit::uninit();

// SAFETY: sole entry symbol, invoked with a valid stack by the emulator.
#[unsafe(no_mangle)]
pub extern "C" fn Reset() -> ! {
    let marker = super::marker();
    // SAFETY: one core, no interrupts, no references to this writable word.
    unsafe { (&raw mut RESULT).write_volatile(MaybeUninit::new(marker)) };
    idle()
}

// SAFETY: unique symbol used as the verifier's success breakpoint.
#[unsafe(no_mangle)]
#[inline(never)]
pub extern "C" fn idle() -> ! {
    loop {
        core::hint::spin_loop();
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
