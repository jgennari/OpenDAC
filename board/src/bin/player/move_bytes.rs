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

/// # Safety
/// The ranges must be valid, disjoint ordinary memory for n bytes.
#[cfg_attr(target_os = "none", unsafe(export_name = "__aeabi_memcpy"))]
pub unsafe extern "C" fn copy_bytes(dst: *mut u8, src: *const u8, n: usize) {
    use core::mem::MaybeUninit;
    let mut i = 0;
    // SAFETY: Every word fits both ranges and is aligned. Padding may be
    // uninitialized. Volatile accesses avoid recursive compiler libcalls.
    unsafe {
        if (dst.addr() ^ src.addr()) & 3 == 0 {
            while i < n && (dst.addr() + i) & 3 != 0 {
                let byte = src.add(i).cast::<MaybeUninit<u8>>().read_volatile();
                dst.add(i).cast::<MaybeUninit<u8>>().write_volatile(byte);
                i += 1;
            }
            while n - i >= 16 {
                let a = src.add(i).cast::<MaybeUninit<u32>>();
                let b = dst.add(i).cast::<MaybeUninit<u32>>();
                let first = a.read_volatile();
                let second = a.add(1).read_volatile();
                let third = a.add(2).read_volatile();
                let fourth = a.add(3).read_volatile();
                b.write_volatile(first);
                b.add(1).write_volatile(second);
                b.add(2).write_volatile(third);
                b.add(3).write_volatile(fourth);
                i += 16;
            }
            while n - i >= 4 {
                let word = src.add(i).cast::<MaybeUninit<u32>>().read_volatile();
                dst.add(i).cast::<MaybeUninit<u32>>().write_volatile(word);
                i += 4;
            }
        }
        while i < n {
            let byte = src.add(i).cast::<MaybeUninit<u8>>().read_volatile();
            dst.add(i).cast::<MaybeUninit<u8>>().write_volatile(byte);
            i += 1;
        }
    }
}

/// # Safety
/// As for copy_bytes, with word-aligned addresses.
#[cfg_attr(target_os = "none", unsafe(export_name = "__aeabi_memcpy4"))]
pub unsafe extern "C" fn copy_aligned(dst: *mut u8, src: *const u8, n: usize) {
    // SAFETY: copy_bytes accepts any alignment.
    unsafe { copy_bytes(dst, src, n) }
}

/// # Safety
/// As for copy_bytes, with doubleword-aligned addresses.
#[cfg_attr(target_os = "none", unsafe(export_name = "__aeabi_memcpy8"))]
pub unsafe extern "C" fn copy_double(dst: *mut u8, src: *const u8, n: usize) {
    // SAFETY: copy_bytes accepts any alignment.
    unsafe { copy_bytes(dst, src, n) }
}

#[test]
fn disjoint_copies_preserve_neighbors_and_byte_tails() {
    #[repr(align(8))]
    struct Bytes([u8; 264]);
    let src = Bytes(core::array::from_fn(|i| i as u8));
    for n in 0..=256 {
        for from in 0..8 {
            for to in 0..8 {
                let mut dst = Bytes([0x7f; 264]);
                let mut expected = dst.0;
                expected[to..to + n].copy_from_slice(&src.0[from..from + n]);
                let f = if from | to == 0 {
                    copy_double
                } else if (from | to) & 3 == 0 {
                    copy_aligned
                } else {
                    copy_bytes
                };
                // SAFETY: The separate aligned arrays cover both ranges.
                unsafe { f(dst.0.as_mut_ptr().add(to), src.0.as_ptr().add(from), n) };
                assert_eq!(dst.0, expected);
            }
        }
    }
}
