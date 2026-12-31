//! The standalone CAL image has no Core A crash stack or capture routine.

use opendac_board as _;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    // SAFETY: the CAL fault shim writes its fault latch without using a stack.
    #[expect(unsafe_code)]
    unsafe {
        core::arch::asm!("b opendac_decode_core_fault", options(noreturn, nostack));
    }
}
