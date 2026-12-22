//! Check the entire final RX page before calling the Thumb leaf in its last
//! eight bytes. Keep the USB and Loader paths in low memory on failure.
use opendac::device_protocol::Report;
use opendac::nano_layout::{
    PAGE as PAGE_BYTES, PLAYER_DIAGNOSTIC_MARKER_BYTES, PROBE_LEAF_BYTES, PROOF_PAGE,
    SCRATCH_BYTES, STACK_TOP,
};

const SCRATCH_WORDS: usize = SCRATCH_BYTES as usize / size_of::<u32>();
const _: () = {
    let marker = opendac_board::core_start::MARKER_LINE;
    assert!(marker.end == STACK_TOP + SCRATCH_BYTES);
    assert!(marker.start == marker.end - PLAYER_DIAGNOSTIC_MARKER_BYTES);
};

// SAFETY: the linked assembly defines the C ABI leaf, and player.ld reserves scratch.
#[expect(unsafe_code)]
unsafe extern "C" {
    fn high_probe(checksum: u32, address: u32) -> u32;
    static mut __scratch: [u32; SCRATCH_WORDS];
}

const PAGE: u32 = PROOF_PAGE;

const ENTRY: u32 = PAGE + PAGE_BYTES - PROBE_LEAF_BYTES;
const HASH: u32 = 0x8db6_112e;
const CODE: u32 = HASH.swap_bytes() ^ ENTRY;
const SEED: u32 = 0x811c_9dc5;

const SCRATCH_HASH: u32 = {
    let mut hash = SEED;
    let mut i = 0;
    while i < SCRATCH_WORDS as u32 {
        hash = (hash ^ (CODE ^ i)).wrapping_mul(0x0100_0193);
        i += 1;
    }
    hash
};

fn mix(hash: u32, word: u32) -> u32 {
    (hash ^ word).wrapping_mul(0x0100_0193)
}

pub struct Proof([u32; 3]);

impl Proof {
    pub fn passed(&self) -> bool {
        self.0 == [HASH, CODE, SCRATCH_HASH]
    }

    pub fn reply(&self, request: &Report) -> Option<Report> {
        if request[..2] != [1, 0x0c] || request[4..].iter().any(|&x| x != 0) {
            return None;
        }
        let mut report = *request;
        report[1] = 0x8c;
        report[4..8].copy_from_slice(b"RX64");
        for (out, value) in report[8..20].chunks_exact_mut(4).zip(self.0) {
            out.copy_from_slice(&value.to_le_bytes());
        }
        Some(report)
    }
}

#[inline(never)]
pub fn run() -> Proof {
    let mut hash = SEED;
    for offset in 0..PAGE_BYTES {
        // SAFETY: the linker reserves the last page of the loaded RX segment.
        #[expect(unsafe_code)]
        let byte = unsafe { ((PAGE + offset) as *const u8).read_volatile() };
        hash = mix(hash, byte.into());
    }
    if hash != HASH || high_probe as *const () as u32 != ENTRY | 1 {
        return Proof([hash, 0, 0]);
    }
    // SAFETY: verified exact page checksum, entry and Thumb state. The leaf
    // uses only the two argument registers and returns directly to LR.
    #[expect(unsafe_code)]
    let code = unsafe { high_probe(hash, ENTRY) };
    if code != CODE {
        return Proof([hash, code, 0]);
    }
    let base = (&raw mut __scratch).cast::<u32>();
    let mut ram = SEED;
    // SAFETY: exclusive boot-time ownership of the aligned 16 KiB above
    // the descending stack, including the future player cache and diagnostic
    // marker. No DMA or interrupt accesses this interval.
    #[expect(unsafe_code)]
    unsafe {
        for i in 0..SCRATCH_WORDS {
            base.add(i).write_volatile(code ^ i as u32);
        }
        for i in 0..SCRATCH_WORDS {
            ram = mix(ram, base.add(i).read_volatile());
            base.add(i).write_volatile(0);
        }
    }
    Proof([hash, code, ram])
}

// SAFETY: the assembly defines the proof leaf and absolute verifier symbols only.
#[expect(unsafe_code)]
mod image_symbols {
    use super::*;

    core::arch::global_asm!(
        r#"
        .pushsection .high_page,"ax",%progbits
        .balign 4
        .set i64word, 0x64000000
        .rept {proof_words}
            .word i64word
            .set i64word, i64word + 1
        .endr
        .thumb
        .global high_probe
        .thumb_func
    high_probe:
        rev r0, r0
        eors r0, r1
        bx lr
        nop
        .popsection
        "#,
        proof_words = const (PAGE_BYTES - PROBE_LEAF_BYTES) / size_of::<u32>() as u32,
    );

    core::arch::global_asm!(
        ".global PLAYER_PROBE_PAGE",
        ".set PLAYER_PROBE_PAGE, {page}",
        ".global __native_worker_start, __native_worker_end, __native_dma_size",
        ".set __native_worker_start, {worker_start}",
        ".set __native_worker_end, {worker_end}",
        ".set __native_dma_size, {dma_size}",
        page = const PAGE,
        worker_start = const opendac_board::decode_core::hardware::RESERVATION.start,
        worker_end = const opendac_board::decode_core::hardware::RESERVATION.end,
        dma_size = const core::mem::size_of::<crate::native::Scratch>(),
    );
}
