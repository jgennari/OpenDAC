//! Nano player load windows, runtime reservations and slot format constants.

pub mod compatibility;

pub const KIB: u32 = 1024;
pub const PAGE: u32 = 4 * KIB;
pub const VECTORS_BYTES: u32 = KIB;
pub const PROBE_LEAF_BYTES: u32 = 8;
pub const SYSRAM0_START: u32 = 0x0300_0000;
pub const RX_BASE: u32 = 0x0305_0000;
pub const SYSRAM1_END: u32 = 0x0309_0000;
pub const SYSRAM1_GUARD_BYTES: u32 = 64 * KIB;
pub const HARDWARE_RX_END: u32 = SYSRAM1_END - SYSRAM1_GUARD_BYTES;
pub const STOCK_M0_END: u32 = 0x0307_66e4;
pub const STOCK_M33_DATA: u32 = 0x0302_2fc8;
pub const STACK_TOP: u32 = 0x0300_4000;
pub const STACK_FILL: u32 = 0xa5a5_a5a5;
pub const STACK_GUARD_WORDS: usize = 8;
pub const STACK_FLOOR: u32 = STACK_TOP - PAGE;
pub const SCRATCH_BYTES: u32 = 16 * KIB;
// Preserve the scratch tail reservation recorded by the linked memory verifier.
pub const PLAYER_SCRATCH_TAIL_BYTES: u32 = 4 * KIB;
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
pub const USB_BYTES: u32 = 2 * KIB;
pub const HIGHRAM0_START: u32 = 0x0100_0000;
pub const HIGHRAM0_END: u32 = 0x0102_0000;
pub const CAL_RX_BASE: u32 = 0x0103_0000;
pub const HIGHRAM1_END: u32 = 0x0106_0000;

pub const SLOT_BYTES: usize = 0xb0_0000;
pub const SLOT_HEADER_BYTES: usize = 0x200;
pub const SLOT_CODE_OFFSET: usize = 0x400;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    Virtual,
    Hardware,
}

impl Target {
    pub const fn profile(self) -> &'static str {
        match self {
            Self::Virtual => "virtual",
            Self::Hardware => "hardware",
        }
    }

    pub const fn slot_label(self) -> &'static str {
        match self {
            Self::Virtual => "OpenDAC virtual",
            Self::Hardware => "OpenDAC hardware",
        }
    }

    pub fn from_profile(profile: &str) -> Option<Self> {
        [Self::Virtual, Self::Hardware]
            .into_iter()
            .find(|target| profile == target.profile())
    }

    pub const fn rx_bytes(self) -> u32 {
        match self {
            Self::Virtual => 152 * KIB,
            Self::Hardware => HARDWARE_RX_END - RX_BASE,
        }
    }

    pub const fn proof_page(self) -> u32 {
        proof_page(self.rx_bytes())
    }

    pub const fn cal_rx_end(self) -> u32 {
        CAL_RX_BASE + (self.proof_page() - RX_BASE)
    }
}

pub const fn proof_page(rx_bytes: u32) -> u32 {
    RX_BASE + rx_bytes - PAGE
}

const _: () = {
    assert!(RX_BASE + Target::Virtual.rx_bytes() <= STOCK_M0_END);
    assert!(Target::Hardware.cal_rx_end() <= HIGHRAM1_END - PAGE);
};
