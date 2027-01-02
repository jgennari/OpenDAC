//! Chassis orientation belongs to the exact firmware bytes, not its filename.
use crate::panel::Orientation;

fn decode(value: &str) -> Option<Orientation> {
    match value {
        "wheel-left" => Some(Orientation::WheelLeft),
        "wheel-right" => Some(Orientation::WheelRight),
        _ => None,
    }
}

fn encode(value: Orientation) -> &'static str {
    match value {
        Orientation::WheelLeft => "wheel-left",
        Orientation::WheelRight => "wheel-right",
    }
}

#[cfg(target_arch = "wasm32")]
pub fn load(key: &str) -> Orientation {
    web_sys::window()
        .and_then(|window| window.local_storage().ok().flatten())
        .and_then(|storage| {
            storage
                .get_item(&format!("opendac.chassis.{key}"))
                .ok()
                .flatten()
        })
        .as_deref()
        .and_then(decode)
        .unwrap_or_default()
}

#[cfg(target_arch = "wasm32")]
pub fn save(key: &str, orientation: Orientation) {
    if let Some(storage) =
        web_sys::window().and_then(|window| window.local_storage().ok().flatten())
    {
        let _ = storage.set_item(&format!("opendac.chassis.{key}"), encode(orientation));
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn base_dir() -> Option<std::path::PathBuf> {
    if let Some(path) = std::env::var_os("XDG_CONFIG_HOME").filter(|path| !path.is_empty()) {
        return Some(path.into());
    }
    #[cfg(target_os = "windows")]
    if let Some(path) = std::env::var_os("APPDATA") {
        return Some(path.into());
    }
    let home = std::env::var_os("HOME")?;
    #[cfg(target_os = "macos")]
    return Some(std::path::PathBuf::from(home).join("Library/Application Support"));
    #[cfg(not(target_os = "macos"))]
    Some(std::path::PathBuf::from(home).join(".config"))
}

#[cfg(not(target_arch = "wasm32"))]
fn path(key: &str) -> Option<std::path::PathBuf> {
    // Keys are generated hex SHA-256 digests; reject arbitrary path components.
    if key.len() != 64 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    Some(base_dir()?.join("opendac/chassis").join(key))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load(key: &str) -> Orientation {
    path(key)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .as_deref()
        .map(str::trim)
        .and_then(decode)
        .unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn save(key: &str, orientation: Orientation) {
    let Some(path) = path(key) else { return };
    if let Some(parent) = path.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    let _ = std::fs::write(path, encode(orientation));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_and_missing_preference() {
        assert_eq!(decode("wheel-left"), Some(Orientation::WheelLeft));
        assert_eq!(decode("wheel-right"), Some(Orientation::WheelRight));
        assert_eq!(decode("unknown"), None);
        assert_eq!(load("invalid"), Orientation::default());
    }
}
