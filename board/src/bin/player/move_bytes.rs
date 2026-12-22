//! Compact ARM EABI moves for the standalone image. All variants take a
//! byte count, including when the addresses are word aligned.
#![allow(unsafe_code)]

/// # Safety
/// Both ranges must be valid for n bytes. They may overlap.
#[cfg_attr(target_os = "none", unsafe(export_name = "__aeabi_memmove"))]
pub unsafe extern "C" fn move_bytes(dst: *mut u8, src: *const u8, n: usize) {
    if n == 0 {
        return;
    }
    let dst = dst.cast::<core::mem::MaybeUninit<u8>>();
    let src = src.cast::<core::mem::MaybeUninit<u8>>();
    // SAFETY: The caller supplies valid ranges. For overlap, read each byte
    // before overwriting it. Volatile operations prevent lowering the loop
    // into a recursive call to the same runtime helper.
    unsafe {
        if dst.addr().abs_diff(src.addr()) >= n {
            core::ptr::copy_nonoverlapping(src, dst, n);
        } else if dst.addr() < src.addr() {
            for i in 0..n {
                dst.add(i).write_volatile(src.add(i).read_volatile());
            }
        } else {
            for i in (0..n).rev() {
                dst.add(i).write_volatile(src.add(i).read_volatile());
            }
        }
    }
}

/// # Safety
/// As for move_bytes, with word-aligned addresses.
#[cfg_attr(target_os = "none", unsafe(export_name = "__aeabi_memmove4"))]
pub unsafe extern "C" fn move_aligned(dst: *mut u8, src: *const u8, n: usize) {
    // SAFETY: move_bytes accepts any alignment.
    unsafe { move_bytes(dst, src, n) }
}

/// # Safety
/// As for move_bytes, with doubleword-aligned addresses.
#[cfg_attr(target_os = "none", unsafe(export_name = "__aeabi_memmove8"))]
pub unsafe extern "C" fn move_double(dst: *mut u8, src: *const u8, n: usize) {
    // SAFETY: move_bytes accepts any alignment.
    unsafe { move_bytes(dst, src, n) }
}

#[test]
fn overlapping_ranges_match_slice_moves() {
    for n in 0..=32 {
        for from in 0..=32 - n {
            for to in 0..=32 - n {
                let mut buf: [u8; 32] = core::array::from_fn(|i| i as u8);
                let mut expected = buf;
                expected.copy_within(from..from + n, to);
                let p = buf.as_mut_ptr();
                let alignment = (p.addr() + from) | (p.addr() + to);
                let f = if alignment & 7 == 0 {
                    move_double
                } else if alignment & 3 == 0 {
                    move_aligned
                } else {
                    move_bytes
                };
                // SAFETY: Both ranges fit the array. Alignment checked above.
                unsafe { f(p.add(to), p.add(from), n) };
                assert_eq!(buf, expected);
            }
        }
    }
}
