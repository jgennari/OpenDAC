#![no_std]

#[cfg(all(target_arch = "arm", target_os = "none"))]
mod thumb {
    use core::arch::global_asm;

    global_asm!(include_str!("block.s"), options(raw));

    type Kernel = unsafe extern "C" fn(*mut i64, *const i32, *mut i32, usize) -> u32;

    unsafe extern "C" {
        fn opendac_peq_block_28(d: *mut i64, c: *const i32, p: *mut i32, n: usize) -> u32;
        fn opendac_peq_block_29(d: *mut i64, c: *const i32, p: *mut i32, n: usize) -> u32;
        fn opendac_peq_block_30(d: *mut i64, c: *const i32, p: *mut i32, n: usize) -> u32;
    }

    /// Apply one PEQ section to one channel of interleaved stereo PCM.
    ///
    /// The coefficients are [b0, b1, b2, f1, f2]. The caller supplies
    /// stage-scaled PCM and delay values that keep signed long sums in range.
    /// Returns the number of samples clamped at the internal rails.
    #[inline]
    pub fn block(
        delay: &mut [i64; 2],
        coeff: &[i32; 5],
        bits: u32,
        pcm: &mut [[i32; 2]],
        right: bool,
    ) -> u32 {
        let kernel: Kernel = match bits {
            28 => opendac_peq_block_28,
            29 => opendac_peq_block_29,
            30 => opendac_peq_block_30,
            _ => panic!("unsupported PEQ coefficient precision"),
        };
        if pcm.is_empty() {
            return 0;
        }
        let channel = pcm
            .as_mut_ptr()
            .cast::<i32>()
            .wrapping_add(usize::from(right));
        // SAFETY: The arrays match the assembly's word layouts. The nonempty
        // slice owns all n frames and the kernel touches only the selected
        // channel at stride two, exactly once per iteration. All pointers
        // remain valid and disjoint for the duration of the call.
        unsafe { kernel(delay.as_mut_ptr(), coeff.as_ptr(), channel, pcm.len()) }
    }
}

#[cfg(all(target_arch = "arm", target_os = "none"))]
pub use thumb::block;
