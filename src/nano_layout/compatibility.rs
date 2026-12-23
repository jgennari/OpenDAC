//! Frozen read-side profiles for saved bench and diagnostic slots and ELFs.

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
