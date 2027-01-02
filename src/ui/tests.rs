use super::display::{StudyIcon, study_ink, study_symbol, study_width};
use super::*;
use Event::*;

fn focus_tool(ui: &mut Ui, position: i32) {
    for event in [Rotate(1), Select, Rotate(position - 1)] {
        ui.input(event);
    }
}

fn focus_timeout(ui: &mut Ui) {
    ui.input(Rotate(i32::MAX));
    ui.input(Select);
}

fn commit_timeout(ui: &mut Ui) {
    focus_timeout(ui);
    for event in [Select, Rotate(1), Select] {
        ui.input(event);
    }
}

#[test]
fn usb_modes_change_on_select_and_back_restores_usb_control() {
    let mut ui = Ui::nano();
    assert_eq!(ui.tool(), Tool::Music);
    assert_eq!(ui.usb_mode(), UsbMode::Control);
    assert_eq!(ui.take_usb_request(), None);
    ui.nano_input(Rotate(2));
    assert_eq!(ui.tool(), Tool::Screen);
    ui.enable_usb();
    ui.nano_input(Previous);
    assert_eq!(ui.tool(), Tool::Usb);
    assert_eq!(ui.nano_input(Play), None);
    ui.nano_input(Select);
    assert_eq!(ui.page, Page::Tool(Tool::Usb));
    ui.nano_input(Select);
    assert_eq!(ui.page, Page::UsbStatus);
    assert_eq!(ui.usb_mode(), UsbMode::Control);
    assert_eq!(ui.take_usb_request(), Some(UsbMode::Control));
    assert_eq!(ui.take_usb_request(), None);
    ui.set_usb_status(UsbMode::Control, UsbStatus::Connected);
    ui.nano_input(Back);
    assert_eq!(ui.usb.status, UsbStatus::Connected);

    ui.nano_input(Next);
    assert_eq!(ui.usb_mode(), UsbMode::Control);
    assert_eq!(ui.take_usb_request(), None);
    ui.nano_input(Select);
    assert_eq!(ui.usb_mode(), UsbMode::Dac);
    assert_eq!(ui.take_usb_request(), Some(UsbMode::Dac));
    ui.set_usb_status(UsbMode::Control, UsbStatus::Error);
    assert_eq!(ui.usb.status, UsbStatus::Waiting);
    ui.set_usb_status(UsbMode::Dac, UsbStatus::Active);
    assert_eq!(ui.usb.status, UsbStatus::Active);
    assert_eq!(ui.nano_input(Play), None);
    assert_eq!(ui.page, Page::Tool(Tool::Usb));
    assert_eq!(ui.usb_mode(), UsbMode::Control);

    ui.nano_input(Rotate(i32::MAX));
    ui.nano_input(Select);
    assert_eq!(ui.usb_mode(), UsbMode::File);
    ui.set_usb_mode(UsbMode::Control);
    assert_eq!(ui.page, Page::Tool(Tool::Usb));
    assert_eq!(ui.take_usb_request(), None);
    ui.nano_input(Back);
    assert_eq!((ui.page, ui.tool()), (Page::Home, Tool::Usb));
    ui.nano_input(Select);
    ui.nano_input(Select);
    assert_eq!(ui.usb_mode(), UsbMode::File);
    ui.nano_input(Back);
    assert_eq!(ui.usb_mode(), UsbMode::Control);
    assert_eq!(ui.page, Page::Tool(Tool::Usb));
}

#[test]
fn usb_control_labels_fit_the_oled_card() {
    let mut ui = Ui::nano();
    ui.enable_usb();
    ui.nano_input(Rotate(2));
    assert_eq!(ui.tool(), Tool::Usb);
    ui.nano_input(Select);

    let mut actual = Framebuffer::default();
    ui.render(&mut actual);
    assert_study_frame(&actual, 0xed7c9161);
}

#[test]
fn home_starts_at_player_and_rocker_follows_the_shared_tool_order() {
    let mut nano = Ui::nano();
    let mut frame = Framebuffer::default();
    nano.render(&mut frame);
    assert_study_frame(&frame, 0x658f66ad);

    let mut simulator = Ui::default();
    for ui in [&mut nano, &mut simulator] {
        assert_eq!(ui.nano_input(Previous), None);
        for item in [HomeItem::Player, HomeItem::Tools, HomeItem::Settings] {
            assert_eq!((ui.page, ui.home_item(), ui.hz()), (Page::Home, item, 440));
            assert_eq!(ui.nano_input(Next), None);
        }
        assert_eq!(ui.home_item(), HomeItem::Settings);

        ui.nano_input(Previous);
        ui.nano_input(Select);
        assert_eq!(ui.nano_input(Previous), None);
        for tool in [
            Tool::Tone,
            Tool::Notes,
            Tool::Waveform,
            Tool::Noise,
            Tool::Sweep,
            Tool::Stereo,
            Tool::Bench,
        ] {
            assert_eq!((ui.page, ui.tool(), ui.hz()), (Page::Tools, tool, 440));
            assert_eq!(ui.nano_input(Next), None);
        }
        assert_eq!(ui.tool(), Tool::Bench);
        assert_eq!(ui.nano_input(Previous), None);
        assert_eq!(ui.tool(), Tool::Stereo);
    }
}

#[test]
fn nano_music_renders_offline_and_back_keeps_music_highlighted() {
    let mut ui = Ui::nano();
    assert_eq!(ui.nano_input(Select), None);
    assert_eq!(ui.page, Page::Tool(Tool::Music));

    let mut frame = Framebuffer::default();
    ui.render(&mut frame);
    assert_study_frame(&frame, 0xbb40c5c0);
    ui.render_with_title(&mut frame, "Track.wav");
    assert_study_frame(&frame, 0xbb40c5c0);

    for event in [Rotate(1), Play, Select, Export] {
        assert_eq!(ui.nano_input(event), None);
        assert_eq!(ui.take_music(), None);
        assert_eq!(ui.take_library(), None);
        assert_eq!(ui.page, Page::Tool(Tool::Music));
    }
    assert_eq!(ui.nano_input(Back), None);
    assert_eq!((ui.page, ui.tool()), (Page::Home, Tool::Music));
}

#[test]
fn nano_play_returns_the_selected_signal_from_home_and_the_tool() {
    use Signal::*;
    for (position, initial, change, expected) in [
        (1, Sine(440), 3, Sine(443)),
        (2, Sine(440), 1, Sine(466)),
        (3, Square(440), 1, Triangle(440)),
        (4, White, 2, Brown),
        (5, Linear, 1, Log),
        (6, Left, 3, AntiPhase),
        (7, BenchTest, 0, BenchTest),
    ] {
        let mut ui = Ui::nano();
        focus_tool(&mut ui, position);
        assert_eq!(ui.nano_input(Play), Some(initial));
        assert_eq!(
            initial.frames(),
            crate::SAMPLE_RATE
                * match initial {
                    BenchTest => 30,
                    Linear | Log => 10,
                    _ => 2,
                }
        );
        if initial == BenchTest {
            ui.nano_input(Back);
        }
        for event in [Select, Rotate(change)] {
            assert_eq!(ui.nano_input(event), None);
        }
        assert_eq!(ui.nano_input(Play), Some(expected));
        assert_eq!(ui.take_play(), None);
        assert_eq!(ui.nano_input(Back), None);
        assert_eq!(ui.page, ui.tool_list());
    }

    let mut ui = Ui::nano();
    focus_tool(&mut ui, 3);
    ui.nano_input(Select);
    ui.nano_input(Rotate(2));
    ui.nano_input(Select);
    ui.nano_input(Rotate(5));
    assert_eq!(ui.nano_input(Play), Some(Saw(445)));
    ui.nano_input(Back);
    assert_eq!(ui.page, Page::Tool(Tool::Waveform));
}

#[test]
fn screen_timeout_has_no_tone_readout_or_signal_requests() {
    for mut ui in [Ui::nano(), Ui::default()] {
        focus_timeout(&mut ui);
        assert_eq!(ui.tool(), Tool::Screen);
        for page in [Page::Settings, Page::EditSetting] {
            assert_eq!(ui.page, page);
            let mut before = Framebuffer::default();
            ui.render(&mut before);
            ui.set_hz(1000);
            let mut after = Framebuffer::default();
            ui.render(&mut after);
            assert_eq!(after, before);
            for event in [Play, Export, Next, Previous] {
                assert!(!ui.tunes_in_place(event));
                ui.input(event);
                assert_eq!(ui.take_play(), None);
                assert_eq!(ui.take_export(), None);
                assert_eq!(ui.hz(), 1000);
            }
            ui.input(Select);
            assert_eq!(ui.take_play(), None);
        }
    }
}

#[test]
fn first_nano_play_after_timeout_only_wakes_the_screen() {
    let mut ui = Ui::nano();
    commit_timeout(&mut ui);
    for event in [Back, Rotate(-1), Select, Select] {
        ui.input(event);
    }
    assert_eq!(ui.page, Page::Tool(Tool::Tone));
    ui.tick(15_000);
    assert!(ui.asleep());
    assert_eq!(ui.nano_input(Play), None);
    assert!(!ui.asleep());
    assert_eq!(ui.nano_input(Play), Some(Signal::Sine(440)));
}

#[test]
fn settings_stop_at_both_ends_with_and_without_library() {
    for library in [false, true] {
        let mut ui = Ui::default();
        if library {
            ui.enable_music();
        }
        focus_timeout(&mut ui);
        assert_eq!(ui.page, Page::Settings);
        ui.nano_input(Previous);
        assert_eq!(ui.setting, 0);
        ui.input(Rotate(i32::MAX));
        assert_eq!(ui.setting, ui.settings_len() - 1);
        ui.nano_input(Next);
        assert_eq!(ui.setting, ui.settings_len() - 1);
        ui.input(Rotate(i32::MIN));
        assert_eq!(ui.setting, 0);
    }
}

#[test]
fn menus_clamp_large_rotations_and_back_preserves_focus() {
    let mut ui = Ui::default();
    ui.input(Rotate(1));
    ui.input(Rotate(i32::MAX));
    assert_eq!((ui.page, ui.home_item()), (Page::Home, HomeItem::Settings));
    ui.input(Select);
    assert_eq!(ui.page, Page::Settings);
    ui.input(Back);
    assert_eq!((ui.page, ui.home_item()), (Page::Home, HomeItem::Settings));

    ui.input(Rotate(-1));
    ui.input(Rotate(i32::MIN));
    assert_eq!((ui.page, ui.home_item()), (Page::Home, HomeItem::Player));
    ui.input(Rotate(1));
    ui.input(Select);
    assert_eq!((ui.page, ui.tool()), (Page::Tools, Tool::Tone));
    ui.input(Rotate(1));
    ui.input(Rotate(i32::MAX));
    assert_eq!(ui.tool(), Tool::Bench);
    ui.input(Rotate(-1));
    ui.input(Rotate(i32::MIN));
    assert_eq!(ui.tool(), Tool::Tone);

    ui.input(Rotate(1));
    ui.input(Select);
    assert_eq!(ui.page, Page::Tool(Tool::Notes));
    ui.input(Back);
    assert_eq!((ui.page, ui.tool()), (Page::Tools, Tool::Notes));
    ui.input(Back);
    assert_eq!((ui.page, ui.home_item()), (Page::Home, HomeItem::Tools));
    ui.input(Select);
    assert_eq!((ui.page, ui.tool()), (Page::Tools, Tool::Notes));
    ui.input(Select);
    assert_eq!(ui.page, Page::Tool(Tool::Notes));
}

#[test]
fn tone_step_toggles_and_rotation_clamps_without_overflow() {
    let mut ui = Ui::default();
    focus_tool(&mut ui, 1);
    ui.input(Select);
    ui.input(Rotate(2));
    assert_eq!(ui.hz(), 442);
    ui.input(Select);
    ui.input(Rotate(2));
    assert_eq!(ui.hz(), 642);
    ui.input(Rotate(i32::MAX));
    assert_eq!(ui.hz(), 20_000);
    ui.input(Rotate(i32::MIN));
    assert_eq!(ui.hz(), 20);

    ui.input(Back);
    ui.input(Select);
    ui.input(Rotate(1));
    assert_eq!(ui.hz(), 120);
    ui.input(Select);
    ui.input(Rotate(-1));
    assert_eq!(ui.hz(), 119);
}

#[test]
fn note_preview_applies_to_the_same_tone_on_click() {
    let mut ui = Ui::default();
    focus_tool(&mut ui, 2);
    ui.input(Select);
    ui.input(Rotate(1));
    assert_eq!(NOTES[ui.note_index], 466);
    ui.input(Play);
    assert_eq!(ui.take_play(), Some(Signal::Sine(440)));
    ui.input(Select);
    assert_eq!(ui.hz(), 466);
    ui.input(Play);
    assert_eq!(ui.take_play(), Some(Signal::Sine(466)));

    ui.input(Rotate(i32::MIN));
    assert_eq!(NOTES[ui.note_index], 28);
    ui.input(Back);
    ui.input(Select);
    assert_eq!(NOTES[ui.note_index], 466);
    ui.input(Rotate(i32::MAX));
    ui.input(Select);
    assert_eq!(ui.hz(), 4_186);

    ui.input(Back);
    ui.input(Rotate(-1));
    ui.input(Select);
    ui.input(Rotate(1));
    assert_eq!(ui.hz(), 4_187);
}

#[test]
fn presets_follow_the_selected_frequency_without_wrapping() {
    let mut ui = Ui::default();
    focus_tool(&mut ui, 1);
    ui.input(Select);
    ui.input(Rotate(1));
    ui.input(Previous);
    assert_eq!(ui.hz(), 440);
    ui.input(Next);
    assert_eq!(ui.hz(), 1_000);
    ui.input(Rotate(i32::MAX));
    ui.input(Next);
    assert_eq!(ui.hz(), 20_000);
    ui.input(Rotate(i32::MIN));
    ui.input(Previous);
    assert_eq!(ui.hz(), 20);

    ui.input(Next);
    ui.input(Back);
    ui.input(Rotate(1));
    ui.input(Select);
    ui.input(Next);
    assert_eq!(ui.hz(), 100);
    assert_eq!(NOTES[ui.note_index], 98);
}

#[test]
fn play_captures_frequency_on_awake_generator_pages() {
    let mut ui = Ui::default();
    focus_tool(&mut ui, 1);
    for event in [
        None,
        Some(Select),
        Some(Back),
        Some(Rotate(1)),
        Some(Select),
    ] {
        if let Some(event) = event {
            ui.input(event);
        }
        let captured = ui.hz();
        ui.input(Play);
        ui.input(Next);
        assert_eq!(ui.take_play(), Some(Signal::Sine(captured)));
        assert_eq!(ui.take_play(), None);
    }
}

#[test]
fn export_results_are_distinct_and_expire() {
    let mut ui = Ui::default();
    let mut frame = Framebuffer::default();
    ui.render(&mut frame);
    let home = frame.clone();

    ui.export_result(true);
    ui.render(&mut frame);
    assert_ne!(frame, home);
    let saved = frame.clone();

    ui.export_result(false);
    ui.render(&mut frame);
    assert_ne!(frame, saved);
    assert_ne!(frame, home);
    ui.tick(EXPORT_FEEDBACK_MS - 1);
    ui.render(&mut frame);
    assert_ne!(frame, home);
    ui.tick(1);
    ui.render(&mut frame);
    assert_eq!(frame, home);
}

#[test]
fn timeout_blanks_the_frame_and_first_button_only_wakes_it() {
    let mut ui = Ui::default();
    let mut frame = Framebuffer::default();
    ui.tick(u32::MAX);
    ui.render(&mut frame);
    assert_ne!(frame, Framebuffer::default());

    commit_timeout(&mut ui);
    assert_eq!(ui.page, Page::Settings);
    ui.tick(14_999);
    ui.render(&mut frame);
    let home = frame.clone();
    assert_ne!(home, Framebuffer::default());
    ui.input(Rotate(0));
    ui.tick(1);
    ui.render(&mut frame);
    assert_eq!(frame, Framebuffer::default());
    ui.export_result(false);

    ui.input(Play);
    ui.render(&mut frame);
    assert_eq!(frame, home);
    assert_eq!(ui.take_play(), None);
    ui.input(Play);
    assert_eq!(ui.take_play(), None);

    ui.input(Select);
    ui.input(Rotate(-1));
    ui.input(Select);
    ui.render(&mut frame);
    let always_on = frame.clone();
    ui.tick(u32::MAX);
    ui.render(&mut frame);
    assert_eq!(frame, always_on);
    assert_eq!(ui.next_change_ms(), None);
}

#[test]
fn framebuffer_is_packed_and_coordinates_are_clipped() {
    assert_eq!(core::mem::size_of::<Framebuffer>(), 512);
    let mut frame = Framebuffer::default();
    Ui::default().render(&mut frame);
    assert!(!frame.pixel(2, 0));
    assert!(frame.pixel(3, 0));
    assert!(!frame.pixel(127, 8));
    assert!(!frame.pixel(128, 8));
    assert!(!frame.pixel(0, 32));
    assert!(!frame.pixel(usize::MAX, usize::MAX));
}

#[test]
fn timers_sleep_until_the_next_visible_change() {
    let mut ui = Ui::default();
    assert_eq!(ui.next_change_ms(), None);
    commit_timeout(&mut ui);
    ui.export_result(true);
    assert_eq!(ui.next_change_ms(), Some(EXPORT_FEEDBACK_MS));
    ui.tick(EXPORT_FEEDBACK_MS);
    assert_eq!(ui.next_change_ms(), Some(15_000 - EXPORT_FEEDBACK_MS));
    ui.tick(15_000);
    assert_eq!(ui.next_change_ms(), None);
    ui.input(Next);
    assert_eq!(ui.next_change_ms(), Some(15_000));
}

#[test]
fn presets_change_every_tunable_page() {
    for tool in [1, 2, 3] {
        let mut ui = Ui::default();
        focus_tool(&mut ui, tool);
        let mut before = Framebuffer::default();
        let mut after = Framebuffer::default();
        for action in [Rotate(0), Select] {
            ui.input(action);
            ui.render(&mut before);
            ui.input(Next);
            ui.render(&mut after);
            assert_ne!(before, after);
        }
    }
}

#[test]
fn signal_choices_are_visible_remembered_and_captured_on_play() {
    use Signal::*;
    for (steps, signals) in [
        (3, &[Square(440), Triangle(440), Saw(440), Sine(440)][..]),
        (4, &[White, Pink, Brown]),
        (5, &[Linear, Log]),
        (6, &[Left, Right, InPhase, AntiPhase]),
    ] {
        let mut ui = Ui::default();
        focus_tool(&mut ui, steps);
        ui.input(Select);
        ui.input(Rotate(i32::MIN));
        let mut frame = Framebuffer::default();
        for &signal in signals {
            let previous = frame.clone();
            ui.render(&mut frame);
            assert_ne!(frame, previous);
            assert_eq!(ui.take_play(), None);
            ui.input(Play);
            ui.input(Rotate(1));
            assert_eq!(ui.take_play(), Some(signal));
        }
        ui.input(Back);
        ui.input(Play);
        assert_eq!(ui.take_play().as_ref(), signals.last());
        ui.input(Rotate(1 - steps));
        ui.input(Play);
        assert_eq!(ui.take_play(), Some(Sine(440)));
        ui.input(Rotate(steps - 1));
        ui.input(Select);
        ui.input(Play);
        assert_eq!(ui.take_play().as_ref(), signals.last());
    }
}

#[test]
fn wave_tuning_shares_tone_controls_and_back_returns_to_shapes() {
    let mut ui = Ui::default();
    focus_tool(&mut ui, 3);
    for event in [
        Select,
        Rotate(1),
        Select,
        Next,
        Select,
        Rotate(2),
        Play,
        Back,
    ] {
        ui.input(event);
    }
    assert_eq!(ui.take_play(), Some(Signal::Triangle(1200)));
    ui.input(Rotate(1));
    ui.input(Play);
    assert_eq!(ui.take_play(), Some(Signal::Saw(1200)));
    ui.input(Back);
    ui.input(Rotate(1));
    ui.input(Next);
    ui.input(Play);
    assert_eq!(ui.take_play(), Some(Signal::Pink));
    assert_eq!(ui.hz(), 1200);
}

#[test]
fn playback_and_export_are_independent_and_wake_only_when_asleep() {
    let mut ui = Ui::default();
    focus_tool(&mut ui, 1);
    ui.input(Play);
    assert_eq!(ui.take_export(), None);
    assert_eq!(ui.take_play(), Some(Signal::Sine(440)));
    ui.input(Export);
    ui.input(Next);
    assert_eq!(ui.take_play(), None);
    assert_eq!(ui.take_export(), Some(Signal::Sine(440)));
    for event in [
        Back,
        Rotate(1),
        Select,
        Select,
        Rotate(1),
        Select,
        Back,
        Rotate(-1),
        Select,
    ] {
        ui.input(event);
    }
    for event in [Play, Export] {
        ui.tick(15_000);
        ui.input(event);
        assert_eq!(ui.take_play(), None);
        assert_eq!(ui.take_export(), None);
    }
}

#[test]
fn music_navigation_and_transport_are_separate_from_the_instruments() {
    use MusicCommand as Cmd;
    let mut ui = Ui::default();
    assert!(ui.music_selected());
    ui.input(Export);
    ui.input(Select);
    ui.input(Play);
    assert_eq!(ui.take_music(), None);
    assert_eq!(ui.take_play(), None);
    assert_eq!(ui.take_export(), None);

    ui.set_directory(
        Directory::Loaded {
            folders: 2,
            tracks: 2,
        },
        false,
        0,
    );
    ui.input(Rotate(1));
    ui.input(Select);
    assert_eq!(ui.take_music(), Some(Cmd::Enter(1)));
    ui.set_directory(Directory::Unreadable, true, 0);
    ui.input(Back);
    assert_eq!(ui.take_music(), Some(Cmd::Up));
    ui.set_directory(
        Directory::Loaded {
            folders: 2,
            tracks: 2,
        },
        false,
        1,
    );
    ui.input(Rotate(i32::MAX));
    assert_eq!(ui.music_index(), 3);
    ui.input(Select);
    assert_eq!(ui.transport(), Some(Transport::Ready));
    assert_eq!(ui.take_music(), None);

    for (event, command) in [
        (Play, Some(Cmd::Start(3))),
        (Next, Some(Cmd::Start(2))),
        (Previous, Some(Cmd::Start(3))),
        (Previous, Some(Cmd::Start(2))),
        (Select, Some(Cmd::Pause)),
        (Play, Some(Cmd::Resume)),
        (Play, Some(Cmd::Pause)),
        (Next, Some(Cmd::Stop)),
        (Back, Some(Cmd::Stop)),
        (Back, None),
    ] {
        ui.input(event);
        assert_eq!(ui.take_music(), command);
        assert_eq!(ui.take_play(), None);
    }
    assert_eq!(ui.page, Page::Home);
    assert_eq!(ui.music_index(), 3);
    focus_tool(&mut ui, 1);
    ui.input(Play);
    assert_eq!(ui.take_play(), Some(Signal::Sine(440)));
}

#[test]
fn music_oled_distinguishes_entries_and_status_and_honors_sleep() {
    let mut ui = Ui::default();
    commit_timeout(&mut ui);
    ui.open_music(Directory::Loaded {
        folders: 0,
        tracks: 2,
    });
    let mut frame = Framebuffer::default();
    ui.render_with_title(&mut frame, "X-ray.wav");
    let first = frame.clone();
    ui.input(Next);
    ui.render_with_title(&mut frame, "雪 very long music title.MP3");
    assert_ne!(first, frame);
    ui.input(Play);
    let mut last = frame.clone();
    for state in [
        Transport::Playing,
        Transport::Paused,
        Transport::Failed,
        Transport::Finished,
    ] {
        ui.music_status(state);
        ui.render_with_title(&mut frame, "雪 very long music title.MP3");
        assert_ne!(last, frame);
        last = frame.clone();
    }
    ui.tick(15_000);
    ui.render_with_title(&mut frame, "X-ray.wav");
    assert_eq!(frame, Framebuffer::default());
    ui.input(Play);
    assert_eq!(ui.transport(), Some(Transport::Finished));
}

#[test]
fn first_music_rocker_press_after_sleep_only_wakes_the_browser() {
    let mut ui = Ui::default();
    commit_timeout(&mut ui);
    ui.open_music(Directory::Loaded {
        folders: 1,
        tracks: 2,
    });
    ui.tick(15_000);

    ui.input(ui.rocker_event(Next));
    assert!(!ui.asleep());
    assert_eq!(ui.music_index(), 0);
    assert_eq!(ui.take_music(), None);

    ui.input(ui.rocker_event(Next));
    assert_eq!(ui.music_index(), 1);
    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(1)));
    ui.input(ui.rocker_event(Previous));
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(2)));
}

#[test]
fn rocker_navigates_home_without_retuning() {
    let mut ui = Ui::default();
    assert_eq!(ui.rocker_event(Next), Rotate(1));
    ui.input(ui.rocker_event(Next));
    assert_eq!(ui.tool(), Tool::Tone);
    ui.input(ui.rocker_event(Previous));
    assert_eq!(ui.tool(), Tool::Music);
    assert_eq!(ui.hz(), 440);
    ui.input(Select);
    assert_eq!(ui.rocker_event(Next), Next);
}

#[test]
fn bench_play_opens_the_tool_and_reports_stage_progress_and_completion() {
    let mut ui = Ui::default();
    focus_tool(&mut ui, 7);
    assert_eq!(ui.tool(), Tool::Bench);
    ui.input(Select);
    assert_eq!(ui.take_play(), None);

    let mut frame = Framebuffer::default();
    ui.render(&mut frame);
    let ready = frame.clone();
    ui.input(Play);
    assert_eq!(ui.take_play(), Some(Signal::BenchTest));
    ui.set_bench_elapsed(0);
    ui.render(&mut frame);
    let left = frame.clone();
    assert_ne!(left, ready);
    ui.set_bench_elapsed(750);
    ui.render(&mut frame);
    assert_ne!(frame, left);
    assert!(frame.pixel(3, 28));
    ui.set_bench_elapsed(1000);
    ui.render(&mut frame);
    assert_ne!(frame, left);
    ui.set_bench_elapsed(u32::MAX);
    ui.render(&mut frame);
    assert!(frame.pixel(61, 28));

    // Play remains a toggle request for the host, even when the test is active.
    ui.set_bench_elapsed(20_000);
    ui.input(Play);
    assert_eq!(ui.take_play(), Some(Signal::BenchTest));
    ui.render(&mut frame);
    assert_eq!(frame, ready);
    ui.input(Back);
    ui.input(Play);
    assert_eq!(ui.page, Page::Tool(Tool::Bench));
    assert_eq!(ui.take_play(), Some(Signal::BenchTest));
}

#[test]
fn bench_progress_keeps_the_screen_awake_until_completion_or_stop() {
    let mut ui = Ui::default();
    commit_timeout(&mut ui);
    for event in [Back, Rotate(-1), Select] {
        ui.input(event);
    }
    ui.input(Rotate(i32::MAX));
    ui.input(Play);
    assert_eq!(ui.take_play(), Some(Signal::BenchTest));
    ui.set_bench_elapsed(0);
    ui.tick(20_000);
    assert!(!ui.asleep());
    assert_eq!(ui.next_change_ms(), None);
    ui.set_bench_elapsed(BENCH_DURATION_MS);
    assert_eq!(ui.next_change_ms(), Some(15_000));
    ui.tick(15_000);
    assert!(ui.asleep());

    ui.input(Play);
    assert_eq!(ui.take_play(), None);
    ui.input(Play);
    ui.set_bench_elapsed(15_000);
    ui.clear_bench_elapsed();
    assert_eq!(ui.next_change_ms(), Some(15_000));
    ui.input(Back);
    ui.set_bench_elapsed(20_000);
    assert_eq!(ui.bench_elapsed, None);
}

const STANDALONE_LIST: Directory = Directory::Loaded {
    folders: 1,
    tracks: 12,
};

fn standalone_folder() -> Ui {
    let mut ui = Ui::standalone();
    ui.set_card_status(STANDALONE_LIST);
    ui.input(Select);
    assert_eq!(ui.take_library(), None);
    ui.input(Select);
    assert_eq!(
        ui.take_library(),
        Some(LibraryCommand::Open(LibraryView::Folders))
    );
    ui.set_music_directory(STANDALONE_LIST, false, 1, 10);
    ui
}

#[test]
fn opt_in_uses_home_and_preserves_library_state_and_signal_tools() {
    for mut ui in [Ui::default(), Ui::nano()] {
        ui.enable_music();
        assert!(ui.music_selected());
        assert!(!ui.music_open());
        assert_eq!(ui.take_library(), None);
        assert_eq!(ui.take_music(), None);

        ui.input(Select);
        assert!(ui.music_open());
        ui.input(if ui.nano { Select } else { Play });
        assert_eq!(ui.take_library(), Some(LibraryCommand::Retry));
        ui.set_card_status(STANDALONE_LIST);
        if !ui.nano {
            ui.input(Select);
            ui.input(Select);
        }
        assert_eq!(
            ui.take_library(),
            Some(LibraryCommand::Open(LibraryView::Folders))
        );
        ui.set_music_directory(STANDALONE_LIST, false, 1, 10);
        ui.input(ui.rocker_event(Next));
        assert_eq!(ui.music_index(), 2);
        ui.input(Select);
        assert_eq!(ui.take_music(), Some(MusicCommand::Start(2)));
        ui.input(Back);
        assert_eq!(ui.take_music(), Some(MusicCommand::Stop));
        assert_eq!(ui.music_index(), 2);
        ui.input(Back);
        if !ui.nano {
            ui.input(Back);
        }
        ui.input(Rotate(3));
        ui.input(Back);
        assert!(ui.music_selected());
        assert!(!ui.music_open());

        focus_tool(&mut ui, 1);
        ui.input(Play);
        assert_eq!(ui.take_play(), Some(Signal::Sine(440)));
        ui.input(Back);
        ui.input(ui.rocker_event(Previous));
        ui.enable_music();
        ui.input(Play);
        assert!(ui.music_open());
        assert_eq!(ui.take_music(), None);
        assert_eq!(ui.take_play(), None);
        ui.input(Select);
        assert_eq!(
            ui.take_library(),
            Some(LibraryCommand::Open(LibraryView::Albums))
        );
    }
}

fn assert_frame_rows(first: &Framebuffer, second: &Framebuffer, rows: core::ops::Range<usize>) {
    for y in rows {
        for x in 0..128 {
            assert_eq!(first.pixel(x, y), second.pixel(x, y), "pixel {x},{y}");
        }
    }
}

#[test]
fn hold_preview_replaces_only_header_and_turn_clears_it() {
    let mut ui = standalone_folder();
    let rows = ["Folder", "One.wav", "Two.wav", "Three.wav"];
    let mut before = Framebuffer::default();
    ui.render_music_rows_serviced(&mut before, rows, || {});
    ui.input(WheelPress);
    let mut frame = Framebuffer::default();

    for step in 1..=10 {
        ui.input(WheelPreview(step));
        ui.render_music_rows_serviced(&mut frame, rows, || {});
        let mut header = Framebuffer::default();
        study_ink(&mut header, 2, 0, b"BACK", true, 1);
        for segment in 0..10 {
            let filled = segment < usize::from(step);
            for x in 47 + 8 * segment..53 + 8 * segment {
                for y in if filled { 0..5 } else { 2..3 } {
                    header.set(x, y, true);
                }
            }
        }
        assert_frame_rows(&header, &frame, 0..7);
        assert_frame_rows(&before, &frame, 7..32);
    }

    ui.input(Rotate(1));
    ui.input(WheelRelease);
    ui.render_music_rows_serviced(&mut frame, rows, || {});
    assert_eq!(ui.wheel_preview, 0);
    assert_eq!(ui.music_index(), 2);
    assert_eq!(ui.take_music(), None);
}

#[test]
fn nano_folder_click_restores_listing_after_repeated_hold_previews() {
    let rows = ["Folder", "One.wav", "Two.wav", "Three.wav"];
    for native_preview in [true, false] {
        let mut ui = standalone_folder();
        ui.input(Previous);
        assert_eq!(ui.music_index(), 0);
        let mut frame = Framebuffer::default();
        ui.render_music_rows_serviced(&mut frame, rows, || {});
        let listing = frame.clone();
        let mut feedback = ReadFeedback::default();

        ui.input(WheelPress);
        for step in [1, 3, 6, 10] {
            ui.input(WheelPreview(step));
            if native_preview {
                feedback.remember_preview(&frame);
                ui.render_hold_preview(&mut frame);
            } else {
                assert!(!feedback.retain(&ui, &mut frame, false));
                ui.render_music_rows_serviced(&mut frame, rows, || {});
            }
            assert_frame_rows(&listing, &frame, 7..32);
            assert_ne!(frame, listing);
        }

        ui.input(WheelClick);
        ui.input(WheelRelease);
        assert_eq!(ui.take_music(), Some(MusicCommand::Enter(0)));
        assert!(feedback.retain(&ui, &mut frame, true));
        assert_eq!(frame, listing, "preview path: native={native_preview}");
        assert!(!feedback.tick(249));
        assert!(feedback.tick(1));
        assert!(feedback.retain(&ui, &mut frame, true));
        assert_ne!(frame, listing);
        assert_frame_rows(&listing, &frame, 7..32);

        assert!(feedback.tick(1_250));
        assert!(feedback.retain(&ui, &mut frame, true));
        let timed_out = frame.clone();
        assert_frame_rows(&listing, &timed_out, 7..32);
        assert_ne!(timed_out, listing);
        assert!(!feedback.tick(49));
        assert!(feedback.tick(1));
        assert!(feedback.retain(&ui, &mut frame, true));
        assert_ne!(frame, timed_out);
        assert_frame_rows(&listing, &frame, 7..32);
    }
}

#[test]
fn waking_wheel_consumes_click_hold_and_pressed_turn() {
    for action in [WheelClick, WheelHold, Rotate(1)] {
        let mut ui = standalone_folder();
        ui.timeout_index = 1;
        ui.tick(15_000);
        ui.input(WheelPress);
        assert!(!ui.asleep());
        ui.input(WheelPreview(1));
        ui.input(action);
        ui.input(WheelRelease);
        assert_eq!(ui.music_index(), 1);
        assert!(ui.music_list_visible());
        assert_eq!(ui.take_music(), None);
        ui.input(Rotate(1));
        assert_eq!(ui.music_index(), 2);
    }
}

#[test]
fn play_wakes_and_pauses_without_leaving_now_playing_or_the_browser() {
    for browse in [false, true] {
        let mut ui = standalone_folder();
        ui.timeout_index = 1;
        ui.input(Select);
        assert_eq!(ui.take_music(), Some(MusicCommand::Start(1)));
        if browse {
            ui.input(Select);
            ui.input(Rotate(1));
        }
        assert_eq!(ui.music_now_playing(), !browse);
        let cursor = ui.music_index();
        ui.tick(15_000);
        assert!(ui.asleep());
        assert!(!ui.set_music_progress(1_000, 30_000));
        ui.input(Play);
        assert!(!ui.asleep());
        assert_eq!(ui.take_music(), Some(MusicCommand::Pause));
        assert_eq!(ui.transport(), Some(Transport::Paused));
        assert_eq!(ui.music_now_playing(), !browse);
        assert_eq!(ui.music_index(), cursor);

        ui.tick(15_000);
        ui.input(Play);
        assert!(!ui.asleep());
        assert_eq!(ui.take_music(), None);
        assert_eq!(ui.transport(), Some(Transport::Paused));
        assert_eq!(ui.music_now_playing(), !browse);
    }
}

#[test]
fn standalone_lists_draw_three_rows_with_a_nine_pixel_focus_band() {
    let mut ui = standalone_folder();
    let mut frame = Framebuffer::default();
    let mut serviced = 0;
    ui.render_music_rows_serviced(
        &mut frame,
        ["Northern.WAV", "Blue_Train.FlAc", "Night Mix.MP3", "Unused"],
        || serviced += 1,
    );
    assert!(serviced > 4);
    assert!(frame.pixel(3, 8)); // Folder tab.
    assert!(frame.pixel(126, 15));
    assert!(frame.pixel(126, 23));
    assert!(!frame.pixel(127, 24));

    let mut expected = Framebuffer::default();
    study_ink(&mut expected, 13, 16, b"BLUE TRAIN", false, 1);
    for y in 15..24 {
        for x in 13..127 {
            assert_eq!(frame.pixel(x, y), !expected.pixel(x, y), "pixel {x},{y}");
        }
    }

    for (event, top) in [
        (Next, 1),
        (Next, 2),
        (Next, 3),
        (Previous, 2),
        (Previous, 1),
        (Previous, 0),
    ] {
        ui.input(event);
        assert_eq!(ui.music_viewport_start(), top);
    }
}

#[test]
fn standalone_browser_playhead_redraws_and_back_routes_through_home() {
    let mut ui = standalone_folder();
    ui.input(Select);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(1)));
    ui.input(Select);
    let mut first = Framebuffer::default();
    ui.render_music_serviced(&mut first, "Track", || {});
    assert!(!ui.set_music_progress(4, 1270));
    assert!(ui.set_music_progress(10, 1270));
    assert!(!ui.set_music_progress(14, 1270));
    let mut frame = Framebuffer::default();
    ui.render_music_serviced(&mut frame, "Track", || {});
    assert_ne!(first, frame);
    assert_frame_rows(&first, &frame, 5..32);
    ui.input(Back);
    ui.input(Back);
    ui.input(Back);
    assert_eq!(ui.page, Page::Home);
    assert_eq!(ui.transport(), Some(Transport::Playing));
    assert!(!ui.music_now_playing());
    assert_eq!(ui.take_music(), None);
    ui.input(WheelPress);
    ui.input(WheelPreview(1));
    assert_eq!(ui.hold_preview_step(), 1);
    ui.input(WheelHold);
    ui.input(WheelRelease);
    assert!(ui.music_now_playing());
    assert_eq!(ui.take_music(), None);
}

#[test]
fn explicit_now_playing_preserves_queue_progress_and_nested_cursor() {
    let mut ui = standalone_folder();
    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(1)));
    ui.input(Select);
    ui.input(Previous);
    ui.input(Select);
    assert_eq!(ui.take_music(), Some(MusicCommand::Enter(0)));
    ui.set_music_directory(STANDALONE_LIST, true, 4, 20);
    ui.input(Next);
    let cursor = (ui.music_index(), ui.music_viewport_start());
    ui.set_music_format(MusicFormat::Flac16);
    ui.set_music_progress(1_000, 4_000);

    assert_eq!(ui.next_change_ms(), None);
    ui.tick(6_000);
    assert!(ui.music_list_visible());
    assert_eq!((ui.music_index(), ui.music_viewport_start()), cursor);
    ui.input(Play);
    assert!(ui.music_now_playing());
    assert_eq!(ui.transport(), Some(Transport::Playing));
    assert_eq!(ui.music_playing_index(), Some(1));
    assert_eq!(ui.next_change_ms(), None);
    assert_eq!(ui.take_music(), None);
    assert_eq!(ui.take_library(), None);
    let browser = ui.music.standalone.as_ref().unwrap();
    assert_eq!(browser.progress, Some((1_000, 4_000)));
    assert_eq!(browser.format, Some(MusicFormat::Flac16));

    ui.input(Select);
    assert_eq!((ui.music_index(), ui.music_viewport_start()), cursor);
    assert!(ui.music.nested);
    ui.input(Back);
    assert_eq!(ui.take_music(), Some(MusicCommand::Up));
}

#[test]
fn playback_continues_while_browsing_home_library_and_settings() {
    let mut ui = standalone_folder();
    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(1)));
    ui.adjust_volume(100);
    for event in [Select, Back, Back] {
        ui.input(event);
    }
    assert!(ui.music_open());
    ui.tick(6_000);
    assert!(ui.music_open() && !ui.music_now_playing());
    ui.input(Back);
    assert_eq!(ui.page, Page::Home);
    ui.tick(6_000);
    assert_eq!(ui.page, Page::Home);

    focus_timeout(&mut ui);
    ui.input(Rotate(3)); // Volume limit
    ui.input(Select);
    ui.input(Rotate(-3));
    ui.tick(6_000);
    assert_eq!(ui.page, Page::EditSetting);
    assert!(ui.music_playback_open());
    assert_eq!(ui.music_volume(), 100);
    ui.input(Back);
    assert_eq!(ui.page, Page::Settings);
    assert!(ui.music_playback_open());
    assert_eq!(ui.music_volume(), 100);
    for event in [Select, Rotate(-3), Select] {
        ui.input(event);
    }
    assert_eq!(ui.music_volume(), 25);
    ui.set_music_format(MusicFormat::Flac16);
    ui.set_music_progress(2_000, 4_000);
    ui.input(Back);
    assert_eq!((ui.page, ui.home_item()), (Page::Home, HomeItem::Settings));
    ui.input(Back);
    assert!(ui.music_now_playing());
    assert_eq!(ui.transport(), Some(Transport::Playing));
    assert_eq!(ui.music_playing_index(), Some(1));
    assert_eq!(ui.take_music(), None);
    assert_eq!(ui.take_library(), None);
    let browser = ui.music.standalone.as_ref().unwrap();
    assert_eq!(browser.progress, Some((2_000, 4_000)));
    assert_eq!(browser.format, Some(MusicFormat::Flac16));
}

#[test]
fn settings_keep_auto_advance_and_stop_available() {
    let mut ui = standalone_folder();
    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(1)));
    for event in [
        Select,
        Back,
        Back,
        Back,
        Rotate(i32::MAX),
        Select,
        Rotate(1),
        Select,
    ] {
        ui.input(event);
    }
    assert_eq!(ui.page, Page::EditSetting);
    assert!(ui.music_playback_open());
    ui.music_status(Transport::Finished);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(2)));
    assert_eq!(ui.page, Page::EditSetting);
    assert_eq!(ui.music_playing_index(), Some(2));

    ui.input(Stop);
    assert_eq!(ui.take_music(), Some(MusicCommand::Stop));
    assert_eq!(ui.transport(), None);
    assert_eq!(ui.music_playing_index(), None);
    assert_eq!(ui.page, Page::EditSetting);
    ui.input(Back);
    ui.input(Back);
    ui.input(Back);
    assert_eq!(ui.page, Page::Home);
}

#[test]
fn settings_screen_sleep_and_wake_keep_transport_behavior() {
    let mut ui = standalone_folder();
    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(1)));
    for event in [Select, Back, Back, Back] {
        ui.input(event);
    }
    commit_timeout(&mut ui);
    assert_eq!(ui.next_change_ms(), Some(15_000));
    ui.tick(15_000);
    assert!(ui.asleep());
    assert!(ui.music_playback_open());
    assert_eq!(ui.transport(), Some(Transport::Playing));
    ui.input(Play);
    assert!(!ui.asleep());
    assert_eq!(ui.page, Page::Settings);
    assert_eq!(ui.transport(), Some(Transport::Paused));
    assert_eq!(ui.take_music(), Some(MusicCommand::Pause));
    ui.input(Back);
    ui.input(Back);
    assert!(ui.music_now_playing());
    assert_eq!(ui.transport(), Some(Transport::Paused));
}

#[test]
fn tools_and_usb_pages_exclude_music_output() {
    for (detents, page) in [(1, Page::Tools), (2, Page::Tool(Tool::Usb))] {
        let mut ui = standalone_folder();
        ui.enable_usb();
        ui.input(Play);
        ui.take_music();
        for event in [Select, Back, Back, Back, Rotate(detents), Select] {
            ui.input(event);
        }
        assert_eq!(ui.page, page);
        assert!(!ui.music_playback_open());
    }
}

#[test]
fn standalone_active_marker_is_independent_of_focus_and_moves_to_heading() {
    let mut ui = standalone_folder();
    ui.input(Select);
    ui.take_music();
    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Pause));
    ui.input(Select);
    ui.input(Next);

    let mut frame = Framebuffer::default();
    let labels = ["Folder", "Active", "Focused", ""];
    ui.render_music_rows_serviced(&mut frame, labels, || {});
    assert!(frame.pixel(3, 7)); // Paused song above the centered cursor.
    assert!(!frame.pixel(5, 7));
    assert!(frame.pixel(6, 7));
    assert!(frame.pixel(127, 16));
    ui.set_music_directory(STANDALONE_LIST, true, 2, 11);
    ui.render_music_rows_serviced(&mut frame, labels, || {});
    assert!(!frame.pixel(3, 7));
    assert!(frame.pixel(3, 0));
    ui.input(Play);
    assert!(ui.music_now_playing());
    assert_eq!(ui.transport(), Some(Transport::Paused));
    assert_eq!(ui.take_music(), None);
}

#[test]
fn nano_navigation_cards_keep_short_home_labels_and_pan_large_titles_by_pixels() {
    let mut ui = Ui::nano();
    let mut desktop = Ui::default();
    ui.enable_music();
    ui.enable_usb();
    desktop.enable_music();
    desktop.enable_usb();
    let mut frame = Framebuffer::default();
    for _ in 0..ui.home_len() {
        ui.render(&mut frame);
        let home = frame.clone();
        desktop.render(&mut frame);
        assert_eq!(frame, home);
        let before = ui.nav_scroll_step();
        ui.tick(4_000);
        assert!(!ui.nav_scroll_changed("", before));
        ui.render(&mut frame);
        assert_eq!(frame, home);
        ui.nano_input(Next);
        desktop.input(Rotate(1));
    }

    ui.nano_input(Rotate(i32::MIN));
    focus_tool(&mut ui, 6);
    ui.render(&mut frame);
    let compact = frame.clone();
    ui.tick(749);
    assert!(!ui.nav_scroll_changed("", 0));

    let mut text = Framebuffer::default();
    study_ink(&mut text, 0, 0, b"STEREO CHECK", true, 2);
    for (elapsed, offset) in [(1, 0), (32, 1), (32, 2)] {
        let before = ui.nav_scroll_step();
        ui.tick(elapsed);
        assert!(ui.nav_scroll_changed("", before));
        let mut expected = compact.clone();
        for y in 9..21 {
            for x in 24..118 {
                expected.set(x, y, text.pixel(x - 24 + offset, y - 9));
            }
        }
        ui.render(&mut frame);
        assert_eq!(frame, expected);
    }

    let before = ui.nav_scroll_step();
    ui.input(WheelPress);
    ui.tick(512);
    assert_eq!(ui.nav_scroll_step(), before);
    assert!(!ui.nav_scroll_changed("", before));
    ui.input(WheelRelease);
    ui.tick(32);
    assert!(ui.nav_scroll_changed("", before));

    ui.nano_input(Previous);
    ui.nano_input(Next);
    assert_eq!(ui.nav_scroll_step(), 0);
    ui.render(&mut frame);
    assert_eq!(frame, compact);
}

#[test]
fn nano_library_card_scrolls_full_queued_caption_and_skips_dwell_redraws() {
    let mut ui = Ui::nano();
    ui.enable_music();
    ui.set_card_status(STANDALONE_LIST);
    ui.input(Select);
    ui.set_music_directory(STANDALONE_LIST, false, 1, 10);
    ui.input(Select);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(1)));
    ui.input(Play);
    assert_eq!(ui.transport(), Some(Transport::Paused));
    ui.input(WheelHold);
    ui.input(Back);
    assert!(!ui.music_now_playing() && !ui.music_list_open());

    let name = "ABCDEFGHIJKLMNOPQRSTUVWXYZ ABCDEFGHIJKLMNOPQRSTUVWXYZ LAST WORD";
    let rows = [name, "", "", ""];
    let mut frame = Framebuffer::default();
    ui.render_music_rows_serviced(&mut frame, rows, || {});
    let compact = frame.clone();
    let tail = (study_width(b"PAUSED  ", true) + 1 + study_width(name.as_bytes(), true)) - 91;
    ui.tick(750 + tail as u32 * 32);
    assert!(ui.nav_scroll_changed(name, 0));
    assert!(!ui.nav_scroll_changed("Short", 0));
    ui.render_music_rows_serviced(&mut frame, rows, || {});

    let mut expected = Framebuffer::default();
    let ending = b"WXYZ LAST WORD";
    let ending_x = 115 - study_width(ending, true);
    study_ink(&mut expected, ending_x, 24, ending, true, 1);
    for y in 24..30 {
        for x in ending_x..128 {
            assert_eq!(frame.pixel(x, y), expected.pixel(x, y), "({x}, {y})");
        }
    }
    assert_frame_rows(&frame, &compact, 0..24);

    let before = ui.nav_scroll_step();
    ui.input(WheelPress);
    ui.tick(1_000);
    assert_eq!(ui.nav_scroll_step(), before);
    assert!(!ui.nav_scroll_changed(name, before));
    ui.input(WheelRelease);
    ui.tick(24 * 32 - 1);
    assert!(!ui.nav_scroll_changed(name, before));
    let before = ui.nav_scroll_step();
    ui.tick(1);
    assert!(ui.nav_scroll_changed(name, before));
    ui.render_music_rows_serviced(&mut frame, rows, || {});
    assert_eq!(frame, compact);

    ui.input(Rotate(1));
    assert_eq!(ui.nav_scroll_step(), 0);
}

#[test]
fn standalone_marquee_delays_scrolls_to_tail_and_resets() {
    let mut ui = standalone_folder();
    let live = "ABCDEFGHIJKLMNOPQRST LIVE.WAV";
    let demo = "ABCDEFGHIJKLMNOPQRST DEMO.WAV";
    assert!(ui.music_label_overflows(live));
    assert!(!ui.music_label_overflows("ABCDEFGHIJKLMNOPQRS.WAV"));
    let mut head = Framebuffer::default();
    let mut frame = Framebuffer::default();
    let rows = ["Folder", live, "", ""];
    ui.render_music_rows_serviced(&mut head, rows, || {});
    ui.render_music_rows_serviced(&mut frame, ["Folder", demo, "", ""], || {});
    assert_ne!(head, frame);
    ui.tick(749);
    assert_eq!(ui.music_scroll_step(), 0);
    ui.render_music_rows_serviced(&mut frame, rows, || {});
    assert_eq!(frame, head);

    let mut text = Framebuffer::default();
    study_ink(&mut text, 0, 0, b"ABCDEFGHIJKLMNOPQRST LIVE", false, 1);
    for (elapsed, step, offset) in [(1, 1, 0), (31, 1, 0), (1, 2, 1), (32, 3, 2)] {
        ui.tick(elapsed);
        assert_eq!(ui.music_scroll_step(), step);
        let mut expected = head.clone();
        for y in 16..23 {
            for x in 13..127 {
                expected.set(x, y, !text.pixel(x - 13 + offset, y - 16));
            }
        }
        ui.render_music_rows_serviced(&mut frame, rows, || {});
        assert_eq!(frame, expected, "marquee offset {offset}");
        assert_ne!(frame, head);
    }

    ui.tick(4_096);
    ui.render_music_rows_serviced(&mut frame, rows, || {});
    assert_eq!(head, frame);
    ui.input(Previous);
    assert_eq!(ui.music_scroll_step(), 0);
    ui.tick(750);
    assert_eq!(ui.music_scroll_step(), 1);
    ui.set_music_directory(STANDALONE_LIST, false, 1, 11);
    assert_eq!(ui.music_scroll_step(), 0);
    ui.input(Select);
    ui.tick(8_192);
    assert_eq!(ui.music_scroll_step(), 233);
    assert!(ui.music_label_overflows("ABCDEFGHIJKLMNOPQRST.WAV"));
}

#[test]
fn nano_files_marquee_keeps_punctuation_and_extension() {
    let mut ui = Ui::nano();
    ui.enable_music();
    ui.set_card_status(STANDALONE_LIST);
    ui.input(Select);
    ui.input(Select);
    assert_eq!(
        ui.take_library(),
        Some(LibraryCommand::Open(LibraryView::Folders))
    );
    ui.set_music_directory(STANDALONE_LIST, false, 1, 10);

    let name = "ABCDEFGHIJKLMNOPQRS_[live].flac";
    let visible = b"ABCDEFGHIJKLMNOPQRS_[LIVE].FLAC";
    let mut frame = Framebuffer::default();
    let mut glyphs = Framebuffer::default();
    study_ink(&mut glyphs, 0, 0, b"_[LIVE].FLAC", false, 1);
    assert!(glyphs.pixel(0, 6) && !glyphs.pixel(0, 0));
    assert!(ui.music_label_overflows("ABCDEFGHIJKLMNOPQRS.flac"));
    assert!(!ui.music_label_overflows("ABCDEFGHIJKLMNO.WAV"));
    ui.tick(750);
    assert!(ui.music_scroll_changed(name, 0));

    // At the final pixel, the file extension aligns with the right edge.
    let tail = study_width(visible, false) + 1 - 115;
    ui.tick(tail as u32 * 32);
    ui.render_music_rows_serviced(&mut frame, ["Folder", name, "", ""], || {});
    let suffix = 128 - study_width(b"_[LIVE].FLAC", false) - 1;
    for y in 0..7 {
        for x in suffix..127 {
            assert_eq!(frame.pixel(x, y + 16), !glyphs.pixel(x - suffix, y));
        }
    }

    ui.input(Select);
    assert!(!ui.music_label_overflows("ABCDEFGHIJKLMNOPQRS.flac"));
}

#[test]
fn music_labels_fold_accents_and_show_missing_glyphs() {
    assert!(same_music_label("Björk_Café", "BJORK CAFE\u{301}"));
    assert!(!same_music_label("雪A", "A"));
    assert!(!readable_music_label("雪🙂"));
    let mut ui = standalone_folder();
    ui.input(Select);
    let mut frame = Framebuffer::default();
    ui.render_with_title(&mut frame, "雪é.wav");
    let mut expected = Framebuffer::default();
    study_symbol(&mut expected, 2, 0, StudyIcon::Play, 1);
    study_ink(&mut expected, 13, 0, b"\x7fE", false, 1);
    assert_frame_rows(&frame, &expected, 0..7);
}

#[test]
fn synthetic_music_status_has_a_header_and_honors_sleep() {
    let mut ui = standalone_folder();
    let mut frame = Framebuffer::default();
    ui.render_music_status_serviced(&mut frame, "Loading", || {});
    let mut expected = Framebuffer::default();
    let mut reading = Ui::nano();
    reading.enable_music();
    reading.input(Select);
    reading.set_card_status(Directory::Reading);
    reading.render(&mut expected);
    assert_eq!(frame, expected);

    ui.set_music_directory(Directory::Unreadable, false, 0, 10);
    ui.render_music_status_serviced(&mut frame, "Loading", || {});
    ui.render(&mut expected);
    assert_eq!(frame, expected);

    ui.set_music_directory(STANDALONE_LIST, false, 1, 10);
    ui.input(Select);
    ui.render_music_status_serviced(&mut frame, "Loading", || {});
    ui.render(&mut expected);
    assert_eq!(frame, expected);

    ui.timeout_index = 1;
    ui.tick(15_000);
    ui.render_music_status_serviced(&mut frame, "Loading", || {});
    assert_eq!(frame, Framebuffer::default());
}

#[test]
fn music_progress_tracks_output_and_clears_on_track_or_output_changes() {
    let mut ui = standalone_folder();
    ui.input(Select);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(1)));
    let mut frame = Framebuffer::default();
    ui.render_with_title(&mut frame, "Track.wav");
    assert!(!frame.pixel(3, 20));
    let mut clocks = Framebuffer::default();
    study_ink(&mut clocks, 2, 25, b"--:--", false, 1);
    study_ink(&mut clocks, 100, 25, b"--:--", false, 1);
    assert_frame_rows(&frame, &clocks, 25..32);

    assert!(ui.set_music_progress(u32::MAX / 2, u32::MAX));
    ui.render_with_title(&mut frame, "Track.wav");
    assert!(frame.pixel(62, 20));
    assert!(!frame.pixel(65, 19));
    clocks = Framebuffer::default();
    study_ink(&mut clocks, 2, 25, b"35791:23", false, 1);
    study_ink(&mut clocks, 82, 25, b"71582:47", false, 1);
    assert_frame_rows(&frame, &clocks, 25..32);
    ui.set_music_format(super::MusicFormat::Flac24);
    ui.render_with_title(&mut frame, "Track.wav");
    study_ink(&mut clocks, 54, 26, b"FLAC", true, 1);
    assert_frame_rows(&frame, &clocks, 25..32);
    let playing = frame.clone();

    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Pause));
    ui.render_with_title(&mut frame, "Track.wav");
    assert_ne!(frame, playing);
    let paused = frame.clone();
    ui.tick(2_000);
    ui.render_with_title(&mut frame, "Track.wav");
    assert_eq!(frame, paused);
    assert_frame_rows(&frame, &playing, 20..32);

    ui.input(Next);
    assert_eq!(ui.take_music(), Some(MusicCommand::Stop));
    assert!(!ui.set_music_progress(2_000, 1_000));
    ui.render_with_title(&mut frame, "Next.wav");
    assert!(!frame.pixel(3, 20));

    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(2)));
    assert!(ui.set_music_progress(2_000, 1_000));
    ui.render_with_title(&mut frame, "Next.wav");
    assert!(frame.pixel(125, 20));
    ui.music_status(Transport::Ready);
    ui.render_with_title(&mut frame, "Next.wav");
    assert!(!frame.pixel(3, 20));
}

#[test]
fn music_progress_redraws_for_clock_or_pixel_changes() {
    let mut ui = standalone_folder();
    ui.input(Select);
    ui.take_music();
    assert!(ui.set_music_progress(0, 0));
    assert!(!ui.set_music_progress(399, 0));
    let mut first = Framebuffer::default();
    ui.render_music_serviced(&mut first, "Track.wav", || {});
    assert!(!ui.set_music_progress(400, 0));
    let mut second = Framebuffer::default();
    ui.render_with_title(&mut second, "Track.wav");
    assert_eq!(first, second);
    assert!(ui.set_music_progress(1_000, 0));
    ui.render_with_title(&mut second, "Track.wav");
    assert_ne!(first, second);
    assert_frame_rows(&first, &second, 0..25);

    assert!(ui.set_music_progress(0, 4_000));
    assert!(!ui.set_music_progress(16, 4_000));
    assert!(ui.set_music_progress(17, 4_000));
    assert!(!ui.set_music_progress(17, 4_000));
}

#[test]
fn now_playing_marquee_preserves_transport_and_resets_on_auto_advance() {
    let mut ui = standalone_folder();
    ui.input(Select);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(1)));
    let name = "ABCDEFGHIJKLMNOPQRSTUV.flac";
    assert!(!ui.music_label_overflows("ABCDEFGHIJKLMNOPQRS.FLAC"));
    assert!(ui.music_label_overflows(name));
    let mut frame = Framebuffer::default();
    ui.tick(749);
    ui.render_with_title(&mut frame, name);
    let compact = frame.clone();

    let mut prefix = Framebuffer::default();
    study_ink(&mut prefix, 0, 0, b"ABCDEFGHIJKLMNOPQRSTU", false, 1);
    let mut suffix = Framebuffer::default();
    study_ink(&mut suffix, 0, 0, b"V", false, 1);
    for (elapsed, offset) in [(1, 0), (32, 1), (32, 2), (15 * 32, 17), (23 * 32 + 31, 17)] {
        ui.tick(elapsed);
        let mut expected = compact.clone();
        for y in 0..7 {
            for x in 13..127 {
                let sx = x - 13 + offset;
                expected.set(
                    x,
                    y,
                    if sx < 126 {
                        prefix.pixel(sx, y)
                    } else {
                        suffix.pixel(sx - 126, y)
                    },
                );
            }
        }
        ui.render_with_title(&mut frame, name);
        assert_eq!(frame, expected, "marquee offset {offset}");
        assert_ne!(frame, compact);
    }
    ui.tick(1);
    ui.render_with_title(&mut frame, name);
    assert_eq!(frame, compact);
    assert_ne!(ui.music_scroll_step(), 0);
    ui.music_status(Transport::Finished);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(2)));
    assert_eq!(ui.music_scroll_step(), 0);
}

#[test]
fn now_playing_peq_badge_tracks_engine_signals_in_a_fixed_slot() {
    use peq::{EngineState, Policy, SignalState};

    let mut ui = standalone_folder();
    ui.equalizer().restore(None, true, Policy::Manual);
    let request = ui.equalizer().take_engine_request().unwrap();
    assert!(request.enabled);
    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(1)));
    assert!(ui.music_now_playing());
    assert!(ui.set_music_peaks([32768, 8192]));
    assert!(ui.set_music_progress(1_000, 4_000));
    ui.set_music_format(MusicFormat::Flac16);

    let rows = ["Track.flac", "Soloist", "", ""];
    let mut baseline = Framebuffer::default();
    ui.render_music_rows_serviced(&mut baseline, rows, || {});

    let mut secondary = Framebuffer::default();
    study_ink(&mut secondary, 13, 10, b"SOLOIST", true, 1);
    for y in 9..16 {
        for x in 0..90 {
            assert_eq!(baseline.pixel(x, y), secondary.pixel(x, y), "pixel {x},{y}");
        }
    }
    assert!(baseline.pixel(91, 9) && baseline.pixel(91, 13));
    assert!(baseline.pixel(34, 17));

    let mut frame = Framebuffer::default();
    for (signal, glyph) in [
        (
            SignalState::On,
            [0b10101, 0b11101, 0b10111, 0b11101, 0b10101],
        ),
        (
            SignalState::Dry,
            [0b11110, 0b10001, 0b10001, 0b10001, 0b11110],
        ),
        (
            SignalState::Skip,
            [0b00001, 0b00010, 0b00100, 0b01000, 0b10000],
        ),
        (SignalState::Error, [0b00100, 0b00100, 0b00100, 0, 0b00100]),
        (SignalState::Off, [0; 5]),
    ] {
        assert!(ui.equalizer().set_engine(EngineState {
            revision: request.revision,
            rate: 48_000,
            signal,
            ..EngineState::default()
        }));
        ui.render_music_rows_serviced(&mut frame, rows, || {});
        let mut expected = baseline.clone();
        for (row, bits) in glyph.into_iter().enumerate() {
            for column in 0..5 {
                expected.set(3 + column, 9 + row, bits & (0b10000 >> column) != 0);
            }
        }
        assert_eq!(frame, expected, "{signal:?}");
    }
}

#[test]
fn now_playing_volume_replaces_only_secondary_until_timeout() {
    use super::MusicFormat;

    let mut ui = standalone_folder();
    ui.input(Select);
    ui.take_music();
    ui.input(Play);
    ui.volume_limit_index = 1;
    let rows = ["Track.flac", "Soloist", "Browser title", ""];
    let mut frame = Framebuffer::default();
    let mut normal = Framebuffer::default();
    for (format, label) in [
        (MusicFormat::WavPcm16Stereo48k, &b"WAV 16"[..]),
        (MusicFormat::Flac16, b"FLAC 16"),
        (MusicFormat::Flac24, b"FLAC 24"),
        (MusicFormat::Mp3, b"MP3"),
    ] {
        ui.set_music_format(format);
        ui.render_music_rows_serviced(&mut normal, rows, || {});
        let mut expected = Framebuffer::default();
        study_symbol(&mut expected, 2, 0, StudyIcon::Pause, 1);
        study_ink(&mut expected, 13, 0, b"TRACK", false, 1);
        study_ink(&mut expected, 13, 10, b"SOLOIST", true, 1);
        study_ink(&mut expected, 2, 25, b"--:--", false, 1);
        study_ink(
            &mut expected,
            (128 - study_width(label, true)) / 2,
            26,
            label,
            true,
            1,
        );
        study_ink(&mut expected, 100, 25, b"--:--", false, 1);
        assert_frame_rows(&normal, &expected, 0..16);
        assert_frame_rows(&normal, &expected, 25..32);
    }

    ui.input(Rotate(-100));
    ui.render_music_rows_serviced(&mut frame, rows, || {});
    assert_frame_rows(&frame, &normal, 0..9);
    assert_frame_rows(&frame, &normal, 16..32);
    assert!(frame.pixel(47, 10));
    assert!(frame.pixel(47, 9)); // 50% cap on the absolute scale.
    assert!(frame.pixel(81, 12));
    assert!(!frame.pixel(50, 10));
    let mut expected = Framebuffer::default();
    study_ink(
        &mut expected,
        126 - study_width(b"MAX 50%", true),
        10,
        b"MAX 50%",
        true,
        1,
    );
    for y in 9..16 {
        for x in 85..126 {
            assert_eq!(frame.pixel(x, y), expected.pixel(x, y));
        }
    }

    ui.input(Rotate(100));
    ui.tick(1199);
    ui.render_music_rows_serviced(&mut frame, rows, || {});
    assert!(frame.pixel(47, 9));
    assert!(!frame.pixel(14, 10));
    expected = Framebuffer::default();
    study_ink(
        &mut expected,
        126 - study_width(b"MUTE", true),
        10,
        b"MUTE",
        true,
        1,
    );
    for y in 9..16 {
        for x in 85..126 {
            assert_eq!(frame.pixel(x, y), expected.pixel(x, y));
        }
    }
    ui.tick(1);
    ui.render_music_rows_serviced(&mut frame, rows, || {});
    assert_eq!(frame, normal);

    ui.music_status(Transport::Failed);
    ui.render_music_rows_serviced(&mut frame, rows, || {});
    expected = Framebuffer::default();
    expected.text(2, 9, b"AUDIO ERROR", 1, true);
    assert_frame_rows(&frame, &expected, 9..16);
}

#[test]
fn standalone_boots_silently_and_device_navigation_preserves_library_cursor() {
    use crate::device_protocol::{Command, request, serve};

    let mut ui = Ui::standalone();
    let mut frame = Framebuffer::default();
    ui.render(&mut frame);
    assert_ne!(frame, Framebuffer::default());
    assert_eq!(ui.page, Page::Tool(Tool::Music));
    assert_eq!(ui.take_music(), None);
    assert_eq!(ui.take_play(), None);
    assert_eq!(ui.take_library(), None);

    let mut send = |ui: &mut Ui, event| {
        ui.render(&mut frame);
        let (_, decoded) = serve(&request(4, Command::Input(event)), &frame, 0, 0);
        ui.input(decoded.unwrap());
    };
    send(&mut ui, Play);
    assert_eq!(ui.take_library(), Some(LibraryCommand::Retry));
    send(&mut ui, Rotate(4));
    send(&mut ui, Select);
    assert_eq!(ui.take_library(), Some(LibraryCommand::Retry));
    ui.set_card_status(STANDALONE_LIST);
    send(&mut ui, Select);
    assert_eq!(
        ui.take_library(),
        Some(LibraryCommand::Open(LibraryView::Albums))
    );
    send(&mut ui, Back);
    assert_eq!(ui.page, Page::Home);
    assert!(ui.music_selected());
    send(&mut ui, Select);
    send(&mut ui, Rotate(-1));
    send(&mut ui, Select);
    assert_eq!(
        ui.take_library(),
        Some(LibraryCommand::Open(LibraryView::Artists))
    );
    send(&mut ui, Rotate(-1));
    send(&mut ui, Select);
    assert_eq!(
        ui.take_library(),
        Some(LibraryCommand::Open(LibraryView::AllTracks))
    );
}

#[test]
fn nano_library_cards_clamp_and_reopen_the_selected_view() {
    let mut ui = Ui::nano();
    ui.enable_music();
    ui.set_card_status(STANDALONE_LIST);
    ui.input(Select);
    for (detents, view) in [
        (0, LibraryView::Folders),
        (1, LibraryView::Artists),
        (1, LibraryView::Albums),
        (1, LibraryView::Albums),
        (-2, LibraryView::Folders),
        (1, LibraryView::Artists),
    ] {
        ui.input(Rotate(detents));
        ui.input(Select);
        assert_eq!(ui.take_library(), Some(LibraryCommand::Open(view)));
    }
    ui.set_music_directory(STANDALONE_LIST, false, 0, 10);
    ui.set_card_status(Directory::Missing);
    ui.set_card_status(STANDALONE_LIST);
    assert_eq!(
        ui.take_library(),
        Some(LibraryCommand::Open(LibraryView::Artists))
    );
}

#[test]
fn standalone_folder_steps_and_up_uses_host_restored_cursor() {
    let mut ui = standalone_folder();
    ui.input(Previous);
    assert_eq!(ui.music_index(), 0);
    ui.input(Select);
    assert_eq!(ui.take_music(), Some(MusicCommand::Enter(0)));
    ui.set_music_directory(Directory::Unreadable, true, 0, 20);
    ui.input(Select);
    assert_eq!(ui.take_library(), Some(LibraryCommand::Retry));
    ui.input(Back);
    assert_eq!(ui.take_music(), Some(MusicCommand::Up));
    ui.set_music_directory(STANDALONE_LIST, false, 0, 10);
    ui.input(Next);
    assert_eq!(ui.music_index(), 1);
    ui.input(Next);
    assert_eq!(ui.music_index(), 2);
    ui.input(Next);
    assert_eq!(ui.music_index(), 3);
    ui.input(Back);
    ui.input(Back);
    ui.input(Back);
    assert_eq!(ui.page, Page::Home);
}

#[test]
fn standalone_browses_and_advances_against_the_captured_queue() {
    let mut ui = standalone_folder();
    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(1)));
    assert!(ui.music_start_from_browser());

    ui.input(Select);
    ui.input(Previous);
    ui.input(Select);
    assert_eq!(ui.take_music(), Some(MusicCommand::Enter(0)));
    ui.set_music_directory(STANDALONE_LIST, true, 4, 20);
    assert_eq!(ui.transport(), Some(Transport::Playing));
    assert_eq!(ui.music_playing_index(), Some(1));
    assert_eq!(ui.music_index(), 4);
    assert!(!ui.music_now_playing());

    assert_eq!(ui.music_successor(), Some(2));
    ui.music_status(Transport::Finished);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(2)));
    assert!(!ui.music_start_from_browser());
    assert_eq!(ui.music_index(), 4);
    ui.set_music_active_index(Some(4));
    ui.input(Select);
    assert!(ui.music_now_playing());
    assert_eq!(ui.take_music(), None);
    ui.input(Back);
    assert_eq!(ui.take_music(), Some(MusicCommand::Stop));
    assert_eq!(ui.take_library(), Some(LibraryCommand::Restore(10, 2)));
    ui.set_music_directory(STANDALONE_LIST, false, 2, 10);
    assert_eq!(ui.music_index(), 2);
}

#[test]
fn now_playing_volume_wheel_accelerates_and_resets_on_reverse_or_timeout() {
    let mut ui = standalone_folder();
    ui.input(Play);

    for (delay_ms, detent, expected) in [
        (0, -1, 16),
        (100, -1, 17),
        (99, -1, 19),
        (40, -1, 22),
        (40, -1, 26),
        (40, -1, 30),
        (40, 1, 29),
        (40, 1, 27),
        (100, 1, 26),
        (40, 1, 24),
    ] {
        ui.tick(delay_ms);
        ui.input(Rotate(detent));
        assert_eq!(ui.music_volume(), expected);
    }
}

#[test]
fn now_playing_volume_wheel_clamps_and_keeps_rocker_track_steps() {
    let mut ui = standalone_folder();
    ui.volume_limit_index = 0;
    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(1)));
    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Pause));

    for expected in [16, 18, 21, 25, 25] {
        ui.tick(40);
        ui.input(Rotate(-1));
        assert_eq!(ui.music_volume(), expected);
    }
    ui.input(Next);
    assert_eq!(ui.music_playing_index(), Some(2));
    assert_eq!(ui.music_volume(), 25);
    ui.input(Previous);
    assert_eq!(ui.music_playing_index(), Some(1));
    assert_eq!(ui.music_volume(), 25);

    for expected in [24, 22, 19, 15, 11, 7, 3, 0, 0] {
        ui.tick(40);
        ui.input(Rotate(1));
        assert_eq!(ui.music_volume(), expected);
    }
    ui.input(Rotate(-1));
    assert_eq!(ui.music_volume(), 1);
}

#[test]
fn volume_wheel_batches_and_browser_navigation_keep_their_detent_counts() {
    let mut ui = standalone_folder();
    ui.input(Play);
    ui.input(Rotate(-1));
    ui.input(Rotate(-1));
    assert_eq!(ui.music_volume(), 18);
    ui.input(Rotate(-3));
    assert_eq!(ui.music_volume(), 21);
    ui.input(Rotate(-1));
    assert_eq!(ui.music_volume(), 22);

    ui.input(Select);
    ui.input(Rotate(3));
    assert_eq!(ui.music_index(), 4);
    assert_eq!(ui.music_volume(), 22);
    ui.input(Play);
    assert!(ui.music_now_playing());
    ui.input(Rotate(-1));
    assert_eq!(ui.music_volume(), 23);
}

#[test]
fn standalone_paused_volume_clamps_and_wake_and_track_changes_preserve_gain() {
    let mut ui = standalone_folder();
    ui.timeout_index = 1;
    assert_eq!(ui.music_volume(), 15);
    ui.input(Select);
    ui.take_music();
    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Pause));
    ui.input(Rotate(i32::MAX));
    assert_eq!(ui.music_volume(), 0);
    assert_eq!(ui.next_change_ms(), Some(1_200));
    let mut frame = Framebuffer::default();
    ui.render_with_title(&mut frame, "Track.wav");
    let readout = frame.clone();
    ui.tick(1_200);
    ui.render_with_title(&mut frame, "Track.wav");
    assert_ne!(readout, frame);
    ui.input(Rotate(i32::MIN));
    assert_eq!(ui.music_volume(), 100);
    ui.tick(15_000);
    ui.input(Rotate(-15));
    assert!(!ui.asleep());
    assert_eq!(ui.music_volume(), 100);

    ui.input(Next);
    assert_eq!(ui.transport(), Some(Transport::Paused));
    assert_eq!(ui.take_music(), Some(MusicCommand::Stop));
    ui.input(Select);
    ui.input(Rotate(4));
    assert_eq!(ui.music_volume(), 100);
    ui.input(Play);
    assert!(ui.music_now_playing());
    assert_eq!(ui.take_music(), None);
    ui.input(Rotate(25));
    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(2)));
    assert_eq!(ui.music_volume(), 75);

    ui.input(Select);
    ui.input(Select);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(5)));
    assert!(ui.music_start_from_browser());
    assert_eq!(ui.music_volume(), 75);
    assert_eq!(ui.take_play(), None);
}

#[test]
fn standalone_natural_end_stops_and_card_removal_clears_playback() {
    let mut ui = standalone_folder();
    ui.input(Rotate(i32::MAX));
    ui.input(Select);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(12)));
    assert_eq!(ui.music_successor(), None);
    ui.music_status(Transport::Finished);
    assert_eq!(ui.take_music(), Some(MusicCommand::Stop));
    assert_eq!(ui.transport(), None);
    assert_eq!(ui.music_index(), 12);
    assert!(!ui.music_now_playing());
    ui.music_status(Transport::Finished);
    assert_eq!(ui.take_music(), None);

    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(12)));
    ui.set_card_status(Directory::Missing);
    ui.set_card_status(Directory::Missing);
    assert_eq!(ui.take_music(), Some(MusicCommand::Stop));
    assert_eq!(ui.music_playing_index(), None);
    ui.input(Play);
    assert_eq!(ui.take_library(), Some(LibraryCommand::Retry));
}

#[test]
fn standalone_eof_during_pause_keeps_the_next_track_paused() {
    let mut ui = standalone_folder();
    ui.input(Select);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(1)));
    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Pause));
    ui.music_status(Transport::Finished);
    assert_eq!(ui.take_music(), Some(MusicCommand::Stop));
    assert_eq!(ui.music_playing_index(), Some(2));
    assert_eq!(ui.transport(), Some(Transport::Paused));
    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(2)));
}

#[test]
fn nano_missing_sd_shows_insert_and_requires_a_click() {
    let mut ui = Ui::nano();
    ui.enable_music();
    ui.input(Select);
    let mut frame = Framebuffer::default();
    ui.render(&mut frame);
    assert_study_frame(&frame, 0x48beb3a6);
    ui.input(Play);
    assert_eq!(ui.take_library(), None);
    ui.input(Select);
    assert_eq!(ui.take_library(), Some(LibraryCommand::Retry));
    ui.set_card_status(Directory::Reading);
    ui.input(Select);
    assert_eq!(ui.take_library(), None);
    ui.set_card_status(STANDALONE_LIST);
    assert_eq!(
        ui.take_library(),
        Some(LibraryCommand::Open(LibraryView::Folders))
    );
    ui.set_music_directory(STANDALONE_LIST, false, 0, 0);
    ui.input(Back);
    ui.render(&mut frame);
    assert_study_frame(&frame, 0x5ab497c3);
    ui.input(Back);
    assert!(!ui.music_open());
}

#[test]
fn standalone_stop_uses_the_current_track_position_in_the_visible_list() {
    let mut ui = standalone_folder();
    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(1)));
    ui.set_music_active_index(Some(3));
    ui.input(Back);
    assert_eq!(ui.take_music(), Some(MusicCommand::Stop));
    assert_eq!(ui.take_library(), None);
    assert_eq!(ui.music_index(), 3);
}

// FNV-1a over the study's row-major, MSB-left framebuffer bytes.
fn assert_study_frame(frame: &Framebuffer, expected: u32) {
    let mut hash = 0x811c9dc5u32;
    for y in 0..32 {
        for x in (0..128).step_by(8) {
            let mut byte = 0u8;
            for bit in 0..8 {
                byte = (byte << 1) | u8::from(frame.pixel(x + bit, y));
            }
            hash = (hash ^ u32::from(byte)).wrapping_mul(0x01000193);
        }
    }
    assert_eq!(hash, expected, "frame digest {hash:08x}");
}

fn assert_dots(ui: &Ui, count: usize, selected: usize) {
    let mut frame = Framebuffer::default();
    ui.render(&mut frame);
    for i in 0..count {
        if matches!(ui.page, Page::Tool(_)) && !ui.music_open() {
            let left = 54 + i * 4;
            for x in left..left + 3 {
                assert_eq!(frame.pixel(x, 2), i == selected, "dot {i}");
                assert_eq!(frame.pixel(x, 3), i == selected, "dot {i}");
                assert!(frame.pixel(x, 4), "dot {i}");
            }
            assert!(!frame.pixel(left + 3, 4), "gap after dot {i}");
        } else {
            let left = 127 - count * 6 + i * 6;
            for dx in 0..6 {
                for y in 0..5 {
                    let lit = if i == selected {
                        dx < 5
                    } else {
                        (1..4).contains(&dx) && y == 2
                    };
                    assert_eq!(frame.pixel(left + dx, y), lit, "dot {i} ({dx}, {y})");
                }
            }
        }
    }
}

#[test]
fn grouped_home_tools_and_finite_choices_have_local_dots() {
    let mut ui = Ui::nano();
    ui.enable_music();
    ui.set_card_status(STANDALONE_LIST);
    ui.enable_usb();
    for (index, item) in [
        HomeItem::Player,
        HomeItem::Tools,
        HomeItem::Usb,
        HomeItem::Settings,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(ui.home_item(), item);
        assert_dots(&ui, 4, index);
        ui.nano_input(Next);
    }
    assert_eq!(ui.home_item(), HomeItem::Settings);
    assert_dots(&ui, 4, 3);
    ui.nano_input(Rotate(i32::MIN));
    ui.nano_input(Select);
    assert!(ui.music_open());
    for index in 0..3 {
        assert_dots(&ui, 3, index);
        ui.nano_input(Rotate(1));
    }
    assert_dots(&ui, 3, 2);
    ui.nano_input(Back);
    ui.nano_input(Next);
    ui.nano_input(Select);
    for (index, tool) in [
        Tool::Tone,
        Tool::Notes,
        Tool::Waveform,
        Tool::Noise,
        Tool::Sweep,
        Tool::Stereo,
        Tool::Bench,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!((ui.page, ui.tool()), (Page::Tools, tool));
        assert_dots(&ui, 7, index);
        if matches!(
            tool,
            Tool::Waveform | Tool::Noise | Tool::Sweep | Tool::Stereo
        ) {
            ui.nano_input(Select);
            let count = ui.options().len();
            assert_dots(&ui, count, 0);
            ui.nano_input(Rotate(i32::MAX));
            assert_dots(&ui, count, count - 1);
            ui.nano_input(Back);
        }
        ui.nano_input(Next);
    }
    assert_eq!(ui.tool(), Tool::Bench);
    assert_dots(&ui, 7, 6);
    ui.nano_input(Back);
    assert_eq!(ui.home_item(), HomeItem::Tools);
    ui.nano_input(Select);
    assert_eq!(ui.tool(), Tool::Bench);
}

#[test]
fn settings_preview_values_commit_on_click_and_cancel_on_back() {
    let mut ui = Ui::nano();
    focus_timeout(&mut ui);
    assert_eq!(ui.settings_len(), 3);
    assert_dots(&ui, 3, 0);
    ui.nano_input(Next);
    assert_eq!(ui.setting, 1);
    ui.nano_input(Previous);
    ui.enable_music();
    assert_eq!(ui.settings_len(), 8);
    for (row, initial, steps) in [
        (0, 0usize, 1),
        (1, 3, -1),
        (2, 0, 1),
        (3, 3, -1),
        (STARTUP_VOLUME, 0, 2),
        (FIXED_VOLUME, 15, 25),
    ] {
        assert_eq!(ui.setting, row);
        assert_dots(&ui, 8, row);
        ui.nano_input(WheelClick);
        assert_eq!(ui.page, Page::EditSetting);
        let mut frame = Framebuffer::default();
        ui.render(&mut frame);
        if row >= 2 {
            assert!((24..32).all(|y| (22..128).all(|x| !frame.pixel(x, y))));
        }
        ui.nano_input(Rotate(steps));
        let new = initial.wrapping_add_signed(steps as isize);
        assert_eq!(ui.setting_edit, new);
        assert_eq!(ui.setting_value(), initial);
        ui.nano_input(WheelHold);
        assert_eq!(ui.page, Page::Settings);
        ui.nano_input(WheelClick);
        assert_eq!(ui.setting_edit, initial);
        ui.nano_input(Rotate(steps));
        ui.nano_input(WheelClick);
        assert_eq!(ui.page, Page::Settings);
        assert_eq!(ui.setting_value(), new);
        ui.nano_input(Next);
    }
    ui.nano_input(Back);
    assert_eq!((ui.page, ui.home_item()), (Page::Home, HomeItem::Settings));
    assert_eq!(ui.timeout_index, 1);
    assert_eq!(ui.auto_power_off_ms(), 180_000);
    assert!(ui.auto_advance_off);
    assert_eq!(ui.volume_limit(), 75);
    assert_eq!(ui.music_volume(), 15);
    assert_eq!(ui.settings_bytes(), [2, 15, 2, 1, 2, 1, 2, 40]);

    let mut boot = Ui::nano();
    assert!(boot.restore_settings(ui.settings_bytes()));
    assert_eq!(boot.music_volume(), 40);
    boot.enable_music();
    assert_eq!(boot.settings_bytes(), [2, 40, 2, 1, 2, 1, 2, 40]);
    boot.quiet_music_start();
    assert_eq!(boot.music_volume(), 15);
}

#[test]
fn settings_restore_applies_each_startup_mode_and_limit() {
    let mut ui = Ui::nano();
    ui.enable_music();
    assert_eq!(ui.settings_bytes(), [2, 15, 3, 0, 3, 0, 0, 15]);
    for (mode, last, fixed, expected) in [
        (0, 70, 90, 15),
        (0, 8, 90, 8),
        (0, 0, 90, 0),
        (1, 0, 90, 0),
        (1, 24, 90, 24),
        (1, 70, 90, 25),
        (2, 1, 90, 25),
        (2, 1, 11, 11),
        (2, 1, 0, 0),
    ] {
        assert!(ui.restore_settings([1, last, 0, 3, 5, 1, mode, fixed]));
        assert_eq!(ui.settings_bytes(), [3, expected, 0, 3, 5, 1, mode, fixed]);
        assert_eq!(ui.music_volume(), expected);
    }
}

#[test]
fn settings_restore_rejects_invalid_payloads_before_mutation() {
    let mut ui = Ui::nano();
    ui.enable_music();
    let original = [1, 0, 2, 2, 4, 0, 1, 35];
    assert!(ui.restore_settings(original));

    let valid = [1, 50, 3, 3, 5, 1, 1, 100];
    for (index, invalid) in [
        (0, 0),
        (0, 4),
        (1, 101),
        (2, 4),
        (3, 4),
        (4, 6),
        (5, 2),
        (6, 3),
        (7, 101),
    ] {
        let mut bytes = valid;
        bytes[index] = invalid;
        assert!(!ui.restore_settings(bytes), "accepted invalid byte {index}");
        assert_eq!(ui.settings_bytes(), [3, 0, 2, 2, 4, 0, 1, 35]);
    }
    assert!(ui.restore_settings(valid));
    assert_eq!(ui.settings_bytes(), [3, 50, 3, 3, 5, 1, 1, 100]);
}

#[test]
fn wheel_position_menu_commits_cancels_and_restores_legacy() {
    let mut ui = Ui::nano();
    assert!(ui.wheel_right());
    focus_timeout(&mut ui);
    ui.input(Rotate(2));
    assert_eq!(ui.setting, 2);
    ui.input(WheelClick);
    assert_eq!(ui.page, Page::DisplaySettings);
    ui.input(WheelClick);
    assert_eq!(ui.page, Page::EditWheelPosition);
    ui.input(Rotate(-1));
    assert!(ui.wheel_right());
    ui.input(Back);
    assert!(ui.wheel_right());
    ui.input(WheelClick);
    assert_eq!(ui.setting_edit, 1);
    ui.input(Rotate(-1));
    ui.input(WheelClick);
    assert!(!ui.wheel_right());
    assert_eq!(ui.settings_bytes()[0], 3);
    let mut restored = Ui::nano();
    assert!(restored.restore_settings(ui.settings_bytes()));
    assert!(!restored.wheel_right());
    assert!(restored.restore_settings([1, 42, 2, 1, 4, 1, 1, 30]));
    assert!(!restored.wheel_right());
    assert_eq!(restored.settings_bytes(), [3, 42, 2, 1, 4, 1, 1, 30]);
    assert!(restored.restore_settings([2, 42, 2, 1, 4, 1, 1, 30]));
    assert!(restored.wheel_right());
}

#[test]
fn auto_power_off_exposes_only_the_committed_delay() {
    let mut ui = Ui::nano();
    assert_eq!(ui.auto_power_off_ms(), 300_000);
    ui.tick(300_000);
    assert!(!ui.asleep(), "the screen is always on by default");

    focus_timeout(&mut ui);
    ui.input(Rotate(1));
    assert_eq!(SETTINGS[ui.setting].0, b"AUTO POWER OFF");
    ui.input(WheelClick);
    ui.input(Rotate(i32::MIN));
    assert_eq!(ui.auto_power_off_ms(), 300_000);
    ui.input(WheelClick);
    assert_eq!(ui.auto_power_off_ms(), 0);
    for (label, delay_ms) in [
        (&b"1 MIN"[..], 60_000),
        (b"3 MIN", 180_000),
        (b"5 MIN", 300_000),
        (b"10 MIN", 600_000),
        (b"15 MIN", 900_000),
    ] {
        ui.input(WheelClick);
        ui.input(Rotate(1));
        assert_eq!(SETTINGS[ui.setting].1[ui.setting_edit], label);
        ui.input(WheelClick);
        assert_eq!(ui.auto_power_off_ms(), delay_ms);
    }
}

#[test]
fn auto_advance_off_stops_at_natural_eof_from_playback_and_browser() {
    for browse in [false, true] {
        let mut ui = standalone_folder();
        for event in [
            Back,
            Back,
            Back,
            Rotate(i32::MAX),
            Select,
            Rotate(2),
            Select,
            Rotate(1),
            Select,
        ] {
            ui.input(event);
        }
        assert!(ui.auto_advance_off);
        for event in [Back, Rotate(i32::MIN), Select, Select, Select] {
            ui.input(event);
        }
        assert_eq!(
            ui.take_library(),
            Some(LibraryCommand::Open(LibraryView::Folders))
        );
        ui.set_music_directory(STANDALONE_LIST, false, 1, 10);
        ui.input(Play);
        assert_eq!(ui.take_music(), Some(MusicCommand::Start(1)));
        ui.input(Next);
        assert_eq!(ui.take_music(), Some(MusicCommand::Start(2)));
        if browse {
            ui.input(Select);
        }
        assert_eq!(ui.music_successor(), None);
        ui.music_status(Transport::Finished);
        assert_eq!(ui.take_music(), Some(MusicCommand::Stop));
        assert_eq!(ui.music_playing_index(), None);
        assert_eq!(ui.transport(), None);
    }
}

#[test]
fn player_volume_limit_clamps_turns_and_discards_gain_above_the_cap() {
    let mut ui = standalone_folder();
    ui.input(Play);
    assert_eq!(ui.music_volume(), 15);
    ui.input(Rotate(i32::MIN));
    assert_eq!(ui.music_volume(), 100);
    for event in [
        Back,
        Back,
        Back,
        Back,
        Rotate(i32::MAX),
        Select,
        Rotate(3), // Volume limit
        Select,
        Rotate(i32::MIN),
        Select,
    ] {
        ui.input(event);
    }
    assert_eq!(ui.volume_limit(), 25);
    assert_eq!(ui.music_volume(), 25);
    for event in [Back, Rotate(i32::MIN), Select, Select, Select] {
        ui.input(event);
    }
    assert_eq!(
        ui.take_library(),
        Some(LibraryCommand::Open(LibraryView::Folders))
    );
    ui.set_music_directory(STANDALONE_LIST, false, 1, 10);
    ui.input(Play);
    ui.input(Rotate(i32::MIN));
    assert_eq!(ui.music_volume(), 25);
    ui.input(Play);
    ui.input(Rotate(i32::MAX));
    assert_eq!(ui.music_volume(), 0);
    ui.input(Rotate(-100));
    assert_eq!(ui.music_volume(), 25);
    for event in [
        Back,
        Back,
        Back,
        Back,
        Rotate(i32::MAX),
        Select,
        Select,
        Rotate(i32::MAX),
        Select,
    ] {
        ui.input(event);
    }
    assert_eq!(ui.volume_limit(), 100);
    assert_eq!(ui.music_volume(), 25);
}

#[test]
fn headphone_session_starts_quiet_and_preserves_zero() {
    let mut ui = standalone_folder();
    ui.input(Play);
    ui.input(Rotate(-85));
    assert_eq!(ui.music_volume(), 100);
    ui.quiet_music_start();
    assert_eq!(ui.music_volume(), 15);
    ui.input(Rotate(15));
    ui.quiet_music_start();
    assert_eq!(ui.music_volume(), 0);
}

#[test]
fn live_tool_focuses_each_editor_and_edits_without_play_requests() {
    use Signal::*;
    for (position, tool, start, rotated) in [
        (1, Tool::Tone, Sine(440), Sine(441)),
        (2, Tool::Notes, Sine(440), Sine(466)),
        (3, Tool::Waveform, Square(440), Triangle(440)),
        (4, Tool::Noise, White, Pink),
        (5, Tool::Sweep, Linear, Log),
        (6, Tool::Stereo, Left, Right),
        (7, Tool::Bench, BenchTest, BenchTest),
    ] {
        let mut ui = Ui::nano();
        focus_tool(&mut ui, position);
        assert_eq!(ui.nano_input(Play), Some(start));
        ui.begin_live_tool();
        assert_eq!(ui.page, Page::Tool(tool));
        assert_eq!(ui.live_tool_input(Play), Some(start));
        assert!(ui.live_tool_paused());
        assert_eq!(ui.live_tool_input(Rotate(1)), Some(rotated));
        assert!(ui.live_tool_paused());
        assert_eq!(ui.live_tool_input(Play), Some(rotated));
        assert!(!ui.live_tool_paused());
        assert_eq!(ui.take_play(), None);
        assert_eq!(ui.live_tool_input(Back), None);
        ui.end_live_tool();
        assert_eq!(ui.page, Page::Tool(tool));
        assert_eq!(ui.nano_input(Play), Some(rotated));
    }
}

#[test]
fn live_notes_from_tools_opens_the_note_requested_from_the_tuned_sine() {
    let mut ui = Ui::nano();
    focus_tool(&mut ui, 1);
    ui.nano_input(Select);
    ui.nano_input(Rotate(70));
    ui.nano_input(Back);
    ui.nano_input(Rotate(1));
    assert_eq!(ui.hz(), 510);
    assert_eq!(ui.nano_input(Play), Some(Signal::Sine(523)));

    ui.begin_live_tool();
    assert_eq!(ui.page, Page::Tool(Tool::Notes));
    assert_eq!(NOTES[ui.note_index], 523);
    assert_eq!(ui.live_tool_input(Play), Some(Signal::Sine(523)));
    assert_eq!(ui.live_tool_input(Select), Some(Signal::Sine(523)));
    assert_eq!(ui.hz(), 523);
}

#[test]
fn nano_stereo_card_shows_channel_and_editor_shows_frequency_without_a_duration() {
    let mut ui = Ui::nano();
    focus_tool(&mut ui, 6);

    let (mut frame, mut expected) = (Framebuffer::default(), Framebuffer::default());
    ui.render(&mut frame);
    assert_study_frame(&frame, 0x0a211aaa);
    ui.nano_input(Select);
    ui.render(&mut frame);
    expected.text(99, 0, b"1K Hz", 1, true);
    for y in 0..8 {
        for x in 90..128 {
            assert_eq!(frame.pixel(x, y), expected.pixel(x, y), "({x}, {y})");
        }
    }
}

#[test]
fn live_waveform_switches_shape_fine_and_coarse_tuning() {
    use Signal::*;
    let mut ui = Ui::nano();
    focus_tool(&mut ui, 3);
    assert_eq!(ui.nano_input(Play), Some(Square(440)));
    ui.begin_live_tool();
    assert_eq!(ui.live_tool_input(Select), Some(Square(440)));
    assert_eq!(ui.live_tool_input(Rotate(1)), Some(Square(441)));
    assert_eq!(ui.live_tool_input(Select), Some(Square(441)));
    assert_eq!(ui.live_tool_input(Rotate(1)), Some(Square(541)));
    assert_eq!(ui.live_tool_input(Rotate(i32::MAX)), Some(Square(MAX_HZ)));
    assert_eq!(ui.live_tool_input(Rotate(i32::MIN)), Some(Square(MIN_HZ)));
    assert_eq!(ui.live_tool_input(Select), Some(Square(MIN_HZ)));
    assert_eq!(ui.live_tool_input(Rotate(1)), Some(Triangle(MIN_HZ)));
}

#[test]
fn live_tool_volume_feedback_expires_and_waking_consumes_input() {
    let mut ui = Ui::nano();
    ui.enable_music();
    ui.timeout_index = 1;
    ui.volume_limit_index = 0;
    ui.volume = 24;
    focus_tool(&mut ui, 1);
    assert_eq!(ui.nano_input(Play), Some(Signal::Sine(440)));
    ui.begin_live_tool();
    assert_eq!(ui.live_tool_input(Next), Some(Signal::Sine(440)));
    assert_eq!(ui.live_tool_input(Next), Some(Signal::Sine(440)));
    assert_eq!(ui.music_volume(), 25);

    let mut frame = Framebuffer::default();
    ui.render(&mut frame);
    assert_study_frame(&frame, 0x6f28b2d9);

    assert_eq!(ui.next_change_ms(), Some(VOLUME_FEEDBACK_MS));
    ui.tick(VOLUME_FEEDBACK_MS);
    ui.render(&mut frame);
    assert_study_frame(&frame, 0x126a095e);

    ui.tick(15_000);
    ui.render(&mut frame);
    assert_eq!(frame, Framebuffer::default());
    assert_eq!(ui.live_tool_input(Play), Some(Signal::Sine(440)));
    assert!(!ui.asleep());
    assert!(ui.live_tool_paused());
    ui.tick(15_000);
    assert!(ui.asleep());
    assert_eq!(ui.live_tool_input(Play), Some(Signal::Sine(440)));
    assert!(!ui.asleep());
    assert!(ui.live_tool_paused());

    ui.render(&mut frame);
    assert_study_frame(&frame, 0x2816268a);
    assert_eq!(ui.live_tool_input(Previous), Some(Signal::Sine(440)));
    assert_eq!(ui.music_volume(), 24);
}

#[test]
fn live_bench_progress_uses_playback_time_and_retains_natural_completion() {
    let mut ui = Ui::nano();
    ui.timeout_index = 1;
    focus_tool(&mut ui, 7);
    assert_eq!(ui.nano_input(Play), Some(Signal::BenchTest));
    ui.begin_live_tool();
    assert_eq!(ui.bench_elapsed, Some(0));
    ui.set_bench_elapsed(750);
    ui.tick(15_000);
    assert!(!ui.asleep());

    let mut frame = Framebuffer::default();
    ui.render(&mut frame);
    assert!(frame.pixel(3, 28));
    ui.live_tool_input(Play);
    ui.tick(15_000);
    ui.set_bench_elapsed(750);
    assert!(ui.asleep());
    assert_eq!(ui.bench_elapsed, Some(750));
    ui.live_tool_input(Play);
    assert!(ui.live_tool_paused());
    ui.live_tool_input(Play);
    assert!(!ui.live_tool_paused());

    ui.set_bench_elapsed(BENCH_DURATION_MS);
    ui.end_live_tool();
    assert_eq!(ui.bench_elapsed, Some(BENCH_DURATION_MS));
    ui.render(&mut frame);
    assert!(frame.pixel(61, 28));

    assert_eq!(ui.nano_input(Play), Some(Signal::BenchTest));
    ui.begin_live_tool();
    assert_eq!(ui.bench_elapsed, Some(0));
    ui.set_bench_elapsed(1000);
    ui.end_live_tool();
    assert_eq!(ui.bench_elapsed, None);
}

#[test]
fn empty_and_full_music_lists_allow_back_without_hint_or_retry() {
    let mut ui = standalone_folder();
    for directory in [
        Directory::Loaded {
            folders: 0,
            tracks: 0,
        },
        Directory::TooDeep,
        Directory::TooLarge,
    ] {
        ui.set_music_directory(directory, true, 0, 10);
        let mut frame = Framebuffer::default();
        ui.render(&mut frame);
        assert!((22..128).any(|x| (10..18).any(|y| frame.pixel(x, y))));
        assert!((22..128).all(|x| (24..32).all(|y| !frame.pixel(x, y))));
        ui.input(Select);
        ui.input(Play);
        assert_eq!(ui.take_library(), None);
        assert_eq!(ui.take_music(), None);
        ui.input(Back);
        assert_eq!(ui.take_music(), Some(MusicCommand::Up));
    }
}

#[test]
fn failed_track_keeps_its_title_and_waits_for_skip_or_back() {
    let mut ui = standalone_folder();
    ui.input(Select);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(1)));
    ui.input(Select);
    ui.music_status(Transport::Failed);
    let (mut frame, mut expected) = (Framebuffer::default(), Framebuffer::default());
    ui.render_with_title(&mut frame, "Broken.wav");
    study_ink(&mut expected, 13, 0, b"BROKEN", false, 1);
    expected.text(2, 9, b"AUDIO ERROR", 1, true);
    expected.text(2, 25, b"ROCKER SKIP", 1, true);
    assert_frame_rows(&frame, &expected, 0..8);
    assert_frame_rows(&frame, &expected, 8..16);
    assert!((0..66).all(|x| (25..32).all(|y| frame.pixel(x, y) == expected.pixel(x, y))));
    for event in [Play, Select] {
        ui.input(event);
        assert!(ui.music_now_playing());
        assert_eq!(ui.take_music(), None);
    }
    ui.music_status(Transport::Finished);
    assert_eq!(ui.take_music(), None);
    ui.input(Next);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(2)));
    ui.music_status(Transport::Failed);
    ui.input(Back);
    assert_eq!(ui.take_music(), Some(MusicCommand::Stop));
    assert!(!ui.music_now_playing());
}

#[test]
fn connected_usb_file_shows_host_eject_then_wheel_hold() {
    let mut ui = Ui::nano();
    ui.enable_usb();
    for event in [Rotate(2), Select, Rotate(2), Select] {
        ui.input(event);
    }
    assert_eq!(ui.take_usb_request(), Some(UsbMode::File));
    ui.set_usb_status(UsbMode::File, UsbStatus::Connected);
    let mut frame = Framebuffer::default();
    ui.render(&mut frame);
    assert_study_frame(&frame, 0x28f9729c);
    ui.set_usb_status(UsbMode::File, UsbStatus::Sharing);
    ui.input(Back);
    assert!(ui.usb_file_busy());
    ui.set_usb_status(UsbMode::File, UsbStatus::Active);
    assert!(!ui.usb_file_busy());
    ui.input(Play);
    assert_eq!(ui.usb_mode(), UsbMode::File);
    ui.input(Back);
    assert_eq!(ui.usb_mode(), UsbMode::Control);
}

#[test]
fn live_sine_tone_labels_wheel_frequency_and_rocker_volume() {
    let mut ui = Ui::nano();
    focus_tool(&mut ui, 1);
    assert_eq!(ui.nano_input(Play), Some(Signal::Sine(ui.hz)));
    ui.begin_live_tool();
    let mut frame = Framebuffer::default();
    ui.render(&mut frame);
    assert_study_frame(&frame, 0x126a095e);
    ui.live_tool_input(Select);
    ui.render(&mut frame);
    assert_study_frame(&frame, 0x797e1542);
    let hz = ui.hz;
    let volume = ui.music_volume();
    ui.live_tool_input(Rotate(1));
    assert!(ui.hz > hz);
    assert_eq!(ui.music_volume(), volume);
    let hz = ui.hz;
    ui.live_tool_input(Previous);
    assert_eq!(ui.hz, hz);
    assert_eq!(ui.music_volume(), volume - 1);
}

#[test]
fn nano_now_playing_wheel_click_toggles_and_hold_browses() {
    let mut ui = standalone_folder();
    ui.nano = true;
    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Start(1)));
    for (gesture, command) in [
        (WheelClick, Some(MusicCommand::Pause)),
        (WheelClick, Some(MusicCommand::Resume)),
        (WheelHold, None),
    ] {
        ui.input(WheelPress);
        ui.input(gesture);
        ui.input(WheelRelease);
        assert_eq!(ui.take_music(), command);
        assert_eq!(ui.music_now_playing(), gesture == WheelClick);
    }
    assert_eq!(ui.transport(), Some(Transport::Playing));
    assert_eq!(ui.music_index(), 1);
    ui.input(Play);
    ui.music_status(Transport::Failed);
    ui.input(WheelHold);
    assert!(!ui.music_now_playing());
}

#[test]
fn stage_navigation_cards_and_lists_but_keep_telemetry_sparse() {
    let mut ui = Ui::standalone();
    assert!(ui.stage_navigation());
    ui.set_card_status(STANDALONE_LIST);
    ui.input(Select);
    assert!(ui.stage_navigation());
    assert!(!ui.music_list_visible());
    let mut ui = standalone_folder();
    assert!(ui.stage_navigation());
    ui.input(Play);
    assert!(!ui.stage_navigation());
    ui.input(Select);
    assert!(ui.stage_navigation());
}

fn usb_dac() -> Ui {
    let mut ui = Ui::nano();
    ui.enable_usb();
    for event in [Rotate(2), Select, Rotate(1), Select] {
        ui.input(event);
    }
    assert_eq!(ui.take_usb_request(), Some(UsbMode::Dac));
    ui.set_usb_status(UsbMode::Dac, UsbStatus::Connected);
    ui
}

#[test]
fn usb_dac_peq_enabled_shows_skip_without_changing_status_meters_or_exit() {
    use peq::{EngineState, Policy, SignalState};

    let [mut disabled, mut enabled] = [false, true].map(|enabled| {
        let mut ui = Ui::nano();
        ui.enable_usb();
        ui.equalizer().restore(None, enabled, Policy::Manual);
        let request = ui.equalizer().take_engine_request().unwrap();
        assert_eq!(request.enabled, enabled);
        assert!(ui.equalizer().set_engine(EngineState {
            revision: request.revision,
            rate: 48_000,
            signal: if enabled {
                SignalState::On
            } else {
                SignalState::Off
            },
            ..EngineState::default()
        }));
        for event in [Rotate(2), Select, Rotate(1), Select] {
            ui.nano_input(event);
        }
        assert_eq!(ui.take_usb_request(), Some(UsbMode::Dac));
        ui
    });

    let mut normal = Framebuffer::default();
    let mut frame = Framebuffer::default();
    for (status, label) in [
        (UsbStatus::Waiting, &b"WAITING"[..]),
        (UsbStatus::Connected, b"CONNECTED"),
        (UsbStatus::Active, b"48 KHZ / 16 BIT"),
    ] {
        for ui in [&mut disabled, &mut enabled] {
            ui.set_usb_status(UsbMode::Dac, status);
            if status == UsbStatus::Active {
                assert!(ui.set_usb_dac_peaks(Some([32768, 8192])));
            }
        }
        disabled.render(&mut normal);
        enabled.render(&mut frame);
        let mut header = Framebuffer::default();
        let label_x = 126 - study_width(label, true);
        study_ink(&mut header, label_x, 0, label, true, 1);
        for y in 0..5 {
            for x in label_x..128 {
                assert_eq!(
                    normal.pixel(x, y),
                    header.pixel(x, y),
                    "{status:?} pixel {x},{y}"
                );
            }
        }
        if status == UsbStatus::Active {
            assert!(normal.pixel(11, 9) && normal.pixel(11, 17));
            assert!(normal.pixel(100, 9) && !normal.pixel(100, 17));
        }
        let mut expected = normal.clone();
        // The standard header rule gives way to the five-pixel skip slash.
        for y in 0..5 {
            for x in 43..50 {
                assert_eq!(normal.pixel(x, y), y == 2, "{status:?} pixel {x},{y}");
                expected.set(x, y, x == 48 - y);
            }
        }
        assert_eq!(frame, expected, "{status:?}");
    }

    for ui in [&mut disabled, &mut enabled] {
        for event in [WheelPress, WheelHold, WheelRelease] {
            ui.nano_input(event);
        }
        assert_eq!(ui.usb_mode(), UsbMode::Control);
        assert_eq!(ui.take_usb_request(), None);
        assert!(!ui.set_usb_dac_peaks(Some([32768; 2])));
    }
    disabled.render(&mut normal);
    enabled.render(&mut frame);
    assert_eq!(frame, normal);
}

#[test]
fn usb_dac_volume_uses_player_controls_with_no_music_browser() {
    let mut ui = usb_dac();
    assert!(ui.music.standalone.is_none());
    ui.volume = 32;
    ui.volume_limit_index = 1;
    let mut footer = Framebuffer::default();
    let mut adjusted = Framebuffer::default();
    ui.render(&mut footer);

    for (event, expected) in [(Rotate(-1), 33), (Rotate(-1), 35), (Rotate(1), 34)] {
        ui.nano_input(event);
        assert_eq!(ui.music_volume(), expected);
    }
    ui.nano_input(Rotate(i32::MIN));
    assert_eq!(ui.music_volume(), 50);
    ui.nano_input(Rotate(18));
    assert_eq!(ui.music_volume(), 32);
    ui.render(&mut adjusted);
    assert_eq!(adjusted.changed_pages(&footer), 0b1000);
    assert!(adjusted.pixel(55, 25) && adjusted.pixel(55, 31));

    assert_eq!(ui.next_change_ms(), Some(VOLUME_FEEDBACK_MS));
    ui.tick(VOLUME_FEEDBACK_MS);
    assert_eq!(ui.next_change_ms(), None);
    ui.render(&mut adjusted);
    assert_eq!(adjusted, footer);

    assert!(ui.set_usb_dac_peaks(Some([32768, 8192])));
    ui.nano_input(Rotate(-1));
    ui.nano_input(WheelPress);
    ui.nano_input(WheelPreview(5));
    ui.render(&mut adjusted);
    assert!(adjusted.pixel(11, 9) && adjusted.pixel(11, 17));
    ui.nano_input(WheelHold);
    assert_eq!(ui.usb_mode(), UsbMode::Control);
    assert_eq!(ui.music_volume(), 33);
    assert!(!ui.set_usb_dac_peaks(Some([32768; 2])));
}

#[test]
fn usb_dac_peak_markers_expire_independently_and_reset_at_stream_stop() {
    let mut ui = usb_dac();
    let mut waiting = Framebuffer::default();
    let mut frame = Framebuffer::default();
    ui.render(&mut waiting);
    assert!(!ui.set_usb_dac_peaks(None));
    assert!(ui.set_usb_dac_peaks(Some([0; 2])));
    assert!(!ui.set_usb_dac_peaks(Some([0; 2])));
    assert!(ui.set_usb_dac_peaks(Some([32768, 0])));
    for _ in 0..4 {
        ui.set_usb_dac_peaks(Some([0; 2]));
    }
    assert!(ui.set_usb_dac_peaks(Some([0, 8192])));
    for _ in 0..4 {
        ui.set_usb_dac_peaks(Some([0; 2]));
    }
    ui.render(&mut frame);
    assert!(!frame.pixel(126, 9));
    assert!(frame.pixel(124, 9));
    assert!(frame.pixel(72, 17));
    let previous = frame.clone();
    ui.input(Rotate(10));
    ui.render(&mut frame);
    assert_eq!(frame.changed_pages(&previous), 0b1000);

    ui.input(Rotate(-10));
    ui.tick(VOLUME_FEEDBACK_MS);
    assert!(ui.set_usb_dac_peaks(None));
    ui.render(&mut frame);
    assert_eq!(frame, waiting);
    assert!(ui.set_usb_dac_peaks(Some([0; 2])));
    ui.render(&mut frame);
    assert!(!frame.pixel(124, 9) && !frame.pixel(72, 17));
}

#[test]
fn usb_dac_errors_gate_click_clear_telemetry_and_allow_hold() {
    use UsbDacCause::*;
    for (cause, code, retry) in [
        (Some(RateUnsupported), Some(3), false),
        (Some(ConnectionLost), None, false),
        (None, Some(12), true),
        (None, Some(12), false),
        (None, None, false),
        (Some(ConnectionLost), Some(42), true),
    ] {
        let mut ui = usb_dac();
        ui.input(Rotate(1));
        ui.set_usb_dac_peaks(Some([12345; 2]));
        ui.set_usb_dac_error(UsbDacError { cause, code, retry });
        let volume = ui.music_volume();
        ui.input(Rotate(1));
        assert_eq!(ui.music_volume(), volume);
        assert_eq!(ui.volume_ms, 0);
        assert!(ui.usb.meters.is_none());
        assert!(!ui.set_usb_dac_peaks(Some([1; 2])));
        ui.input(WheelClick);
        assert_eq!(ui.take_usb_request(), retry.then_some(UsbMode::Dac));
        assert_eq!(ui.take_usb_request(), None);
        ui.input(WheelHold);
        assert_eq!(ui.usb_mode(), UsbMode::Control);
        assert!(ui.usb.dac_error.is_none());
    }
}

#[test]
fn nano_internal_source_is_opt_in_and_switches_from_missing_sd() {
    let mut ui = Ui::nano();
    ui.enable_music();
    ui.input(Select);
    ui.input(Select);
    assert_eq!(ui.take_library(), Some(LibraryCommand::Retry));

    let mut ui = Ui::nano();
    ui.enable_internal_storage();
    ui.input(Select);
    ui.input(Select);
    assert_eq!(ui.take_library(), None);
    ui.input(Next);
    ui.input(Select);
    assert!(ui.music_internal());
    assert_eq!(ui.take_library(), Some(LibraryCommand::Retry));
    ui.set_card_status(STANDALONE_LIST);
    ui.input(Select);
    ui.input(Previous);
    ui.input(Select);
    assert!(!ui.music_internal());
    assert_eq!(ui.take_library(), Some(LibraryCommand::Retry));
}

#[test]
fn nano_internal_sources_draw_a_rounded_nine_pixel_focus_band() {
    let mut ui = Ui::nano();
    ui.enable_internal_storage();
    ui.input(Select);
    ui.input(Select);

    let mut frame = Framebuffer::default();
    for (event, top) in [(Previous, 10), (Next, 22)] {
        ui.input(event);
        ui.render(&mut frame);
        // These columns avoid both source labels and the selection arrow.
        for y in 9..32 {
            let band = (top..top + 9).contains(&y);
            let edge = (top + 1..top + 8).contains(&y);
            for (x, lit) in [(0, edge), (110, band), (127, edge)] {
                assert_eq!(frame.pixel(x, y), lit, "band at y={top}, pixel {x},{y}");
            }
        }
    }
}

#[test]
fn timer_choice_lists_distinguish_saved_value_from_cursor() {
    let mut ui = Ui::nano();
    focus_timeout(&mut ui);
    ui.input(Select);
    let mut f = Framebuffer::default();
    ui.render(&mut f);
    assert!(f.pixel(100, 9) && !f.pixel(5, 12)); // checked and focused
    ui.input(Rotate(1));
    ui.render(&mut f);
    assert!(!f.pixel(100, 9) && f.pixel(5, 11)); // saved value stays checked
    assert!(f.pixel(100, 17) && f.pixel(5, 20)); // unchecked cursor
    ui.input(Back);
    assert_eq!(ui.timeout_index, 0);
    ui.input(Rotate(1));
    ui.input(Select);
    ui.render(&mut f);
    assert!(f.pixel(100, 17) && !f.pixel(5, 20));
    ui.input(Rotate(2));
    ui.render(&mut f);
    assert!(f.pixel(100, 25) && f.pixel(5, 28));
    ui.input(Select);
    assert_eq!(ui.auto_power_off_ms(), 900_000);
    ui.input(Select);
    ui.render(&mut f);
    assert!(f.pixel(100, 25) && !f.pixel(5, 28));
}

#[test]
fn nano_settings_stage_cards_editors_and_scrolling_rebuild_title() {
    let mut ui = Ui::nano();
    ui.enable_music();
    focus_timeout(&mut ui);
    assert!(ui.stage_navigation());
    ui.input(Select);
    assert_eq!(ui.page, Page::EditSetting);
    assert!(ui.stage_navigation());
    ui.input(Back);
    ui.input(Rotate(ui.rebuild_library_setting() as i32));
    assert_eq!(ui.setting, ui.rebuild_library_setting());
    assert!(ui.stage_navigation());

    let prefix = b"REBUILD LI";
    assert!(study_width(prefix, true) * 2 <= 94);
    assert!(study_width(b"REBUILD LIB", true) * 2 > 94);
    let mut idle_title = Framebuffer::default();
    study_ink(&mut idle_title, 24, 9, prefix, true, 2);
    ui.tick(749);
    assert!(!ui.nav_scroll_changed("", 0));
    let mut frame = Framebuffer::default();
    ui.render(&mut frame);
    for y in 9..21 {
        for x in 24..121 {
            assert_eq!(frame.pixel(x, y), idle_title.pixel(x, y), "({x}, {y})");
        }
    }

    let mut text = Framebuffer::default();
    study_ink(&mut text, 0, 0, b"REBUILD LIBRARY", true, 2);
    for (elapsed, offset) in [(1, 0), (32, 1)] {
        let previous = ui.nav_scroll_step();
        ui.tick(elapsed);
        assert!(ui.nav_scroll_changed("", previous));
        let mut frame = Framebuffer::default();
        ui.render(&mut frame);
        for y in 9..21 {
            for x in 24..118 {
                assert_eq!(frame.pixel(x, y), text.pixel(x - 24 + offset, y - 9));
            }
        }
        let mut serviced = Framebuffer::default();
        ui.render_during_playback(&mut serviced, &mut || {});
        assert_eq!(serviced, frame);
    }
}

#[test]
fn peq_availability_preserves_every_home_card() {
    for usb in [false, true] {
        let mut baseline = Ui::nano();
        let mut with_peq = Ui::nano();
        if usb {
            baseline.enable_usb();
            with_peq.enable_usb();
        }
        with_peq
            .equalizer()
            .restore(None, false, peq::Policy::Manual);
        assert!(!with_peq.open_equalizer());
        assert_eq!(with_peq.home_len(), baseline.home_len());
        for index in 0..baseline.home_len() {
            assert_eq!((baseline.home_index, with_peq.home_index), (index, index));
            assert_eq!(with_peq.home_item(), baseline.home_item());
            let mut before = Framebuffer::default();
            let mut after = Framebuffer::default();
            baseline.render(&mut before);
            with_peq.render(&mut after);
            assert_eq!(before, after);
            baseline.nano_input(Next);
            with_peq.nano_input(Next);
        }
    }
}

#[test]
fn settings_rebuild_library_queues_once_and_acknowledges_click() {
    for (mut ui, peq_available) in [
        (Ui::nano(), false),
        (Ui::nano(), true),
        (Ui::default(), false),
    ] {
        ui.enable_music();
        if peq_available {
            ui.equalizer().restore(None, false, peq::Policy::Manual);
        }
        focus_timeout(&mut ui);
        let rebuild = SETTINGS.len() + usize::from(peq_available);
        assert_eq!(ui.settings_len(), rebuild + 1);
        ui.input(Rotate(rebuild as i32));
        assert_eq!(ui.setting, rebuild);
        assert_eq!(ui.nav_scroll_changed("", 2), ui.nano);
        assert!(!ui.take_rebuild_library());
        let mut prompt = Framebuffer::default();
        ui.render(&mut prompt);

        ui.nano_input(WheelClick);
        ui.input(Select);
        assert_eq!(ui.page, Page::Settings);
        assert!(ui.take_rebuild_library());
        assert!(!ui.take_rebuild_library());
        let mut accepted = Framebuffer::default();
        ui.render(&mut accepted);
        assert_ne!(accepted, prompt);
        let mut serviced = Framebuffer::default();
        ui.render_during_playback(&mut serviced, &mut || {});
        assert_eq!(serviced, accepted);

        ui.input(Rotate(-1));
        ui.input(Rotate(1));
        ui.render(&mut serviced);
        assert_eq!(serviced, prompt);
        ui.input(Select);
        ui.input(Back);
        assert!(ui.take_rebuild_library());
    }
}
