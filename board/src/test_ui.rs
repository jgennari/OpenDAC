use opendac::ui::{Event, Ui};

pub(crate) fn sine_tone_card() -> Ui {
    let mut ui = Ui::default();
    ui.input(Event::Rotate(1));
    ui.input(Event::Select);
    ui
}

/// Leave the 15-second timeout active with its editor open.
pub(crate) fn timeout_editor() -> Ui {
    let mut ui = Ui::default();
    for event in [
        Event::Rotate(-1),
        Event::Select,
        Event::Select,
        Event::Rotate(1),
        Event::Select,
        Event::Select,
    ] {
        ui.input(event);
    }
    ui
}
