//! Build the calculation core's reset image. The board integration owns
//! power, clocks, reset, SRAM reservation and startup timeout policy.

/// The base of Core B's zero-address alias as seen by Core A (TRM Fig. 2-1).
pub const VECTOR_BASE: u32 = 0x0100_0000;
// Reserved exception slot, initialized to zero in each boot image.
pub const FAULT_LATCH_OFFSET: u32 = 7 * 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InvalidBootImage {
    Stack,
    ThumbEntry,
}

/// Copy to VECTOR_BASE only while Core B is held in reset and the loader no
/// longer owns this region. The two words after the vectors are reset args.
#[repr(C)]
pub struct BootImage {
    words: [u32; 258],
}

impl BootImage {
    pub fn new(
        stack_top: u32,
        reset: u32,
        fault: u32,
        entry: u32,
        context: u32,
    ) -> Result<Self, InvalidBootImage> {
        if stack_top == 0 || stack_top & 7 != 0 {
            return Err(InvalidBootImage::Stack);
        }
        if [reset, fault, entry].iter().any(|addr| addr & 1 == 0) {
            return Err(InvalidBootImage::ThumbEntry);
        }
        let mut words = [fault; 258];
        words[0] = stack_top;
        words[1] = reset;
        for reserved in [FAULT_LATCH_OFFSET as usize / 4, 8, 9, 10, 13] {
            words[reserved] = 0;
        }
        words[256] = entry;
        words[257] = context;
        Ok(Self { words })
    }

    pub fn words(&self) -> &[u32; 258] {
        &self.words
    }
}

#[cfg(all(target_arch = "arm", target_os = "none"))]
mod arm {
    #![allow(unsafe_code)]

    #[cfg(not(feature = "split-player"))]
    use super::FAULT_LATCH_OFFSET;
    use super::{BootImage, InvalidBootImage};

    #[cfg(not(feature = "split-player"))]
    core::arch::global_asm!(
        ".section .text.decode_core_reset, \"ax\"",
        ".thumb",
        ".global opendac_decode_core_reset",
        ".thumb_func",
        "opendac_decode_core_reset:",
        "cpsid i",
        "dmb sy",
        "movs r0, #0",
        "ldr.w r1, [r0, #1024]",
        "ldr.w r0, [r0, #1028]",
        "bx r1",
        ".global opendac_decode_core_fault",
        ".thumb_func",
        "opendac_decode_core_fault:",
        "cpsid i",
        // CAL's zero alias maps the vector page in HIGHRAM0. Use no stack.
        "movs r0, #0",
        "movs r1, #1",
        "str r1, [r0, #{fault_latch}]",
        "dsb sy",
        ".global opendac_decode_core_fault_park",
        ".thumb_func",
        "opendac_decode_core_fault_park:",
        "1: wfi",
        "b 1b",
        fault_latch = const FAULT_LATCH_OFFSET,
    );

    unsafe extern "C" {
        fn opendac_decode_core_reset() -> !;
        fn opendac_decode_core_fault() -> !;
    }

    /// Build a reset image for a real reset-vector fetch on Core B. The entry
    /// receives context in R0, uses the supplied MSP, and runs with IRQs masked.
    pub fn image_for(
        stack_top: u32,
        entry: unsafe extern "C" fn(u32) -> !,
        context: u32,
    ) -> Result<BootImage, InvalidBootImage> {
        BootImage::new(
            stack_top,
            opendac_decode_core_reset as *const () as u32,
            opendac_decode_core_fault as *const () as u32,
            entry as *const () as u32,
            context,
        )
    }

    /// Complete vector/context writes before the board releases Core B reset.
    pub fn synchronize_before_release() {
        // No nomem option: memory accesses must stay ordered across the DSB.
        unsafe { core::arch::asm!("dsb sy", options(nostack, preserves_flags)) };
    }

    /// A minimal first-launch entry for the external bringup image.
    ///
    /// # Safety
    /// context is a shared, initialized AtomicU32 that remains valid until
    /// Core A observes the marker. It uses the same coherent-SRAM contract
    /// as the decode mailbox.
    pub unsafe extern "C" fn probe_entry(context: u32) -> ! {
        use core::sync::atomic::{AtomicU32, Ordering};
        // SAFETY: supplied by the launch context contract.
        let marker = unsafe { &*(context as *const AtomicU32) };
        marker.store(PROBE_READY, Ordering::Release);
        park()
    }

    pub const PROBE_READY: u32 = u32::from_le_bytes(*b"CALB");

    pub fn park() -> ! {
        loop {
            // SAFETY: WFI touches no memory and the loop handles wakeups.
            unsafe { core::arch::asm!("wfi", options(nomem, nostack, preserves_flags)) };
        }
    }
}

#[cfg(all(target_arch = "arm", target_os = "none"))]
pub use arm::{PROBE_READY, image_for, park, probe_entry, synchronize_before_release};
