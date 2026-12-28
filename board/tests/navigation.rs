//! Feed raw wheel captures through the shared menus and capture both OLED layouts.
use opendac::ui::{Framebuffer, Ui};
use opendac_board::controls::{Controls, Inputs};
use opendac_board::oled::{ADDRESS, StockProfile, Transport};

#[derive(Default)]
struct Capture(Vec<u8>);

impl Transport for Capture {
    type Error = core::convert::Infallible;

    fn write(&mut self, address: u8, packet: &[u8]) -> Result<(), Self::Error> {
        assert_eq!(address, ADDRESS);
        if packet[0] == 0x40 {
            self.0.extend_from_slice(&packet[1..]);
        }
        Ok(())
    }
}

fn screen(ui: &Ui) -> Vec<u8> {
    let mut frame = Framebuffer::default();
    ui.render(&mut frame);
    let mut low = Capture::default();
    let mut high = Capture::default();
    StockProfile::Pages0To3.flush(&mut low, &frame).unwrap();
    StockProfile::Pages2To5.flush(&mut high, &frame).unwrap();
    assert_eq!(low.0.len(), 512);
    assert_eq!(low.0, high.0);
    assert!(low.0.iter().any(|&b| b != 0));
    low.0
}

#[test]
fn wheel_stops_at_first_item_and_hold_back_restores_highlight() {
    let mut controls = Controls::default();
    let mut ui = Ui::default();
    let initial = screen(&ui);
    for (i, pins) in [0, 1, 3, 2, 0].into_iter().enumerate() {
        let input = Inputs::default().with_gpio2(pins << 14);
        controls.sample(i as u64 * 400, input, |e| ui.input(e));
    }
    assert_eq!(screen(&ui), initial);
    for (i, pins) in [2, 3, 1, 0].into_iter().enumerate() {
        let input = Inputs::default().with_gpio2(pins << 14);
        controls.sample(1700 + i as u64 * 75, input, |e| ui.input(e));
    }
    let highlighted = screen(&ui);
    assert_ne!(initial, highlighted);
    let mut sample = |t, wheel, ui: &mut Ui| {
        controls.sample(
            t,
            Inputs {
                wheel,
                ..Inputs::default()
            },
            |e| ui.input(e),
        );
    };
    for (t, wheel) in [(2000, true), (12000, true), (30000, false), (40000, false)] {
        sample(t, wheel, &mut ui);
    }
    assert_ne!(screen(&ui), highlighted);
    for (t, wheel) in [
        (50000, true),
        (60000, true),
        (600000, true),
        (630000, false),
        (640000, false),
    ] {
        sample(t, wheel, &mut ui);
    }
    assert_eq!(screen(&ui), highlighted);
}
