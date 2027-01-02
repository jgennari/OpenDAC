extern crate std;

use self::std::panic::{AssertUnwindSafe, catch_unwind};
use super::*;
use crate::peq::{Kind, Profile};
use crate::ui::Page;
use crate::ui::peq::{Id, Preset, Row, Rows, StorageOp, StorageRequest};

fn eq_ui() -> Ui {
    Ui {
        page: Page::Equalizer,
        ..Ui::default()
    }
}

fn parity(ui: &Ui) -> usize {
    let mut resident = Framebuffer::default();
    let mut captured = resident.clone();
    captured.bytes.fill(0xa5);
    let mut expected = 0;
    let mut actual = 0;
    render(&mut resident, ui, &mut || expected += 1);
    EqSnapshot::capture(ui)
        .unwrap()
        .render(&mut captured, &mut || actual += 1);
    assert_eq!(captured.bytes, resident.bytes, "screen {:?}", ui.peq.screen);
    assert_eq!(actual, expected, "screen {:?}", ui.peq.screen);
    expected
}

#[test]
fn eq_snapshot_applicability_and_independence() {
    let mut ui = Ui::default();
    assert!(EqSnapshot::capture(&ui).is_none());
    ui.page = Page::Equalizer;
    ui.asleep = true;
    assert!(EqSnapshot::capture(&ui).is_none());
    ui.asleep = false;

    let snapshot = EqSnapshot::capture(&ui).unwrap();
    let mut expected = Framebuffer::default();
    render(&mut expected, &ui, &mut || {});
    ui.peq.screen = Screen::Error;
    ui.peq.error = b"CHANGED AFTER CAPTURE";
    let mut changed = Framebuffer::default();
    render(&mut changed, &ui, &mut || {});
    assert_ne!(changed, expected);
    let mut actual = Framebuffer::default();
    for _ in 0..2 {
        snapshot.render(&mut actual, &mut || {});
        assert_eq!(actual, expected);
    }
}

#[test]
fn eq_snapshot_overview_status_curve_and_band_pages() {
    let mut ui = eq_ui();
    ui.peq.active.name = *b"Long equalizer profile name 1234";
    ui.peq.engine.trim = -239;
    for signal in [
        SignalState::Off,
        SignalState::On,
        SignalState::Dry,
        SignalState::Skip,
        SignalState::Error,
    ] {
        ui.peq.engine.signal = signal;
        ui.peq.engine.reason = b"Playback cannot use this profile, so it was skipped";
        for (clip, risk) in [(false, false), (true, false), (false, true), (true, true)] {
            ui.peq.engine.clip = clip;
            ui.peq.engine.risk = risk;
            for (focus, enabled, hint, reason_ms, preference_failed) in [
                (0, false, 0, 0, false),
                (0, true, 0, 0, false),
                (8, true, 0, 0, false),
                (2, true, 100, 0, false),
                (2, true, 100, 100, false),
                (5, true, 0, 0, true),
            ] {
                ui.peq.focus = focus;
                ui.peq.enabled = enabled;
                ui.peq.hint = hint;
                ui.peq.reason_ms = reason_ms;
                ui.peq.preference_failed = preference_failed;
                parity(&ui);
            }
        }
    }

    let samples = core::array::from_fn(|i| {
        [
            i16::MIN,
            -240,
            -120,
            -60,
            -61,
            0,
            60,
            61,
            120,
            240,
            i16::MAX,
        ][i % 11]
    });
    for screen in [Screen::Overview, Screen::Graph, Screen::Curve] {
        ui.peq.screen = screen;
        for curve in [None, Some(samples)] {
            ui.peq.curve = curve;
            for range in 0..3 {
                ui.peq.range = range;
                for (center, enabled, band_only, focus) in [
                    (0, true, false, 1),
                    (255, false, true, 1),
                    (62, false, false, 10),
                ] {
                    ui.peq.focus = if screen == Screen::Overview { 1 } else { focus };
                    ui.peq.slot = 9;
                    ui.peq.centers[9] = center;
                    ui.peq.band_only = band_only;
                    ui.peq.draft.bands[9] = Band {
                        kind: Kind::HighShelf,
                        hz: 20_000,
                        gain: -175,
                        enabled,
                        ..ui.peq.draft.bands[9]
                    };
                    assert_eq!(parity(&ui), if curve.is_some() { 10 } else { 2 });
                }
            }
        }
    }

    ui.peq.screen = Screen::Bands;
    for focus in 0..10 {
        ui.peq.focus = focus;
        assert_eq!(parity(&ui), 5);
    }
    ui.peq.screen = Screen::Inspector;
    for (slot, focus) in [(0, 0), (8, 4), (9, 7)] {
        ui.peq.slot = slot;
        ui.peq.focus = focus;
        assert_eq!(parity(&ui), 5);
    }
}

#[test]
fn eq_snapshot_selection_editing_and_prompt_pages() {
    let mut ui = eq_ui();
    for (screen, focus) in [
        (Screen::Sources, 2),
        (Screen::Preamp, 1),
        (Screen::Compare, 1),
        (Screen::Manage, 4),
        (Screen::Name, CHARS.len()),
    ] {
        ui.peq.screen = screen;
        ui.peq.focus = focus;
        ui.peq.name = [b'W'; 32];
        for enabled in [false, true] {
            ui.peq.enabled = enabled;
            ui.peq.engine.required = enabled.then_some(241);
            parity(&ui);
        }
    }
    ui.peq.screen = Screen::Number;
    for (field, value) in [
        (Field::Hz, 20_000),
        (Field::Q, 400),
        (Field::Gain, -125),
        (Field::Preamp, 0),
    ] {
        ui.peq.field = field;
        ui.peq.value = value;
        for live_preview in [false, true] {
            ui.peq.live_preview = live_preview;
            parity(&ui);
        }
    }
    ui.peq.field = Field::Kind;
    for initial in 0..3 {
        ui.peq.initial = initial;
        for value in 0..3 {
            ui.peq.value = value;
            parity(&ui);
        }
    }

    ui.peq.screen = Screen::Prompt;
    for action in [
        Action::Exit,
        Action::Apply,
        Action::Toggle,
        Action::Reset,
        Action::Delete,
        Action::Restore,
        Action::New,
        Action::Trim,
    ] {
        ui.peq.confirmation = action;
        for enabled in [false, true] {
            ui.peq.enabled = enabled;
            ui.peq.focus = ui.peq.prompt_choices().len() - 1;
            parity(&ui);
        }
    }
    ui.peq.confirmation = Action::Apply;
    ui.peq.focus = 1;
    for (valid, missing_preamp, dirty) in [
        (false, false, false),
        (true, true, false),
        (true, false, true),
    ] {
        ui.peq.candidate = Some(candidate(valid, missing_preamp));
        ui.peq.draft.preamp = if dirty { -10 } else { ui.peq.saved.preamp };
        parity(&ui);
    }
}

fn candidate(valid: bool, missing_preamp: bool) -> Preset {
    Preset {
        row: Row {
            id: Id::Imported(1),
            name: *b"A very long profile filename.txt",
            volume: *b"INT\0",
            valid,
        },
        profile: Profile::FLAT,
        original: None,
        missing_preamp,
        filters: 12,
        path: *b"Equalizer/This is a longer directory/long Long long filename.txt",
    }
}

#[test]
fn eq_snapshot_storage_presets_details_and_errors() {
    let mut ui = eq_ui();
    let row = candidate(true, false).row;
    ui.peq.screen = Screen::Presets;
    for source in [Source::BuiltIn, Source::Imported, Source::User] {
        let mut invalid = row;
        invalid.id = Id::Imported(2);
        invalid.name[2] = 0xfe;
        invalid.valid = false;
        ui.peq.rows = Rows {
            first: 1,
            count: 3,
            rejected: 7,
            scanning: true,
            rows: [Some(row), Some(invalid), None],
            ..Rows::default()
        };
        ui.peq.active = row;
        ui.peq.draft.preamp = -10;
        ui.peq.source = source;
        for focus in 0..4 {
            ui.peq.focus = focus;
            for idle in [0, 200, 1200, 3000, u16::MAX] {
                ui.peq.idle = idle;
                parity(&ui);
            }
        }
    }
    ui.peq.rows = Rows::default();
    ui.peq.focus = 0;
    assert_eq!(parity(&ui), 3);

    ui.peq.screen = Screen::Details;
    parity(&ui);
    for missing_preamp in [true, false] {
        ui.peq.candidate = Some(candidate(true, missing_preamp));
        for focus in 0..5 {
            ui.peq.focus = focus;
            parity(&ui);
        }
    }

    ui.peq.storage = Some(StorageRequest {
        token: 8,
        op: StorageOp::Delete(Id::User(1)),
    });
    assert_eq!(parity(&ui), 1);
    ui.peq.screen = Screen::Error;
    ui.peq.error = b"ERROR WHILE TRYING TO READ THE PROFILE FROM INTERNAL STORAGE";
    for (line, focus) in [(0, 1), (u16::MAX, 0)] {
        ui.peq.error_line = line;
        ui.peq.focus = focus;
        assert_eq!(parity(&ui), 2);
    }
    ui.peq.storage = None;
    parity(&ui);
}

#[test]
fn eq_snapshot_font_matches_resident_for_every_byte() {
    static BYTES: [u8; 256] = {
        let mut bytes = [0; 256];
        let mut i = 0;
        while i < bytes.len() {
            bytes[i] = i as u8;
            i += 1;
        }
        bytes
    };
    let mut ui = eq_ui();
    ui.peq.screen = Screen::Error;
    for start in 0..BYTES.len() {
        ui.peq.error = &BYTES[start..(start + 7).min(BYTES.len())];
        parity(&ui);
    }
    ui.peq.error = &[b'!'; 41];
    parity(&ui);
    ui.peq.error = &[b'!'; 128];
    parity(&ui);
}

#[test]
fn eq_snapshot_service_boundaries_match_partial_frames() {
    let mut ui = eq_ui();
    ui.peq.curve = Some(core::array::from_fn(|i| (i as i16 - 62) * 5));
    for screen in [
        Screen::Overview,
        Screen::Graph,
        Screen::Bands,
        Screen::Presets,
    ] {
        ui.peq.screen = screen;
        let snapshot = EqSnapshot::capture(&ui).unwrap();
        for boundary in 1..=parity(&ui) {
            let mut resident = Framebuffer::default();
            let mut captured = Framebuffer::default();
            let stop_at_boundary = |draw: &mut dyn FnMut(&mut dyn FnMut())| {
                let mut calls = 0;
                let result = catch_unwind(AssertUnwindSafe(|| {
                    draw(&mut || {
                        calls += 1;
                        assert_ne!(calls, boundary, "stop at service boundary");
                    })
                }));
                assert!(result.is_err());
            };
            stop_at_boundary(&mut |service| render(&mut resident, &ui, service));
            stop_at_boundary(&mut |service| snapshot.render(&mut captured, service));
            assert_eq!(captured, resident, "{screen:?} service call {boundary}");
        }
    }
}

#[test]
fn eq_snapshot_long_captions_keep_both_ends() {
    static NARROW: [u8; 128] = [b'!'; 128];
    static MIXED: [u8; 128] = {
        let mut bytes = [b' '; 128];
        let pattern = b"!. MW\0";
        let mut i = 0;
        while i < bytes.len() {
            bytes[i] = pattern[i % pattern.len()];
            i += 1;
        }
        bytes
    };
    let mut ui = eq_ui();
    for screen in [Screen::Error, Screen::Overview] {
        ui.peq.screen = screen;
        ui.peq.engine.signal = SignalState::Skip;
        ui.peq.reason_ms = 500;
        for bytes in [&NARROW, &MIXED] {
            for len in 38..=bytes.len() {
                ui.peq.error = &bytes[..len];
                ui.peq.engine.reason = &bytes[..len];
                for hint in [0, 500] {
                    ui.peq.hint = hint;
                    parity(&ui);
                }
            }
        }
    }
}

#[test]
fn eq_snapshot_saving_preserves_each_header() {
    let mut ui = eq_ui();
    ui.peq.storage = Some(StorageRequest {
        token: 8,
        op: StorageOp::Rename {
            id: Id::User(1),
            name: [b'W'; 32],
        },
    });
    ui.peq.active.name = [b'M'; 32];
    ui.peq.candidate = Some(candidate(true, true));
    ui.peq.confirmation = Action::Apply;
    ui.peq.slot = 9;
    ui.peq.source = Source::Imported;
    ui.peq.field = Field::Q;
    ui.peq.band_only = true;
    ui.peq.engine.required = Some(241);
    ui.peq.curve = Some([200; 124]);
    for screen in [
        Screen::Overview,
        Screen::Sources,
        Screen::Presets,
        Screen::Bands,
        Screen::Graph,
        Screen::Inspector,
        Screen::Curve,
        Screen::Number,
        Screen::Preamp,
        Screen::Compare,
        Screen::Manage,
        Screen::Name,
        Screen::Details,
        Screen::Prompt,
    ] {
        ui.peq.screen = screen;
        assert_eq!(parity(&ui), 1);
    }
}

#[test]
fn eq_snapshot_detaches_preset_rows_and_scroll_state() {
    let mut ui = eq_ui();
    ui.peq.screen = Screen::Presets;
    ui.peq.source = Source::Imported;
    ui.peq.active = candidate(true, false).row;
    ui.peq.rows = Rows {
        first: 65_533,
        count: u16::MAX,
        rows: [Some(ui.peq.active), None, Some(candidate(false, false).row)],
        ..Rows::default()
    };
    ui.peq.focus = usize::from(u16::MAX);
    ui.peq.idle = 1_400;
    let snapshot = EqSnapshot::capture(&ui).unwrap();
    let mut expected = Framebuffer::default();
    render(&mut expected, &ui, &mut || {});
    ui.peq.rows = Rows::default();
    ui.peq.focus = 0;
    ui.peq.idle = 0;
    let mut actual = Framebuffer::default();
    render(&mut actual, &ui, &mut || {});
    assert_ne!(actual, expected);
    snapshot.render(&mut actual, &mut || {});
    assert_eq!(actual, expected);
}

#[test]
fn eq_snapshot_marker_preserves_curve_pixels_at_each_byte_offset() {
    let mut ui = eq_ui();
    ui.peq.screen = Screen::Curve;
    ui.peq.curve = Some(core::array::from_fn(|i| if i % 2 == 0 { -90 } else { 90 }));
    for center in 0..128 {
        ui.peq.centers[0] = center;
        for (enabled, band_only) in [(true, false), (false, true), (false, false)] {
            ui.peq.draft.bands[0].enabled = enabled;
            ui.peq.band_only = band_only;
            parity(&ui);
        }
    }
}
