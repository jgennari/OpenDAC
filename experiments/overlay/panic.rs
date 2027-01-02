#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    // Trap unexpected target panics in the emulator.
    unsafe { core::arch::asm!("udf #0", options(noreturn, nostack)) }
}
