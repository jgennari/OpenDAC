//! Nano player load windows, runtime reservations and slot format constants.

pub mod compatibility;

pub const KIB: u32 = 1024;
pub const PAGE: u32 = 4 * KIB;
pub const VECTORS_BYTES: u32 = KIB;
/// Byte offset of the little-endian companion checksum in module 0.
pub const COMPANION_CHECKSUM_OFFSET: u32 = 0x400;
pub const PROBE_LEAF_BYTES: u32 = 8;
pub const SYSRAM0_START: u32 = 0x0300_0000;
pub const RX_BASE: u32 = 0x0305_0000;
pub const SYSRAM1_END: u32 = 0x0309_0000;
pub const SYSRAM1_GUARD_BYTES: u32 = 32 * KIB;
pub const RX_END: u32 = SYSRAM1_END - SYSRAM1_GUARD_BYTES;
pub const RX_BYTES: u32 = RX_END - RX_BASE;
pub const PROOF_PAGE: u32 = proof_page(RX_BYTES);
pub const STOCK_M33_DATA: u32 = 0x0302_2fc8;
pub const STACK_TOP: u32 = 0x0300_4000;
pub const STACK_FILL: u32 = 0xa5a5_a5a5;
pub const STACK_GUARD_WORDS: usize = 8;
pub const STACK_FLOOR: u32 = STACK_TOP - PAGE;
pub const SCRATCH_BYTES: u32 = 16 * KIB;
// After the boot proof, the player can use the tail up to the CAL marker.
pub const PLAYER_SCRATCH_TAIL_BYTES: u32 = 4 * KIB;
pub const PLAYER_DIAGNOSTIC_MARKER_BYTES: u32 = 32;
pub const PLAYER_CACHE_BYTES: u32 = PLAYER_SCRATCH_TAIL_BYTES - PLAYER_DIAGNOSTIC_MARKER_BYTES;
pub const PROCESS_STACK_FLOOR: u32 = 0x0300_8000;
pub const PROCESS_STACK_BYTES: u32 = 8 * KIB;
pub const PROCESS_STACK_TOP: u32 = PROCESS_STACK_FLOOR + PROCESS_STACK_BYTES;
pub const CRASH_BASE: u32 = 0x0300_a000;
pub const CRASH_SESSION_OFFSET: u32 = 72;
pub const CODEC_BASE: u32 = 0x0301_0000;
pub const CODEC_FRAME_BYTES: u32 = 37 * KIB;
pub const COMPRESSED_RING_BYTES: u32 = 32 * KIB;
pub const FAT_BYTES: u32 = 2 * KIB;
pub const CODEC_END: u32 = CODEC_BASE + CODEC_FRAME_BYTES + COMPRESSED_RING_BYTES + FAT_BYTES;
pub const CODEC_PAGE_END: u32 = CODEC_END.next_multiple_of(PAGE);
pub const FILE_BANK_SECTORS: usize = 32;
pub type FileBanks = [[[u8; 512]; FILE_BANK_SECTORS]; 2];
pub const USB_BYTES: u32 = core::mem::size_of::<FileBanks>() as u32;
pub const COMPANION_BASE: u32 = 0x0302_4000;
pub const COMPANION_BYTES: u32 = 96 * KIB;
pub const CAL_RETAINED_BASE: u32 = COMPANION_BASE;
pub const CAL_RETAINED_BYTES: u32 = 56 * KIB;
pub const CORE_A_EXTENSION_BASE: u32 = CAL_RETAINED_BASE + CAL_RETAINED_BYTES;
pub const CORE_A_EXTENSION_BYTES: u32 = COMPANION_BYTES - CAL_RETAINED_BYTES;
pub const COMPANION_END: u32 = COMPANION_BASE + COMPANION_BYTES;
pub const CATALOG_BASE: u32 = 0x0103_f000;
pub const CATALOG_BYTES: u32 = 128 * KIB;
pub const CATALOG_END: u32 = CATALOG_BASE + CATALOG_BYTES;
// Loader RAM becomes foreground storage only after Reset takes ownership.
pub const FOREGROUND_BYTES: u32 = 8 * KIB;
pub const FOREGROUND_END: u32 = RX_BASE;
pub const FOREGROUND_START: u32 = FOREGROUND_END - FOREGROUND_BYTES;
pub const FOREGROUND_ALIGN: u32 = 32;
pub const HIGHRAM0_START: u32 = 0x0100_0000;
pub const HIGHRAM0_END: u32 = 0x0102_0000;
pub const CAL_RX_BASE: u32 = 0x0102_8000;
pub const CAL_RX_END: u32 = CAL_RX_BASE + (PROOF_PAGE - RX_BASE);
pub const HIGHRAM1_END: u32 = 0x0106_0000;

pub const PROFILE: &str = "player";
pub const SLOT_LABEL: &str = "OpenDAC player";

pub const SLOT_BYTES: usize = 0xb0_0000;
pub const SLOT_HEADER_BYTES: usize = 0x200;
pub const SLOT_CODE_OFFSET: usize = 0x400;

pub const fn proof_page(rx_bytes: u32) -> u32 {
    RX_BASE + rx_bytes - PAGE
}

const _: () = {
    assert!(RX_BYTES == 224 * KIB);
    assert!(COMPANION_CHECKSUM_OFFSET >= VECTORS_BYTES);
    assert!(RX_END + SYSRAM1_GUARD_BYTES <= SYSRAM1_END);
    assert!(CAL_RX_END <= HIGHRAM1_END - PAGE);
    assert!(CODEC_PAGE_END < COMPANION_BASE);
    assert!(CORE_A_EXTENSION_BYTES == 40 * KIB);
    assert!(COMPANION_END < FOREGROUND_START);
    assert!(CAL_RX_BASE + CAL_RETAINED_BYTES <= CATALOG_BASE);
    assert!(CATALOG_END <= HIGHRAM1_END - PAGE);
    assert!(FOREGROUND_START.is_multiple_of(FOREGROUND_ALIGN));
    assert!(FOREGROUND_END.is_multiple_of(FOREGROUND_ALIGN));
};
