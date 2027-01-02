//! Frozen read-side profiles for saved bench and diagnostic slots and ELFs.

// v1.0.x paired ELFs used a different boundary inside the same companion.
pub const SPLIT_V1_0_EXTENSION_BASE: u32 = super::COMPANION_BASE + 56 * super::KIB;
pub const SPLIT_V1_0_EXTENSION_BYTES: u32 = super::COMPANION_END - SPLIT_V1_0_EXTENSION_BASE;

// Older unified players mirrored all low RX through the proof page.
pub const UNIFIED_CAL_RX_END: u32 = super::CAL_RX_BASE + (super::PROOF_PAGE - super::RX_BASE);

pub const EARLY_HARDWARE_PROFILE: &str = "menu184-native"; // cleanup-guard: allow legacy reader
pub fn player_rx_bytes(profile: &str) -> Option<u32> {
    match profile {
        EARLY_HARDWARE_PROFILE => Some(184 * 1024),
        _ => None,
    }
}

pub const DIAGNOSTIC_RX32: &str = "menu"; // cleanup-guard: allow legacy reader
pub const DIAGNOSTIC_RX64: &str = "menu64"; // cleanup-guard: allow legacy reader
pub const DIAGNOSTIC_FLAC_RX96: &str = "menu96-flac"; // cleanup-guard: allow legacy reader

pub const DIAGNOSTIC_PROFILES: &[(&str, usize)] = &[
    ("hello", 16 * 1024),
    (DIAGNOSTIC_RX32, 32 * 1024),
    (DIAGNOSTIC_RX64, 64 * 1024),
    (DIAGNOSTIC_FLAC_RX96, 96 * 1024),
    ("rocker", 16 * 1024),
    ("probe", 16 * 1024),
    ("pcm", 16 * 1024),
    ("snapshot", 16 * 1024),
    ("ack", 16 * 1024),
    ("wake", 16 * 1024),
    ("dacid", 16 * 1024),
    ("dacstate", 16 * 1024),
    ("dacmute", 16 * 1024),
    ("loadtone", 16 * 1024),
    ("txproof", 16 * 1024),
    ("rxproof", 16 * 1024),
];

pub fn diagnostic_rx_limit(profile: &[u8]) -> Option<usize> {
    DIAGNOSTIC_PROFILES
        .iter()
        .find_map(|&(name, limit)| (name.as_bytes() == profile).then_some(limit))
}
