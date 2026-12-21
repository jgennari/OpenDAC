//! USB identities accepted by the emulator.

const CURRENT_PRODUCT: &str = "OpenDAC Live";
const LEGACY_PRODUCT: &str = "EchoLab Live";

#[cfg(target_arch = "wasm32")]
pub fn is_control_product(product: Option<&str>) -> bool {
    matches!(product, Some(CURRENT_PRODUCT | LEGACY_PRODUCT))
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
pub fn is_control_device(info: &hidapi::DeviceInfo) -> bool {
    use echolab::device_protocol::{USB_PID, USB_USAGE, USB_USAGE_PAGE, USB_VID};

    matches!(info.bus_type(), hidapi::BusType::Usb)
        && info.vendor_id() == USB_VID
        && info.product_id() == USB_PID
        && info.usage_page() == USB_USAGE_PAGE
        && info.usage() == USB_USAGE
        && is_control_pair(info.manufacturer_string(), info.product_string())
}

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
fn is_control_pair(manufacturer: Option<&str>, product: Option<&str>) -> bool {
    matches!(
        (manufacturer, product),
        (Some("OpenDAC"), Some(CURRENT_PRODUCT)) | (Some("EchoLab"), Some(LEGACY_PRODUCT))
    )
}

#[cfg(all(
    test,
    any(target_os = "macos", target_os = "windows", target_os = "linux")
))]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_the_exact_current_and_legacy_pairs() {
        assert!(is_control_pair(Some("OpenDAC"), Some("OpenDAC Live")));
        assert!(is_control_pair(Some("EchoLab"), Some("EchoLab Live")));
        assert!(!is_control_pair(Some("OpenDAC"), Some("EchoLab Live")));
        assert!(!is_control_pair(Some("EchoLab"), Some("OpenDAC Live")));
        assert!(!is_control_pair(None, Some("OpenDAC Live")));
        assert!(!is_control_pair(Some("OpenDAC"), None));
        assert!(!is_control_pair(Some("OpenDAC"), Some("OpenDAC Live ")));
    }
}
