//! Frozen read-side profiles for saved slots and ELFs.

use super::Target;

pub const VIRTUAL_PROFILE: &str = "menu152-player"; // cleanup-guard: allow legacy reader
pub const HARDWARE_PROFILE: &str = "menu192-native"; // cleanup-guard: allow legacy reader
pub const EARLY_HARDWARE_PROFILE: &str = "menu184-native"; // cleanup-guard: allow legacy reader
pub const VIRTUAL_RX_BYTES: u32 = 152 * 1024;

pub fn player_rx_bytes(profile: &str) -> Option<u32> {
    match profile {
        VIRTUAL_PROFILE => Some(VIRTUAL_RX_BYTES),
        HARDWARE_PROFILE => Some(192 * 1024),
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

/// The early hardware image has its own window and requires explicit selection.
pub const fn previous_profile(target: Target) -> &'static str {
    match target {
        Target::Virtual => VIRTUAL_PROFILE,
        Target::Hardware => HARDWARE_PROFILE,
    }
}

pub const fn previous_slot_label(target: Target) -> &'static str {
    match target {
        Target::Virtual => "EchoLab virtual",
        Target::Hardware => "EchoLab hardware",
    }
}
