#![allow(unsafe_code)]

use super::Registers;

const CRU: usize = 0x4018_0000;

/// Privileged, opt-in RKNanoD clock register adapter.
pub struct Mmio {
    _private: (),
}

impl Mmio {
    /// # Safety
    ///
    /// The caller must have qualified the full directed path on the running
    /// board, including the power/voltage state and all APLL-dependent clocks.
    /// The caller must reserve exclusive access to these fields, serialize with
    /// both cores and interrupts, and uphold the boundary and timing contracts.
    pub unsafe fn new() -> Self {
        Self { _private: () }
    }
}

impl Registers for Mmio {
    fn read(&mut self, offset: u32) -> u32 {
        // SAFETY: these aligned CRU words are accessible in privileged mode.
        assert!(matches!(offset, 0x00 | 0x04 | 0x08 | 0x10 | 0x14 | 0x18));
        unsafe { ((CRU + offset as usize) as *const u32).read_volatile() }
    }

    fn write(&mut self, offset: u32, masked: u32) {
        assert!(matches!(
            (offset, masked >> 16),
            (0x04, 0x01c0) | (0x10, 0x0001) | (0x14, 0x7007)
        ));
        // SAFETY: the adapter owns these clock fields. Complete the MMIO write
        // before executing the readback or using the new clock path.
        unsafe {
            ((CRU + offset as usize) as *mut u32).write_volatile(masked);
            core::arch::asm!("dsb sy", "isb sy", options(nostack, preserves_flags));
        }
    }

    fn wait_for_lock_settling(&mut self) {
        // The verified slow path clocks the system core at up to 24 MHz.
        // One or more cycles per iteration gives at least 1,500 ref cycles
        // without using the temporarily slower player SysTick timebase.
        // SAFETY: this bounded loop uses only a scratch register and flags.
        unsafe {
            core::arch::asm!(
                "2:",
                "subs {count}, #1",
                "bne 2b",
                count = inout(reg) 1_500u32 => _,
                options(nomem, nostack),
            );
        }
    }
}
