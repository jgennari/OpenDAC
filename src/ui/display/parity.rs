// 512-byte MSB-left references from the interface study and subsequent UI designs.

use super::*;
use crate::battery::{Battery, Supply};
use crate::ui::{Event::*, MusicFormat};
macro_rules! compare {
    ($f:expr,$name:literal) => {{
        let expected = include_bytes!(concat!("reference/", $name, ".mono"));
        let diff = $f
            .bytes
            .iter()
            .zip(expected)
            .map(|(a, b)| (a ^ b).count_ones())
            .sum::<u32>();
        assert_eq!(diff, 0, "{} differing pixels in {}", diff, $name);
    }};
}
fn player() -> Ui {
    let mut ui = Ui::standalone();
    let dir = Directory::Loaded {
        folders: 0,
        tracks: 12,
    };
    ui.set_card_status(dir);
    ui.input(Select);
    ui.input(Select);
    ui.take_library();
    ui.set_music_directory(dir, false, 1, 10);
    ui
}
const TRACKS: [&str; 4] = ["Northbound", "Midnight Train", "After the Last Ferry", ""];
#[test]
fn study_lists() {
    let mut ui = player();
    let mut f = Framebuffer::default();
    macro_rules! list {
        ($title:literal,$total:literal,$kind:ident,$rows:expr,$active:expr,$ref:literal) => {{
            ui.render_music_list_serviced(
                &mut f,
                $rows,
                MusicList {
                    parent: $title,
                    position: ui.music_index() as u32 + 1,
                    total: $total,
                    kinds: [MusicRow::$kind; 3],
                    active: $active,
                },
                &mut || {},
            );
            compare!(f, $ref);
        }};
    }
    list!(
        "Albums",
        4,
        Album,
        ["Daybreak", "Late Trains", "Nightfall", ""],
        None,
        "albums"
    );
    list!(
        "Artists",
        4,
        Artist,
        ["Ada Lane", "Joy Bell", "Lake Trio", ""],
        None,
        "artists"
    );
    list!(
        "SD Card",
        0,
        Folder,
        ["Albums", "Field Recordings", "Live", ""],
        None,
        "folders"
    );
    list!(
        "Late Trains",
        4,
        Track,
        [
            "Northbound",
            "After the Last Ferry - Live",
            "After the Last Ferry - Demo",
            ""
        ],
        None,
        "versions"
    );
    list!("Late Trains", 12, Track, TRACKS, None, "tracks");
    ui.input(Select);
    ui.take_music();
    ui.set_music_progress(65000, 212000);
    ui.input(Select);
    ui.input(Next);
    list!(
        "Late Trains",
        12,
        Track,
        ["Midnight Train", "After the Last Ferry", "Sunrise", ""],
        Some(0),
        "active"
    );
}
#[test]
fn study_playback() {
    let mut ui = player();
    ui.input(Select);
    ui.take_music();
    ui.set_music_progress(65000, 212000);
    ui.set_music_format(MusicFormat::Flac16);
    let mut f = Framebuffer::default();
    macro_rules! check {
        ($ref:literal) => {{
            ui.render_music_rows_serviced(&mut f, ["Midnight Train", "Joy Bell", "", ""], || {});
            compare!(f, $ref);
        }};
    }
    ui.input(WheelPress);
    ui.input(WheelPreview(6));
    check!("hold");
    ui.input(WheelRelease);
    ui.set_music_peaks([18432, 11151]);
    check!("playing");
    ui.input(WheelPress);
    ui.input(WheelPreview(6));
    check!("hold-meters");
    ui.input(WheelRelease);
    ui.input(Play);
    check!("paused");
    ui.input(Play);
    ui.volume_limit_index = 1;
    ui.input(Rotate(-100));
    check!("volume");
}

#[test]
fn study_cards_and_notices() {
    let mut ui = Ui::nano();
    ui.enable_music();
    ui.enable_usb();
    let mut f = Framebuffer::default();
    macro_rules! check {
        ($name:literal) => {{
            ui.render(&mut f);
            compare!(f, $name);
        }};
    }
    check!("player");
    ui.input(Select);
    check!("missing");
    ui.set_card_status(Directory::Loaded {
        folders: 1,
        tracks: 1,
    });
    // Nano uses a three-item pager and labels the folder browser Files.
    for (index, reference) in [
        (0, include_bytes!("reference/folders-card.mono")),
        (2, include_bytes!("reference/albums-card.mono")),
    ] {
        if index != 0 {
            ui.input(Rotate(2));
        }
        ui.render(&mut f);
        let mut expected = Framebuffer { bytes: *reference };
        if index == 0 {
            expected.fill(24, 9, 94, 10, false);
            ink(&mut expected, 24, 9, b"FILES", true, 2);
        }
        expected.fill(99, 0, 27, 5, false);
        expected.fill(99, 2, 6, 1, true);
        for i in 0..3 {
            if i == index {
                expected.fill(109 + 6 * i, 0, 5, 5, true);
            } else {
                expected.fill(110 + 6 * i, 2, 3, 1, true);
            }
        }
        assert_eq!(f.bytes, expected.bytes);
    }
    ui.input(Back);
    ui.input(Rotate(2));
    check!("usb-card");
    ui.input(Select);
    ui.input(Rotate(2));
    ui.input(Select);
    ui.set_usb_status(UsbMode::File, UsbStatus::Connected);
    check!("usb");
    ui.page = Page::Tool(Tool::Tone);
    ui.hz = 1000;
    ui.coarse = false;
    ui.live_tool = LiveTool::Playing;
    check!("tone");
}

#[test]
fn study_icons_match_original_bitmaps() {
    let icons = [
        Icon::Note,
        Icon::Folder,
        Icon::Disc,
        Icon::Artist,
        Icon::Play,
        Icon::Pause,
        Icon::Volume,
        Icon::Mute,
        Icon::Open,
        Icon::Sd,
        Icon::Wave,
        Icon::Usb,
        Icon::Sliders,
    ];
    let mut frame = Framebuffer::default();
    for (i, icon) in icons.into_iter().enumerate() {
        symbol(&mut frame, 3 + i * 9, 0, icon, 1);
        symbol(
            &mut frame,
            3 + i % 7 * 17,
            7 + i / 7 * 14,
            icon,
            if i < 7 { 2 } else { 1 },
        );
    }
    symbol(&mut frame, 111, 15, Icon::DiscLarge, 1);
    compare!(frame, "icons");
}

#[test]
fn usb_dac_matches_the_supplied_mockup() {
    let mut ui = Ui::nano();
    let mut frame = Framebuffer::default();
    ui.enable_usb();
    for event in [Rotate(2), Select, Rotate(1), Select] {
        ui.input(event);
    }
    ui.volume = 32;
    ui.set_usb_status(UsbMode::Dac, UsbStatus::Connected);
    ui.render(&mut frame);
    compare!(frame, "dac-connected");

    // L/R peaks first reach widths 50/42, then fall toward widths 44/34.
    for peaks in [[23_000, 16_400], [18_000, 10_600], [18_000, 10_600]] {
        assert!(ui.set_usb_dac_peaks(Some(peaks)));
    }
    ui.render(&mut frame);
    compare!(frame, "dac-streaming");

    ui.input(Rotate(-10));
    ui.render(&mut frame);
    compare!(frame, "dac-volume");
}

#[test]
fn usb_dac_errors_match_every_reference_pixel() {
    use crate::ui::{UsbDacCause, UsbDacError};
    let mut ui = Ui::nano();
    ui.enable_usb();
    for event in [Rotate(2), Select, Rotate(1), Select] {
        ui.input(event);
    }
    ui.volume = 32;
    ui.set_usb_dac_peaks(Some([32768; 2]));
    ui.input(Rotate(1));
    let mut frame = Framebuffer::default();
    macro_rules! check_error {
        ($cause:expr, $code:expr, $retry:expr, $name:literal) => {{
            ui.set_usb_dac_error(UsbDacError {
                cause: $cause,
                code: $code,
                retry: $retry,
            });
            ui.render(&mut frame);
            compare!(frame, $name);
        }};
    }
    check_error!(
        Some(UsbDacCause::RateUnsupported),
        Some(3),
        false,
        "dac-error-known"
    );
    check_error!(
        Some(UsbDacCause::ConnectionLost),
        None,
        false,
        "dac-error-cause"
    );
    check_error!(None, Some(12), true, "dac-error-code");
    frame.fill(0, 26, 72, 6, false);
    let without_retry = frame.clone();
    ui.set_usb_dac_error(UsbDacError {
        code: Some(12),
        ..Default::default()
    });
    ui.render(&mut frame);
    assert_eq!(frame, without_retry);
    check_error!(None, None, false, "dac-error-generic");
    ui.set_usb_status(UsbMode::Dac, UsbStatus::Connected);
    ui.volume = 32;
    ui.render(&mut frame);
    compare!(frame, "dac-connected");
}

const THREE_BARS: Battery = Battery {
    supply: Supply::Battery,
    level: Some(3),
    low: false,
    percent: None,
};
const CHARGING: Battery = Battery {
    supply: Supply::Charging,
    percent: Some(68),
    ..THREE_BARS
};
const FULL: Battery = Battery {
    supply: Supply::Full,
    level: Some(4),
    percent: Some(100),
    ..THREE_BARS
};
const USB_POWER: Battery = Battery {
    supply: Supply::Usb,
    level: None,
    ..THREE_BARS
};
const LOW: Battery = Battery {
    level: Some(0),
    low: true,
    percent: Some(10),
    ..THREE_BARS
};
const METADATA: [&str; 4] = ["Midnight Train", "Joy Bell", "", ""];

#[test]
fn battery_home_supply_states_match_the_design() {
    let mut ui = Ui::nano();
    ui.enable_music();
    ui.enable_usb();
    let mut frame = Framebuffer::default();
    assert!(ui.set_battery(THREE_BARS));
    ui.render(&mut frame);
    compare!(frame, "battery-home");
    assert!(ui.set_battery(CHARGING));
    ui.render(&mut frame);
    compare!(frame, "battery-browsing");
    assert!(!ui.set_battery(Battery {
        level: Some(4),
        percent: Some(92),
        ..CHARGING
    }));
    assert!(!ui.set_battery(Battery {
        level: None,
        ..CHARGING
    }));
    ui.render(&mut frame);
    compare!(frame, "battery-browsing");

    assert!(!ui.set_battery(Battery {
        level: None,
        percent: None,
        ..FULL
    }));
    ui.render(&mut frame);
    compare!(frame, "battery-home-full");
    assert!(!ui.set_battery(FULL));
    assert_eq!(ui.battery, Some(FULL));

    assert!(!ui.set_battery(USB_POWER));
    assert_eq!(ui.battery, Some(USB_POWER));
    ui.render(&mut frame);
    compare!(frame, "battery-home-usb");
    let mut expected = frame.clone();
    expected.fill(110, 0, 16, 7, false);
    battery::badge(&mut expected, Battery::default());
    assert!(ui.set_battery(Battery::default()));
    ui.render(&mut frame);
    assert_eq!(frame, expected);
}

fn replace_with_charging_badge(frame: &mut Framebuffer) {
    let charging_home = Framebuffer {
        bytes: *include_bytes!("reference/battery-browsing.mono"),
    };
    for y in 0..7 {
        for x in 110..126 {
            frame.set(x, y, charging_home.pixel(x, y));
        }
    }
}

fn check_page_battery(ui: &mut Ui) {
    let page = ui.page;
    // Start each page with no observation, then cover both distinct badge shapes.
    ui.battery = None;
    for (state, reference) in [
        (THREE_BARS, include_bytes!("reference/battery-home.mono")),
        (CHARGING, include_bytes!("reference/battery-browsing.mono")),
    ] {
        assert!(
            ui.set_battery(state),
            "{page:?} should redraw for {state:?}"
        );
        assert!(!ui.set_battery(state), "{page:?} redrew for the same state");
        let mut frame = Framebuffer::default();
        ui.render(&mut frame);
        let expected = Framebuffer { bytes: *reference };
        for y in 0..7 {
            for x in 110..126 {
                assert_eq!(
                    frame.pixel(x, y),
                    expected.pixel(x, y),
                    "{page:?} {state:?} at ({x}, {y})"
                );
            }
        }

        let mut serviced = Framebuffer::default();
        let mut calls = 0;
        if page == Page::Tool(Tool::Music) {
            ui.render_music_rows_serviced(&mut serviced, [""; 4], || calls += 1);
        } else {
            ui.render_during_playback(&mut serviced, &mut || calls += 1);
        }
        assert_eq!(serviced, frame, "{page:?} serviced rendering");
        if matches!(
            page,
            Page::Settings | Page::EditSetting | Page::Tool(Tool::Music)
        ) {
            assert!(calls >= 2, "{page:?} serviced audio {calls} times");
        }
    }
    assert!(
        !ui.set_battery(USB_POWER),
        "{page:?} redrew for the same badge"
    );
}

#[test]
fn battery_tools_menu_and_editors() {
    let mut ui = Ui::nano();
    ui.input(Rotate(1));
    ui.input(Select);
    for &tool in &Tool::ALL[1..1 + Ui::TOOLS_LEN] {
        assert_eq!(ui.page, Page::Tools);
        check_page_battery(&mut ui);
        ui.input(Select);
        assert_eq!(ui.page, Page::Tool(tool));
        check_page_battery(&mut ui);
        if tool == Tool::Waveform {
            ui.input(Select);
            assert_eq!(ui.page, Page::TuneWave);
            check_page_battery(&mut ui);
            ui.input(Back);
        }
        ui.input(Back);
        ui.input(Rotate(1));
    }
}

#[test]
fn auto_power_off_heading_fits_before_pager_and_battery() {
    let mut ui = Ui::nano();
    ui.set_battery(THREE_BARS);
    for event in [Rotate(2), Select, Rotate(1), Select] {
        ui.input(event);
    }
    let mut actual = Framebuffer::default();
    ui.render(&mut actual);
    let mut expected = Framebuffer::default();
    ink(&mut expected, 2, 0, b"AUTO POWER OFF", true, 1);
    for y in 0..7 {
        for x in 0..72 {
            assert_eq!(actual.pixel(x, y), expected.pixel(x, y), "({x}, {y})");
        }
    }
}

#[test]
fn battery_settings_menu_and_editors() {
    let mut ui = Ui::nano();
    ui.enable_music();
    ui.input(Rotate(2));
    ui.input(Select);
    for setting in 0..SETTINGS.len() {
        assert_eq!(ui.page, Page::Settings);
        assert_eq!(ui.setting, setting);
        check_page_battery(&mut ui);
        ui.input(Select);
        assert_eq!(
            ui.page,
            if setting == super::super::DISPLAY_SETTING {
                Page::DisplaySettings
            } else {
                Page::EditSetting
            }
        );
        check_page_battery(&mut ui);
        ui.input(Back);
        ui.input(Rotate(1));
    }
    assert_eq!(ui.setting, SETTINGS.len());
    check_page_battery(&mut ui);
}

#[test]
fn battery_library_root_and_usb_menu() {
    let mut ui = Ui::nano();
    ui.enable_music();
    ui.enable_usb();
    ui.set_card_status(Directory::Loaded {
        folders: 1,
        tracks: 1,
    });
    ui.input(Select);
    assert_eq!(ui.page, Page::Tool(Tool::Music));
    assert!(!ui.music_list_visible());
    check_page_battery(&mut ui);

    ui.input(Back);
    assert_eq!(ui.page, Page::Home);
    ui.input(Rotate(2));
    ui.input(Select);
    assert_eq!(ui.page, Page::Tool(Tool::Usb));
    check_page_battery(&mut ui);
    ui.input(Rotate(1));
    ui.input(Select);
    ui.set_usb_status(UsbMode::Dac, UsbStatus::Connected);
    ui.set_usb_dac_peaks(Some([32768, 8192]));
    check_page_battery(&mut ui);
    ui.input(WheelPreview(8));
    assert_eq!(ui.hold_preview_step(), 8);
    check_page_battery(&mut ui);
    ui.input(WheelPreview(0));
    ui.set_usb_dac_error(crate::ui::UsbDacError {
        cause: None,
        code: Some(123),
        retry: false,
    });
    check_page_battery(&mut ui);
}

#[test]
fn battery_library_matches_the_design() {
    let mut ui = player();
    ui.input(Select);
    ui.take_music();
    ui.set_music_progress(65_000, 212_000);
    ui.input(Select);
    ui.input(Next);
    assert_eq!(ui.music_index(), 2);
    assert!(ui.set_battery(THREE_BARS));
    let mut frame = Framebuffer::default();
    let render = |ui: &Ui, frame: &mut Framebuffer| {
        ui.render_music_list_serviced(
            frame,
            ["Midnight Train", "After the Last Ferry", "Sunrise", ""],
            MusicList {
                parent: "Late Trains",
                position: 3,
                total: 12,
                kinds: [MusicRow::Track; 3],
                active: Some(0),
            },
            &mut || {},
        );
    };
    render(&ui, &mut frame);
    compare!(frame, "battery-library");

    let mut expected = frame.clone();
    replace_with_charging_badge(&mut expected);
    assert!(ui.set_battery(CHARGING));
    render(&ui, &mut frame);
    assert_eq!(frame, expected);
}

fn battery_playing() -> Ui {
    let mut ui = player();
    ui.input(Select);
    ui.take_music();
    ui.set_music_progress(65_000, 212_000);
    ui.set_music_format(MusicFormat::Flac16);
    ui.set_music_peaks([20_000, 11_151]);
    ui
}

#[test]
fn charging_keeps_the_now_playing_marquee_at_the_same_position() {
    let mut ui = battery_playing();
    let mut frame = Framebuffer::default();
    let title = "The Night Train to the Northern Coast";
    let metadata = [title, "Joy Bell", "", ""];
    assert!(ui.set_battery(THREE_BARS));
    let tail = ui.music_overflow_pixels(title);
    assert!(tail > 0);
    ui.tick(1_200);
    assert!(ui.music_scroll_changed(title, 0));
    ui.render_music_rows_serviced(&mut frame, metadata, || {});
    let mut expected = frame.clone();
    replace_with_charging_badge(&mut expected);

    assert!(ui.set_battery(CHARGING));
    assert_eq!(ui.music_overflow_pixels(title), tail);
    ui.render_music_rows_serviced(&mut frame, metadata, || {});
    assert_eq!(frame, expected);
}

#[test]
fn battery_playing_and_low_warning_match_the_design() {
    let mut ui = battery_playing();
    let mut frame = Framebuffer::default();
    assert!(ui.set_battery(THREE_BARS));
    ui.render_music_rows_serviced(&mut frame, METADATA, || {});
    compare!(frame, "battery-playing");

    assert!(ui.set_battery(LOW));
    ui.render_music_rows_serviced(&mut frame, METADATA, || {});
    compare!(frame, "battery-low");

    assert!(ui.set_battery(THREE_BARS));
    ui.render_music_rows_serviced(&mut frame, METADATA, || {});
    compare!(frame, "battery-playing");
    assert_eq!(ui.music_playing_index(), Some(1));
}

#[test]
fn battery_observations_gate_percentage_and_low_warning_on_valid_cell_data() {
    let mut ui = Ui::nano();
    assert!(ui.set_battery(FULL));
    assert!(ui.set_battery(Battery { level: None, ..LOW }));
    assert_eq!(ui.battery, Some(Battery::default()));
    assert!(!ui.set_battery(Battery::default()));

    assert!(ui.set_battery(Battery {
        supply: Supply::Usb,
        ..LOW
    }));
    assert_eq!(ui.battery, Some(USB_POWER));
    assert!(!ui.set_battery(USB_POWER));
}

#[test]
fn battery_transitions_keep_playback_and_settings_navigation_live() {
    let mut ui = battery_playing();
    let mut frame = Framebuffer::default();
    assert!(ui.set_battery(Battery {
        percent: None,
        ..LOW
    }));
    ui.render_music_rows_serviced(&mut frame, METADATA, || {});
    let mut expected = Framebuffer {
        bytes: *include_bytes!("reference/battery-low.mono"),
    };
    expected.fill(99, 10, 29, 5, false);
    assert_eq!(frame, expected);
    assert!(ui.set_battery(USB_POWER));
    assert!(ui.music_now_playing());
    assert_eq!(ui.take_music(), None);
    assert_eq!(ui.music_playing_index(), Some(1));
    assert_eq!(ui.transport(), Some(Transport::Playing));

    // Return to browsing and Home, then edit Auto Power Off while the queue keeps playing.
    for event in [Select, Back, Back, Back] {
        ui.input(event);
    }
    assert_eq!(ui.page, Page::Home);
    for event in [Rotate(2), Select, Rotate(1), Select] {
        ui.input(event);
    }
    assert_eq!(ui.page, Page::EditSetting);
    assert!(ui.music_playback_open());
    assert!(!ui.set_battery(FULL));
    compare_settings_snapshot(&ui);
    ui.input(Back);
    ui.input(Back);
    ui.input(Back);
    assert!(ui.music_now_playing());
    assert!(ui.set_battery(THREE_BARS));
    ui.render_music_rows_serviced(&mut frame, METADATA, || {});
    compare!(frame, "battery-playing");
}

#[test]
fn battery_updates_keep_home_selection_and_respect_sleep() {
    let mut ui = Ui::nano();
    ui.enable_usb();
    ui.input(Rotate(1));
    assert_eq!(ui.home_item(), HomeItem::Tools);
    assert!(ui.set_battery(THREE_BARS));
    assert!(ui.set_battery(USB_POWER));
    assert_eq!(ui.home_item(), HomeItem::Tools);
    assert!(!ui.set_battery(USB_POWER));

    ui.timeout_index = 1;
    ui.tick(15_000);
    assert!(ui.asleep());
    assert!(!ui.set_battery(CHARGING));
    assert!(ui.asleep());
    ui.input(Select);
    assert_eq!(ui.page, Page::Home);
    assert_eq!(ui.home_item(), HomeItem::Tools);
    assert!(!ui.asleep());
    assert!(!ui.set_battery(CHARGING));
}

#[test]
fn settings_service_audio_while_preserving_pixels() {
    let mut ui = Ui::nano();
    ui.enable_music();
    ui.enable_usb();
    assert!(ui.set_battery(THREE_BARS));
    for event in [
        Rotate(3),
        Select,
        Select,
        Back,
        Rotate(1),
        Select,
        Back,
        Rotate(3),
        Select,
        Rotate(2),
        Back,
        Rotate(1),
        Select,
        Rotate(i32::MAX),
        Rotate(i32::MIN),
    ] {
        ui.input(event);
        let mut expected = Framebuffer::default();
        ui.render(&mut expected);
        let mut frame = Framebuffer::default();
        let mut calls = 0;
        ui.render_during_playback(&mut frame, &mut || calls += 1);
        assert_eq!(frame, expected);
        assert!(calls >= 2, "{:?} serviced audio {calls} times", ui.page);
    }
    assert_eq!(ui.page, Page::EditSetting);
}

#[test]
fn fixed_volume_label_excludes_unused_marquee_buffer() {
    let mut buffer = [0; 24];
    assert_eq!(percent_label(0, &mut buffer), b"0%");
    assert_eq!(percent_label(100, &mut buffer), b"100%");
}

fn compare_settings_snapshot(ui: &Ui) {
    let snapshot = SettingsSnapshot::capture(ui).expect("visible Settings page");
    let mut resident = Framebuffer::hello();
    let mut rendered = Framebuffer::hello();
    let mut resident_calls = 0;
    let mut snapshot_calls = 0;
    ui.render_during_playback(&mut resident, &mut || resident_calls += 1);
    snapshot.render(&mut rendered, &mut || snapshot_calls += 1);
    assert_eq!(
        rendered,
        resident,
        "{:?}, setting {}, edit {}, step {}, hold {}",
        ui.page,
        ui.setting,
        ui.setting_edit,
        ui.nav_scroll_step(),
        ui.hold_preview_step()
    );
    assert_eq!(snapshot_calls, resident_calls, "{:?}", ui.page);
}

#[test]
fn settings_snapshot_cards_match_resident_through_marquee() {
    for (nano, library, eq) in [
        (false, false, false),
        (true, false, false),
        (true, false, true),
        (true, true, false),
        (true, true, true),
    ] {
        let mut ui = if nano { Ui::nano() } else { Ui::default() };
        if library {
            ui.enable_music();
        }
        ui.peq.available = eq;
        ui.page = Page::Settings;
        for setting in 0..ui.settings_len() {
            ui.setting = setting;
            ui.peq.active.name = *b"MMM WIDE EQ PRESET 1234567890123";
            for active in [false, true] {
                ui.peq.enabled = active;
                ui.rebuild_accepted = active;
                for step in 0..=120 {
                    ui.nav_scroll_ms = 718 + step * 32;
                    compare_settings_snapshot(&ui);
                }
            }
        }
    }

    let mut ui = Ui::nano();
    ui.enable_music();
    ui.page = Page::Settings;
    ui.setting = ui.display_setting();
    ui.input(Select);
    for right in [false, true] {
        ui.wheel_right = right;
        for battery in [
            None,
            Some(Battery::default()),
            Some(LOW),
            Some(THREE_BARS),
            Some(USB_POWER),
        ] {
            ui.battery = battery;
            for step in [0, 1, 6, 10] {
                ui.wheel_preview = step;
                compare_settings_snapshot(&ui);
            }
        }
    }
}

#[test]
fn settings_snapshot_editors_match_resident_for_every_choice() {
    let mut ui = Ui::nano();
    ui.enable_music();
    for (setting, (_, values)) in SETTINGS.iter().enumerate() {
        if setting == ui.display_setting() {
            ui.page = Page::EditWheelPosition;
        } else {
            ui.page = Page::EditSetting;
        }
        ui.setting = setting;
        let count = match setting {
            super::super::FIXED_VOLUME => 101,
            super::super::DISPLAY_SETTING => 2,
            _ => values.len(),
        };
        for cursor in 0..count {
            ui.setting_edit = cursor;
            for battery in [None, Some(CHARGING), Some(THREE_BARS)] {
                ui.battery = battery;
                for step in [0, 7] {
                    ui.wheel_preview = step;
                    compare_settings_snapshot(&ui);
                }
            }
        }
    }
}

#[test]
fn settings_snapshot_owns_captured_content_and_rejects_other_screens() {
    let (snapshot, resident) = {
        let mut ui = Ui::default();
        assert!(SettingsSnapshot::capture(&ui).is_none());
        ui.page = Page::Settings;
        ui.peq.available = true;
        ui.peq.enabled = true;
        ui.peq.active.name[..5].copy_from_slice(b"LOCAL");
        ui.setting = super::super::EQUALIZER_SETTING;
        ui.live_tool = LiveTool::Playing;
        ui.wheel_preview = 10;
        compare_settings_snapshot(&ui);
        let snapshot = SettingsSnapshot::capture(&ui).unwrap();
        let mut resident = Framebuffer::default();
        ui.render_during_playback(&mut resident, &mut || {});

        assert!(ui.open_equalizer());
        assert!(SettingsSnapshot::capture(&ui).is_none());
        ui.peq.active.name.fill(b'M');
        ui.page = Page::Settings;
        ui.asleep = true;
        assert!(SettingsSnapshot::capture(&ui).is_none());
        (snapshot, resident)
    };

    let mut rendered = Framebuffer::hello();
    snapshot.render(&mut rendered, &mut || {});
    assert_eq!(rendered, resident);
}
