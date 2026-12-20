//! Check the entire final RX page before calling the Thumb leaf in its last
//! eight bytes. Keep the USB and Loader paths in low memory on failure.
use echolab::live::Report;

core::arch::global_asm!(
    r#"
    .pushsection .high_page,"ax",%progbits
    .balign 4
    .set i64word, 0x64000000
    .rept 1022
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
    "#
);

unsafe extern "C" {
    fn high_probe(checksum: u32, address: u32) -> u32;
    static mut __scratch: [u32; 4096];
}

#[cfg(feature = "live-native")]
include!(concat!(env!("OUT_DIR"), "/live_native_rx.rs"));

#[cfg(not(feature = "live-native"))]
const PAGE: u32 = if cfg!(feature = "live-player") {
    0x0307_5000
} else if cfg!(feature = "live-flac") {
    0x0306_7000
} else {
    0x0305_f000
};
const ENTRY: u32 = PAGE + 4088;
const HASH: u32 = 0x8db6_112e;
const CODE: u32 = HASH.swap_bytes() ^ ENTRY;
const SEED: u32 = 0x811c_9dc5;
#[cfg(any(feature = "live-menu", feature = "live-buffer64"))]
const SCRATCH_HASH: u32 = {
    let mut hash = SEED;
    let mut i = 0;
    while i < 4096 {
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
    #[cfg(any(feature = "live-menu", feature = "live-buffer64"))]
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
    for offset in 0..4096 {
        // SAFETY: the linker reserves the last page of the loaded RX segment.
        let byte = unsafe { ((PAGE + offset) as *const u8).read_volatile() };
        hash = mix(hash, byte.into());
    }
    if hash != HASH || high_probe as *const () as u32 != ENTRY | 1 {
        return Proof([hash, 0, 0]);
    }
    // SAFETY: verified exact page checksum, entry and Thumb state. The leaf
    // uses only the two argument registers and returns directly to LR.
    let code = unsafe { high_probe(hash, ENTRY) };
    if code != CODE {
        return Proof([hash, code, 0]);
    }
    // DMA ownership is unknown on this path. Leave all scratch untouched.
    if cfg!(feature = "live-dma64") {
        return Proof([hash, code, 0]);
    }
    let base = (&raw mut __scratch).cast::<u32>();
    let mut ram = SEED;
    // SAFETY: exclusive boot-time ownership of the aligned 16 KiB above
    // the descending stack. No DMA or interrupt accesses this interval.
    unsafe {
        for i in 0..4096 {
            base.add(i).write_volatile(code ^ i as u32);
        }
        for i in 0..4096 {
            ram = mix(ram, base.add(i).read_volatile());
            base.add(i).write_volatile(0);
        }
    }
    Proof([hash, code, ram])
}
