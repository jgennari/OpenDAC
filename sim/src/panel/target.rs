use super::*;
use crate::device::Status;
use opendac::device_protocol::{FLAG_AUDIO_AVAILABLE, FLAG_OLED_HEALTHY};

const SELECTOR: [f32; 4] = [108., BUTTON_Y, 160., 34.];
const MENU: [f32; 4] = [108., BUTTON_Y + 40., 252., 87.];
const EMULATOR: [f32; 4] = [114., MENU[1] + 6., 240., 35.];
const DEVICE: [f32; 4] = [114., MENU[1] + 45., 240., 35.];
#[cfg(not(target_arch = "wasm32"))]
const OPEN_FIRMWARE: [f32; 4] = [932., BUTTON_Y, 132., 34.];
const INK: u32 = 0x263646;
const MUTED: u32 = 0x535e69;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Target {
    pub device_selected: bool,
    pub available: bool,
    pub open: bool,
    pub status: Option<Status>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TargetHit {
    Toggle,
    Emulator,
    #[cfg(not(target_arch = "wasm32"))]
    OpenFirmware,
    Device,
}

pub fn target_hit((x, y): (f32, f32), target: Target) -> Option<TargetHit> {
    let inside = |[left, top, width, height]: [f32; 4]| {
        (left..left + width).contains(&x) && (top..top + height).contains(&y)
    };
    #[cfg(not(target_arch = "wasm32"))]
    if !target.device_selected && !target.open && inside(OPEN_FIRMWARE) {
        return Some(TargetHit::OpenFirmware);
    }
    if inside(SELECTOR) {
        Some(TargetHit::Toggle)
    } else if target.open && inside(EMULATOR) {
        Some(TargetHit::Emulator)
    } else if target.open && target.available && inside(DEVICE) {
        Some(TargetHit::Device)
    } else {
        None
    }
}

impl Panel {
    pub fn draw_target(&self, image: Pixmap, target: Target) -> Pixmap {
        let mut c = Canvas { image, ..self.0 };
        let font = &self.1;
        c.label(font, "Target", (56., HEADER_Y + 5.), 13., MUTED, false);
        let (fill, border) = if target.open {
            (0xf0f5fc, 0x7591b0)
        } else {
            (0xffffff, 0xc3ccd7)
        };
        c.desktop_shape(&rounded(SELECTOR, 8.), border);
        let [x, y, w, h] = SELECTOR;
        c.desktop_shape(&rounded([x + 1., y + 1., w - 2., h - 2.], 7.), fill);
        c.label(
            font,
            if target.device_selected {
                "Connected Device"
            } else {
                "Emulator"
            },
            (121., HEADER_Y + 5.),
            14.,
            INK,
            false,
        );
        let (edge, point) = if target.open {
            (HEADER_Y + 2., HEADER_Y - 3.)
        } else {
            (HEADER_Y - 3., HEADER_Y + 2.)
        };
        c.desktop_mark(&[(245., edge), (250., point), (255., edge)], MUTED);

        let (status, dot, wash, text) = match (target.device_selected, target.available) {
            (true, true) => ("USB connected", 0x18745e, 0xe2f2eb, 0x185344),
            (false, true) if cfg!(target_arch = "wasm32") => {
                ("WebHID available", 0x18745e, 0xe2f2eb, 0x185344)
            }
            (false, false) if cfg!(target_arch = "wasm32") => {
                ("WebHID unavailable", 0x788492, 0xeaedf1, MUTED)
            }
            (false, true) => ("Nano available", 0x18745e, 0xe2f2eb, 0x185344),
            (true, false) => ("USB disconnected", 0xa26327, 0xf6ebdc, 0x784514),
            (false, false) => ("Nano disconnected", 0x788492, 0xeaedf1, MUTED),
        };
        let mut x = 280.;
        let mut pill = |label: &str, dot, wash, text| {
            let width = label
                .chars()
                .map(|ch| font.metrics(ch, 12.).advance_width)
                .sum::<f32>()
                + 33.;
            c.desktop_shape(&rounded([x, HEADER_Y - 13., width, 26.], 13.), wash);
            c.desktop_shape(
                &PathBuilder::from_circle(x + 13., HEADER_Y, 3.5).unwrap(),
                dot,
            );
            c.label(font, label, (x + 23., HEADER_Y + 4.), 12., text, false);
            x += width + 8.;
        };
        pill(status, dot, wash, text);
        match target.status {
            Some(Status::Connected(flags)) if target.available => {
                for (flag, label) in [
                    (FLAG_OLED_HEALTHY, "OLED unavailable"),
                    (FLAG_AUDIO_AVAILABLE, "Audio unavailable"),
                ] {
                    if flags & flag == 0 {
                        pill(label, 0xa26327, 0xf6ebdc, 0x784514);
                    }
                }
            }
            Some(Status::Message(message)) => pill(message, 0x788492, 0xeaedf1, MUTED),
            _ => {}
        }

        #[cfg(not(target_arch = "wasm32"))]
        if !target.device_selected && !target.open {
            c.desktop_shape(&rounded(OPEN_FIRMWARE, 8.), 0x263646);
            c.label(
                font,
                "Open firmware…",
                (944., HEADER_Y + 5.),
                14.,
                0xffffff,
                false,
            );
        }

        if target.open {
            c.desktop_shape(&rounded([107., MENU[1] + 3., 254., 87.], 10.), 0x353e4b);
            c.desktop_shape(&rounded(MENU, 9.), 0xc3ccd7);
            c.desktop_shape(&rounded([109., MENU[1] + 1., 250., 85.], 8.), 0xffffff);
            for (bounds, name, selected, enabled) in [
                (EMULATOR, "Emulator", !target.device_selected, true),
                (
                    DEVICE,
                    "Connected Device",
                    target.device_selected,
                    target.available,
                ),
            ] {
                let [x, y, _, _] = bounds;
                let ink = if enabled { INK } else { MUTED };
                if selected {
                    c.desktop_shape(&rounded(bounds, 5.), 0xeaf0f8);
                    c.desktop_mark(
                        &[(x + 10., y + 18.), (x + 14., y + 22.), (x + 21., y + 14.)],
                        ink,
                    );
                }
                c.label(font, name, (x + 29., y + 22.), 14., ink, false);
                if !enabled {
                    c.label(font, "Unavailable", (x + 158., y + 22.), 12., MUTED, false);
                }
            }
        }
        c.image
    }
}

impl Canvas {
    fn desktop_mark(&mut self, points: &[(f32, f32); 3], ink: u32) {
        let transform = self.transform;
        self.transform = Transform::from_scale(self.scale as f32, self.scale as f32);
        self.line(points[0], points[1], 1.5, ink);
        self.line(points[1], points[2], 1.5, ink);
        self.transform = transform;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_selection_requires_an_open_menu_and_usb_availability() {
        let selector = (130., 30.);
        let emulator = (130., 85.);
        let nano = (130., 124.);
        let mut target = Target::default();
        assert_eq!(target_hit(selector, target), Some(TargetHit::Toggle));
        assert_eq!(target_hit(emulator, target), None);
        assert_eq!(target_hit(nano, target), None);
        target.open = true;
        assert_eq!(target_hit(emulator, target), Some(TargetHit::Emulator));
        assert_eq!(target_hit(nano, target), None);
        target.available = true;
        assert_eq!(target_hit(nano, target), Some(TargetHit::Device));
        assert_eq!(target_hit((130., 105.), target), None);
        target.open = false;
        assert_eq!(target_hit(nano, target), None);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn firmware_picker_hit_is_reserved_for_emulator_mode() {
        let button = (998., 32.);
        let target = Target::default();
        assert_eq!(target_hit(button, target), Some(TargetHit::OpenFirmware));
        assert_eq!(
            target_hit(
                button,
                Target {
                    open: true,
                    ..target
                }
            ),
            None
        );
        assert_eq!(
            target_hit(
                button,
                Target {
                    device_selected: true,
                    ..target
                }
            ),
            None
        );
    }

    #[test]
    fn hardware_warnings_follow_usb_and_fit_before_loader_errors() {
        let panel = Panel::new(1, Orientation::default());
        let device = panel.draw_nano(&Framebuffer::default(), 0, None, true, Loader::QueueFailed);
        let draw = |flags| {
            panel.draw_target(
                device.clone(),
                Target {
                    device_selected: true,
                    available: true,
                    open: false,
                    status: Some(Status::Connected(flags)),
                },
            )
        };
        let healthy = draw(FLAG_AUDIO_AVAILABLE | FLAG_OLED_HEALTHY);
        let both = draw(0);
        let sample = |image: &Pixmap, x| image.pixel(x, HEADER_Y as u32 - 9);
        assert_eq!(sample(&both, 320), sample(&healthy, 320));
        for flag in [FLAG_AUDIO_AVAILABLE, FLAG_OLED_HEALTHY] {
            let one = draw(flag);
            assert_ne!(sample(&one, 460), sample(&healthy, 460));
            assert_eq!(sample(&one, 620), sample(&healthy, 620));
        }
        assert_ne!(sample(&both, 620), sample(&healthy, 620));
        assert_eq!(sample(&both, 710), sample(&healthy, 710));
    }

    #[test]
    fn menu_overlays_each_device_orientation_at_render_scale() {
        for orientation in [Orientation::WheelLeft, Orientation::WheelRight] {
            let panel = Panel::new(2, orientation);
            let device = panel.draw_nano(&Framebuffer::default(), 0, None, false, Loader::Ready);
            let default = panel.draw_target(device.clone(), Target::default());
            let open = panel.draw_target(
                device,
                Target {
                    open: true,
                    ..Target::default()
                },
            );
            assert_eq!(open.pixel(600, 40), default.pixel(600, 40));
            assert_ne!(open.pixel(300, 180), default.pixel(300, 180));
            assert_eq!(open.pixel(1100, 400), default.pixel(1100, 400));
        }
    }
}
