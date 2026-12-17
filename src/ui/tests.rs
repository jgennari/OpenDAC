use super::*;
use Event::*;

#[test]
fn nano_boots_on_signal_bench_and_only_select_opens_it() {
    let mut ui = Ui::nano();
    assert_eq!(
        (ui.page, ui.tool(), ui.hz()),
        (Page::Home, Tool::SignalBench, 1_000)
    );
    assert!(ui.choice().is_none());
    let mut home = Framebuffer::default();
    ui.render(&mut home);
    let mut title = Framebuffer::default();
    title.text(25, 13, b"SIGNAL BENCH", 1, true);
    for y in 13..20 {
        for x in 25..110 {
            assert_eq!(home.pixel(x, y), title.pixel(x, y));
        }
    }
    assert_eq!(ui.take_play(), None);
    assert_eq!(ui.nano_input(Play), None);
    assert_eq!(ui.nano_input(Select), Some(Signal::Sine(1_000)));
    assert_eq!(ui.take_play(), None);
    assert_eq!(ui.nano_input(Back), None);
    assert_eq!(ui.page, Page::Home);
    let mut after = Framebuffer::default();
    ui.render(&mut after);
    assert_eq!(home, after);

    assert_eq!(ui.nano_input(Next), None);
    assert_eq!(ui.tool(), Tool::Tone);
    assert_eq!(ui.nano_input(Previous), None);
    assert_eq!(ui.tool(), Tool::SignalBench);
}

#[test]
fn nano_music_renders_offline_and_back_keeps_music_highlighted() {
    let mut ui = Ui::nano();
    assert_eq!(ui.nano_input(Rotate(7)), None);
    assert_eq!(ui.nano_input(Select), None);
    assert_eq!(ui.page, Page::Tool(Tool::Music));

    let mut expected = Framebuffer::default();
    expected.text(2, 0, b"MUSIC", 1, true);
    for x in 0..128 {
        expected.set(x, 8, true);
    }
    expected.text(2, 10, b"SD OFFLINE", 2, true);
    expected.text(2, 25, b"BACK", 1, true);
    let mut frame = Framebuffer::default();
    ui.render(&mut frame);
    assert_eq!(frame, expected);
    ui.render_with_title(&mut frame, "Track.wav");
    assert_eq!(frame, expected);

    for event in [Rotate(1), Play, Select, Export] {
        assert_eq!(ui.nano_input(event), None);
        assert_eq!(ui.take_music(), None);
        assert_eq!(ui.take_library(), None);
        assert_eq!(ui.page, Page::Tool(Tool::Music));
    }
    assert_eq!(ui.nano_input(Back), None);
    assert_eq!((ui.page, ui.tool()), (Page::Home, Tool::Music));
    assert_eq!(ui.nano_input(Rotate(-7)), None);
    assert_eq!(ui.tool(), Tool::SignalBench);
}

#[test]
fn nano_tools_preview_the_selected_signal() {
    use Signal::*;
    for (position, change, expected) in [
        (1, 3, Sine(1_003)),
        (2, 1, Sine(1_047)),
        (3, 1, Triangle(1_000)),
        (4, 2, Brown),
        (5, 1, Log),
        (6, 3, AntiPhase),
        (8, 0, BenchTest),
    ] {
        let mut ui = Ui::nano();
        for event in [Rotate(position), Select, Rotate(change)] {
            assert_eq!(ui.nano_input(event), None);
        }
        assert_eq!(ui.nano_input(Play), Some(expected));
        assert_eq!(ui.take_play(), None);
        assert_eq!(ui.nano_input(Back), None);
        assert_eq!(ui.page, Page::Home);
    }

    let mut ui = Ui::nano();
    ui.nano_input(Rotate(3));
    ui.nano_input(Select);
    ui.nano_input(Rotate(2));
    ui.nano_input(Select);
    ui.nano_input(Rotate(5));
    assert_eq!(ui.nano_input(Play), Some(Saw(1_005)));
    ui.nano_input(Back);
    assert_eq!(ui.page, Page::Tool(Tool::Waveform));
}

#[test]
fn nano_screen_and_export_never_request_a_signal() {
    let mut ui = Ui::nano();
    assert_eq!(ui.nano_input(Export), None);
    assert_eq!(ui.take_export(), None);
    ui.nano_input(Rotate(-1));
    assert_eq!(ui.tool(), Tool::Screen);
    assert_eq!(ui.nano_input(Play), None);
    ui.nano_input(Select);
    assert_eq!(ui.nano_input(Play), None);
    assert_eq!(ui.nano_input(Export), None);
    assert_eq!(ui.take_export(), None);
    ui.nano_input(Rotate(1));
    ui.nano_input(Back);
    ui.nano_input(Rotate(1));
    ui.tick(15_000);
    assert!(ui.asleep());
    assert_eq!(ui.nano_input(Select), None);
    assert!(!ui.asleep());
    assert_eq!(ui.nano_input(Select), Some(Signal::Sine(1_000)));
}

#[test]
fn home_wraps_and_back_preserves_the_focused_tool() {
    let mut ui = Ui::default();
    ui.input(Rotate(-1));
    ui.input(Select);
    assert_eq!(ui.page, Page::Tool(Tool::Screen));
    ui.input(Back);
    assert_eq!(ui.page, Page::Home);

    ui.input(Rotate(1));
    ui.input(Select);
    assert_eq!(ui.page, Page::Tool(Tool::Tone));
    ui.input(Back);
    ui.input(Select);
    assert_eq!(ui.page, Page::Tool(Tool::Tone));

    ui.input(Back);
    let steps = i32::MAX - i32::MAX % Tool::ALL.len() as i32 - 1;
    ui.input(Rotate(steps));
    ui.input(Select);
    assert_eq!(ui.page, Page::Tool(Tool::Screen));
}

#[test]
fn tone_step_toggles_and_rotation_clamps_without_overflow() {
    let mut ui = Ui::default();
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
    ui.input(Rotate(1));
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
fn play_captures_frequency_on_every_awake_page() {
    let mut ui = Ui::default();
    for event in [
        None,
        Some(Select),
        Some(Back),
        Some(Rotate(-1)),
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

    ui.input(Rotate(-1));
    ui.input(Select);
    ui.input(Rotate(1));
    ui.input(Select);
    assert_eq!(ui.page, Page::Home);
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
    assert_eq!(ui.take_play(), Some(Signal::Sine(440)));

    ui.input(Select);
    ui.input(Rotate(-1));
    ui.input(Back);
    ui.tick(u32::MAX);
    ui.render(&mut frame);
    assert_eq!(frame, home);
}

#[test]
fn framebuffer_is_packed_and_coordinates_are_clipped() {
    assert_eq!(core::mem::size_of::<Framebuffer>(), 512);
    let mut frame = Framebuffer::default();
    Ui::default().render(&mut frame);
    assert!(frame.pixel(2, 0));
    assert!(frame.pixel(127, 8));
    assert!(!frame.pixel(128, 8));
    assert!(!frame.pixel(0, 32));
    assert!(!frame.pixel(usize::MAX, usize::MAX));
}

#[test]
fn timers_sleep_until_the_next_visible_change() {
    let mut ui = Ui::default();
    assert_eq!(ui.next_change_ms(), None);
    for e in [Rotate(-1), Select, Rotate(1), Select] {
        ui.input(e);
    }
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
    for tool in [0, 1, 2, -1] {
        let mut ui = Ui::default();
        ui.input(Rotate(tool));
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
        (2, &[Square(440), Triangle(440), Saw(440), Sine(440)][..]),
        (3, &[White, Pink, Brown]),
        (4, &[Linear, Log]),
        (5, &[Left, Right, InPhase, AntiPhase]),
    ] {
        let mut ui = Ui::default();
        ui.input(Rotate(steps));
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
        ui.input(Rotate(-steps));
        ui.input(Play);
        assert_eq!(ui.take_play(), Some(Sine(440)));
        ui.input(Rotate(steps));
        ui.input(Select);
        ui.input(Play);
        assert_eq!(ui.take_play().as_ref(), signals.last());
    }
}

#[test]
fn wave_tuning_shares_tone_controls_and_back_returns_to_shapes() {
    let mut ui = Ui::default();
    for event in [
        Rotate(2),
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
    ui.input(Play);
    assert_eq!(ui.take_export(), None);
    assert_eq!(ui.take_play(), Some(Signal::Sine(440)));
    ui.input(Export);
    ui.input(Next);
    assert_eq!(ui.take_play(), None);
    assert_eq!(ui.take_export(), Some(Signal::Sine(440)));
    for event in [Rotate(-1), Select, Rotate(1), Select] {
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
    ui.input(Rotate(6));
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
    ui.input(Rotate(-6));
    ui.input(Play);
    assert_eq!(ui.take_play(), Some(Signal::Sine(440)));
}

#[test]
fn music_oled_distinguishes_entries_and_status_and_honors_sleep() {
    let mut ui = Ui::default();
    for event in [Rotate(-1), Select, Rotate(1), Select] {
        ui.input(event);
    }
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
    for event in [Rotate(-1), Select, Rotate(1), Select] {
        ui.input(event);
    }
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
    assert_eq!(ui.tool(), Tool::Notes);
    ui.input(ui.rocker_event(Previous));
    assert_eq!(ui.tool(), Tool::Tone);
    assert_eq!(ui.hz(), 440);
    ui.input(Select);
    assert_eq!(ui.rocker_event(Next), Next);
}

#[test]
fn bench_play_opens_the_tool_and_reports_stage_progress_and_completion() {
    let mut ui = Ui::default();
    ui.input(Rotate(7));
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
    for event in [Rotate(-1), Select, Rotate(1), Select, Rotate(-1), Play] {
        ui.input(event);
    }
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
    assert_eq!(
        ui.take_library(),
        Some(LibraryCommand::Open(LibraryView::Folders))
    );
    ui.set_music_directory(STANDALONE_LIST, false, 1, 10);
    ui
}

#[test]
fn standalone_boots_silently_and_live_navigation_preserves_library_cursor() {
    use crate::live::{Command, request, serve};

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
        Some(LibraryCommand::Open(LibraryView::AllTracks))
    );
    send(&mut ui, Back);
    assert_eq!(ui.page, Page::Home);
    assert!(ui.music_selected());
    send(&mut ui, Select);
    send(&mut ui, Rotate(-2));
    send(&mut ui, Select);
    assert_eq!(
        ui.take_library(),
        Some(LibraryCommand::Open(LibraryView::Artists))
    );
    send(&mut ui, Rotate(1));
    send(&mut ui, Select);
    assert_eq!(
        ui.take_library(),
        Some(LibraryCommand::Open(LibraryView::Albums))
    );
}

#[test]
fn standalone_folder_pages_and_up_uses_host_restored_cursor() {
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
    assert_eq!(ui.music_index(), 5);
    ui.input(Next);
    assert_eq!(ui.music_index(), 10);
    ui.input(Next);
    assert_eq!(ui.music_index(), 12);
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
fn standalone_paused_volume_clamps_and_wake_and_track_changes_preserve_gain() {
    let mut ui = standalone_folder();
    ui.timeout_index = 1;
    assert_eq!(ui.music_volume(), 15);
    ui.input(Select);
    ui.take_music();
    ui.input(Play);
    assert_eq!(ui.take_music(), Some(MusicCommand::Pause));
    ui.input(Rotate(i32::MIN));
    assert_eq!(ui.music_volume(), 0);
    assert_eq!(ui.next_change_ms(), Some(1_200));
    let mut frame = Framebuffer::default();
    ui.render_with_title(&mut frame, "Track.wav");
    let readout = frame.clone();
    ui.tick(1_200);
    ui.render_with_title(&mut frame, "Track.wav");
    assert_ne!(readout, frame);
    ui.input(Rotate(i32::MAX));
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
    ui.input(Rotate(-25));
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
fn standalone_select_retries_missing_card_from_the_initial_highlight() {
    let mut ui = Ui::standalone();
    ui.input(Select);
    assert_eq!(ui.take_library(), Some(LibraryCommand::Retry));
    ui.set_card_status(STANDALONE_LIST);
    ui.input(Select);
    assert_eq!(
        ui.take_library(),
        Some(LibraryCommand::Open(LibraryView::Folders))
    );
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
