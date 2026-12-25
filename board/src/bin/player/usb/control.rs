use opendac::device_protocol::{
    REPORT_LEN, USB_MANUFACTURER, USB_PID, USB_PRODUCT, USB_USAGE, USB_USAGE_PAGE, USB_VID,
};

const DEVICE: [u8; 18] = [
    18,
    1,
    0,
    2,
    0,
    0,
    0,
    REPORT_LEN as u8,
    USB_VID as u8,
    (USB_VID >> 8) as u8,
    USB_PID as u8,
    (USB_PID >> 8) as u8,
    0,
    1,
    1,
    2,
    0,
    1,
];
const REPORT_DESCRIPTOR: [u8; 21] = [
    0x06,
    USB_USAGE_PAGE as u8,
    (USB_USAGE_PAGE >> 8) as u8,
    0x09,
    USB_USAGE as u8, // Usage
    0xa1,
    0x01, // Application collection
    0x15,
    0,
    0x26,
    0xff,
    0, // Logical range 0–255
    0x75,
    8,
    0x95,
    REPORT_LEN as u8, // Report size and count
    0x09,
    0x02, // Usage for the Feature field inside the collection
    0xb1,
    0x02, // Feature (Data, Variable, Absolute)
    0xc0, // End Collection
];
const HID: [u8; 9] = [
    9,
    0x21,
    0x11,
    0x01,
    0,
    1,
    0x22,
    REPORT_DESCRIPTOR.len() as u8,
    0,
];
const CONFIGURATION: [u8; 34] = [
    9, 2, 34, 0, 1, 1, 0, 0x80, 250, // One configuration, 500 mA maximum
    9, 4, 0, 0, 1, 3, 0, 0, 0, // HID interface 0
    HID[0], HID[1], HID[2], HID[3], HID[4], HID[5], HID[6], HID[7], HID[8], 7, 5, 0x81, 3, 64, 0,
    10, // Interrupt IN, 10 ms interval
];

pub(super) const fn usb_string<const N: usize>(string: &str) -> [u8; N] {
    let mut descriptor = [0; N];
    descriptor[0] = N as u8;
    descriptor[1] = 3;
    let bytes = string.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        assert!(bytes[i].is_ascii());
        descriptor[2 + i * 2] = bytes[i];
        i += 1;
    }
    descriptor
}

const MANUFACTURER: [u8; 2 + USB_MANUFACTURER.len() * 2] = usb_string(USB_MANUFACTURER);
const PRODUCT: [u8; 2 + USB_PRODUCT.len() * 2] = usb_string(USB_PRODUCT);

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Request {
    Descriptor(&'static [u8], u16),
    Address(u8),
    GetConfiguration,
    Configure(bool),
    GetInterface,
    SetInterface,
    GetStatus(bool),
    SetHalt(bool),
    GetIdle,
    SetIdle(u8),
    GetReport(u16),
    SetReport,
    Stall,
}

pub(super) fn decode(setup: [u8; 8], configured: bool) -> Request {
    use Request::*;
    let [
        kind,
        request,
        value_lo,
        value_hi,
        index_lo,
        index_hi,
        length_lo,
        length_hi,
    ] = setup;
    let value = u16::from_le_bytes([value_lo, value_hi]);
    let index = u16::from_le_bytes([index_lo, index_hi]);
    let length = u16::from_le_bytes([length_lo, length_hi]);
    match (kind, request, value, index, length) {
        (0x80, 6, 0x0100, 0, 1..) => Descriptor(&DEVICE, length),
        (0x80, 6, 0x0200, 0, 1..) => Descriptor(&CONFIGURATION, length),
        (0x80, 6, 0x0300, 0, 1..) => Descriptor(&[4, 3, 0x09, 0x04], length),
        (0x80, 6, 0x0301, 0x0409, 1..) => Descriptor(&MANUFACTURER, length),
        (0x80, 6, 0x0302, 0x0409, 1..) => Descriptor(&PRODUCT, length),
        (0x81, 6, 0x2100, 0, 1..) => Descriptor(&HID, length),
        (0x81, 6, 0x2200, 0, 1..) => Descriptor(&REPORT_DESCRIPTOR, length),
        (0x00, 5, 0..=127, 0, 0) if !configured => Address(value_lo),
        (0x80, 8, 0, 0, 1) => GetConfiguration,
        (0x00, 9, 0..=1, 0, 0) => Configure(value != 0),
        (0x81, 10, 0, 0, 1) if configured => GetInterface,
        (0x01, 11, 0, 0, 0) if configured => SetInterface,
        (0x80, 0, 0, 0, 2) | (0x82, 0, 0, 0 | 0x80, 2) => GetStatus(false),
        (0x81, 0, 0, 0, 2) if configured => GetStatus(false),
        (0x82, 0, 0, 0x81, 2) if configured => GetStatus(true),
        (0x02, 1 | 3, 0, 0x81, 0) if configured => SetHalt(request == 3),
        (0xa1, 2, 0, 0, 1) if configured => GetIdle,
        (0x21, 10, _, 0, 0) if configured && value_lo == 0 => SetIdle(value_hi),
        (0xa1, 1, 0x0300, 0, 1..) if configured => GetReport(length),
        (0x21, 9, 0x0300, 0, length) if configured && usize::from(length) == REPORT_LEN => {
            SetReport
        }
        _ => Stall,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptors_agree_with_the_control_transport() {
        assert_eq!(&DEVICE[8..12], &[0x09, 0x12, 0x01, 0x00]);
        assert_eq!(usize::from(CONFIGURATION[2]), CONFIGURATION.len());
        assert_eq!(&CONFIGURATION[18..27], &HID);
        assert_eq!(&CONFIGURATION[27..], &[7, 5, 0x81, 3, 64, 0, 10]);
        assert_eq!(usize::from(HID[7]), REPORT_DESCRIPTOR.len());
        assert_eq!(
            REPORT_DESCRIPTOR,
            [
                6, 0x31, 0xff, 9, 1, 0xa1, 1, 0x15, 0, 0x26, 0xff, 0, 0x75, 8, 0x95, 64, 9, 2,
                0xb1, 2, 0xc0
            ]
        );
    }

    #[test]
    fn control_rejects_dual_speed_descriptors() {
        for kind in [6, 7] {
            assert_eq!(
                decode([0x80, 6, 0, kind, 0, 0, 64, 0], false),
                Request::Stall
            );
        }
    }

    #[test]
    fn only_unnumbered_feature_reports_use_the_control_transport() {
        let set = [0x21, 9, 0, 3, 0, 0, 64, 0];
        assert_eq!(decode(set, true), Request::SetReport);
        assert_eq!(decode(set, false), Request::Stall);
        for (index, value) in [(2, 1), (3, 2), (4, 1), (6, 63), (6, 65)] {
            let mut invalid = set;
            invalid[index] = value;
            assert_eq!(decode(invalid, true), Request::Stall);
        }
        assert_eq!(
            decode([0xa1, 1, 0, 3, 0, 0, 64, 0], true),
            Request::GetReport(64)
        );
    }
}
