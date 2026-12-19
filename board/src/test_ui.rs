use echolab::ui::{Event, Ui};

/// Probe the dependency's navigation because workspace feature unification can
/// enable its grouped menu even when this crate's live-player feature is off.
pub(crate) fn grouped_menu() -> bool {
    let mut ui = Ui::default();
    ui.input(Event::Rotate(1));
    ui.input(Event::Select);
    ui.rocker_event(Event::Next) == Event::Rotate(1)
}

pub(crate) fn sine_tone_card() -> Ui {
    let mut ui = Ui::default();
    ui.input(Event::Rotate(1));
    if grouped_menu() {
        ui.input(Event::Select);
    }
    ui
}

/// Leave the 15-second timeout active with its editor open in either menu.
pub(crate) fn timeout_editor() -> Ui {
    let mut ui = Ui::default();
    for event in [Event::Rotate(-1), Event::Select] {
        ui.input(event);
    }
    if grouped_menu() {
        ui.input(Event::Select);
    }
    ui.input(Event::Rotate(1));
    if grouped_menu() {
        ui.input(Event::Select);
        ui.input(Event::Select);
    }
    ui
}
