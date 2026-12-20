//! Offline endurance checks for the linked Nano player. All inputs and outputs are virtual.
//! Run with `cargo test --offline --locked --release -p echolab-sim --test nano_endurance -- --ignored --nocapture`.
use echolab::ui::{Directory, Event, Framebuffer, MusicFormat, Ui};
use echolab_sim::nano::Nano;
use std::path::{Path, PathBuf};

const STEP: u32 = 1_000_000;
// The fixtures contain 2.6 s of PCM. Allow for codec preparation and teardown
// on each track as well. The linked player returned to the browser at ~166M.
const ALBUM_STEPS: u32 = 240;
const TRACKS: [&str; 3] = ["A-FLAC.flac", "B-WAVE.wav", "C-MP3.mp3"];
const FORMATS: [MusicFormat; 3] = [
    MusicFormat::Flac24,
    MusicFormat::WavPcm16Stereo48k,
    MusicFormat::Mp3,
];
const WAV_FRAMES: usize = 72_000;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .into()
}

fn read(path: &str) -> Vec<u8> {
    std::fs::read(root().join(path)).unwrap_or_else(|error| panic!("read {path}: {error}"))
}

fn player_image() -> Vec<u8> {
    read(
        &std::env::var("NANO_RX")
            .unwrap_or_else(|_| "target/live-player-verify/thumbv7m-none-eabi/release/menu".into()),
    )
}

fn list_frame(directory: Directory, index: usize, rows: [&str; 4]) -> Framebuffer {
    let mut ui = Ui::standalone();
    ui.set_music_directory(directory, true, index, 1);
    let mut expected = Framebuffer::default();
    ui.render_music_rows_serviced(&mut expected, rows, || {});
    expected
}

fn wave() -> Vec<u8> {
    // The channels have opposite polarity, with the left channel twice as loud.
    // Both polarities repeat throughout the track, including after a restart.
    wave_frames(WAV_FRAMES)
}

fn wave_frames(frames: usize) -> Vec<u8> {
    let size = (frames * 4) as u32;
    let mut wav = Vec::with_capacity(44 + size as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    wav.extend(1_u16.to_le_bytes());
    wav.extend(2_u16.to_le_bytes());
    wav.extend(48_000_u32.to_le_bytes());
    wav.extend(192_000_u32.to_le_bytes());
    wav.extend(4_u16.to_le_bytes());
    wav.extend(16_u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    for frame in 0..frames {
        let sample = if frame % 240 < 120 { 8_192_i16 } else { -8_192 };
        wav.extend(sample.to_le_bytes());
        wav.extend((-sample / 2).to_le_bytes());
    }
    wav
}

fn album() -> Vec<(String, Vec<u8>)> {
    TRACKS
        .into_iter()
        .zip([
            read("board/hello/fixtures/cadence.flac"),
            wave(),
            read("board/tests/fixtures/mp3-pulse.mp3"),
        ])
        .map(|(name, data)| (format!("ALBUM/{name}"), data))
        .collect()
}

fn mount(nano: &mut Nano, files: Vec<(String, Vec<u8>)>) {
    nano.mount(files).expect("change virtual SD media");
}

fn step(nano: &mut Nano, phase: &str) -> Vec<i16> {
    nano.run(STEP)
        .unwrap_or_else(|error| panic!("{phase}: {error}"));
    nano.drain()
}

fn settle(nano: &mut Nano, event: Event, phase: &str) {
    nano.input(event);
    for _ in 0..5 {
        step(nano, phase);
    }
}

// Compare rendered OLED regions. The reference UI never controls Nano.
fn matches_screen(
    nano: &Nano,
    expected: &Framebuffer,
    mut rows: impl Iterator<Item = usize>,
    width: usize,
) -> bool {
    rows.all(|y| {
        (0..width)
            .all(|x| (nano.frame()[128 * (y / 8) + x] >> (y % 8) & 1 != 0) == expected.pixel(x, y))
    })
}

struct Screens {
    album: Framebuffer,
    missing: Framebuffer,
    tracks: [Framebuffer; 3],
    playing: [Framebuffer; 3],
    failed: Framebuffer,
}

fn screens() -> Screens {
    let mut ui = Ui::nano();
    let render = |ui: &Ui, name| {
        let mut frame = Framebuffer::default();
        ui.render_music_serviced(&mut frame, name, || {});
        frame
    };
    ui.enable_music();
    ui.input(Event::Select);
    let missing = render(&ui, "");
    ui.set_card_status(Directory::Loaded {
        folders: 1,
        tracks: 0,
    });
    let album = list_frame(
        Directory::Loaded {
            folders: 1,
            tracks: 0,
        },
        0,
        ["ALBUM", "", "", ""],
    );
    let directory = Directory::Loaded {
        folders: 0,
        tracks: 3,
    };
    let tracks =
        std::array::from_fn(|i| list_frame(directory, i, ["A-FLAC", "B-WAVE", "C-MP3", ""]));
    let playing = std::array::from_fn(|i| {
        ui.set_music_directory(directory, true, i, 2);
        ui.input(Event::Play);
        ui.set_music_format(FORMATS[i]);
        let frame = render(&ui, TRACKS[i]);
        ui.input(Event::Back);
        frame
    });
    ui.input(Event::Play);
    ui.music_status(echolab::ui::Transport::Failed);
    let failed = render(&ui, "");
    Screens {
        album,
        missing,
        tracks,
        playing,
        failed,
    }
}

fn label(nano: &Nano, expected: &Framebuffer) -> bool {
    matches_screen(nano, expected, 0..15, 89)
}

fn show_frame(nano: &Nano) {
    for y in 0..32 {
        let row: String = (0..128)
            .map(|x| {
                if nano.frame()[128 * (y / 8) + x] >> (y % 8) & 1 != 0 {
                    '#'
                } else {
                    ' '
                }
            })
            .collect();
        eprintln!("{}", row.trim_end());
    }
}

fn exact(nano: &Nano, expected: &Framebuffer) -> bool {
    matches_screen(nano, expected, 0..32, 128)
}

fn await_screen(nano: &mut Nano, expected: &Framebuffer, phase: &str) {
    // Folder scans publish each discovered entry before the page is complete.
    for _ in 0..40 {
        if exact(nano, expected) {
            return;
        }
        step(nano, phase);
    }
    show_frame(nano);
    panic!("{phase}: OLED did not show the expected page");
}

fn open_album(nano: &mut Nano, refs: &Screens) {
    settle(nano, Event::Select, "open Player");
    assert!(
        exact(nano, &refs.missing),
        "Player did not show Folders before opening SD"
    );
    settle(nano, Event::Select, "open Folders");
    settle(nano, Event::Select, "open SD card");
    assert!(exact(nano, &refs.album), "SD root did not list ALBUM");
    settle(nano, Event::Select, "open ALBUM");
    await_screen(nano, &refs.tracks[0], "load full ALBUM page");
}

fn boot(refs: &Screens) -> Nano {
    let image = player_image();
    let mut nano = Nano::load(&image).expect("load linked menu152-player ELF");
    mount(&mut nano, album());
    for _ in 0..16 {
        step(&mut nano, "boot");
    }
    open_album(&mut nano, refs);
    nano
}

fn signal(pcm: &[i16]) -> usize {
    assert_eq!(pcm.len() % 2, 0, "unaligned stereo I²S capture");
    pcm.chunks_exact(2)
        .filter(|pair| pair.iter().any(|sample| sample.unsigned_abs() > 16))
        .count()
}

fn wave_polarities(pcm: &[i16]) -> [usize; 2] {
    let mut counts = [0; 2];
    for pair in pcm.chunks_exact(2) {
        let (left, right) = (i32::from(pair[0]), i32::from(pair[1]));
        if left.abs() > 32 && (left + 2 * right).abs() <= 2 {
            counts[usize::from(left < 0)] += 1;
        }
    }
    counts
}

fn quiet(nano: &mut Nano, expected: &Framebuffer, phase: &str) {
    for _ in 0..12 {
        assert_eq!(
            signal(&step(nano, phase)),
            0,
            "{phase}: unexpected I²S signal"
        );
        assert!(
            exact(nano, expected),
            "{phase}: OLED screen did not stay put"
        );
    }
}

fn play_album(nano: &mut Nano, refs: &Screens, phase: &str) {
    nano.input(Event::Play);
    let mut seen = 0;
    let mut audible = [0; 3];
    let mut wave = [0; 2];
    let mut browser_at = None;
    let mut first_screen = [None; 3];
    let mut format_seen = [false; 3];
    let mut first_signal = [None; 3];
    let mut last_signal = [None; 3];
    let mut frames = [0; 3];
    // Each step advances approximately 41.7 ms in the board model.
    for at in 1..=ALBUM_STEPS {
        let pcm = step(nano, phase);
        assert!(
            !matches_screen(nano, &refs.failed, 8..15, 89),
            "{phase}: OLED reported AUDIO ERROR"
        );
        // PCM can become audible before the format row reaches the OLED.
        if let Some(i) = refs
            .playing
            .iter()
            .position(|screen| matches_screen(nano, screen, 0..7, 128))
        {
            assert!(
                i == seen || i + 1 == seen,
                "{phase}: unexpected Now Playing order: saw {} after {seen} tracks",
                TRACKS[i]
            );
            seen = i + 1;
            first_screen[i].get_or_insert(at);
            format_seen[i] |= label(nano, &refs.playing[i]);
            frames[i] += pcm.len() / 2;
            let count = signal(&pcm);
            audible[i] += count;
            if count > 0 {
                first_signal[i].get_or_insert(at);
                last_signal[i] = Some(at);
            }
            if i == 1 {
                for (total, count) in wave.iter_mut().zip(wave_polarities(&pcm)) {
                    *total += count;
                }
            }
        } else if seen == TRACKS.len() && exact(nano, &refs.tracks[2]) {
            browser_at = Some(at);
            break;
        }
    }
    eprintln!(
        "{phase}: Now Playing steps={first_screen:?}, first/last signal steps={first_signal:?}/{last_signal:?}, \
         captured stereo frames={frames:?}, signal frames={audible:?}, WAV polarity counts={wave:?}, \
         browser return step={browser_at:?} (1M instructions per step)"
    );
    if browser_at.is_none() {
        show_frame(nano);
    }
    assert!(
        browser_at.is_some(),
        "{phase}: no EOF return to the MP3 browser row within {ALBUM_STEPS}M instructions \
         (Now Playing tracks: {seen}/3, FLAC/WAV/MP3 signal frames: {audible:?})"
    );
    for (name, (count, showed_format)) in
        TRACKS.into_iter().zip(audible.into_iter().zip(format_seen))
    {
        assert!(
            showed_format,
            "{phase}: {name} did not show its source format"
        );
        assert!(
            count > 10_000,
            "{phase}: {name} produced only {count} audible stereo frames"
        );
    }
    assert!(
        wave.into_iter().all(|count| count > 30_000),
        "{phase}: missing WAV stereo pattern: {wave:?}"
    );
    quiet(nano, &refs.tracks[2], phase);
}

#[test]
#[ignore = "requires the existing linked menu152-player ELF and a release build"]
fn mixed_album_auto_advances_and_restarts() {
    let refs = screens();
    let mut nano = boot(&refs);
    play_album(&mut nano, &refs, "first album pass");
    settle(&mut nano, Event::Rotate(-2), "rewind album selection");
    assert!(
        exact(&nano, &refs.tracks[0]),
        "could not select the FLAC for replay"
    );
    nano.suppress_power_down_done();
    play_album(&mut nano, &refs, "second album pass");
    assert_eq!(nano.suppressed_power_downs(), 3);
}

fn start_wav(nano: &mut Nano, refs: &Screens, phase: &str) -> usize {
    assert!(
        exact(nano, &refs.tracks[1]),
        "{phase}: WAV row not selected"
    );
    nano.input(Event::Play);
    for step_index in 1..=30 {
        let pcm = step(nano, phase);
        if label(nano, &refs.playing[1])
            && wave_polarities(&pcm).into_iter().all(|count| count > 50)
        {
            return step_index;
        }
    }
    show_frame(nano);
    panic!("{phase}: WAV did not show Now Playing with both stereo polarities");
}

#[test]
#[ignore = "requires the existing linked menu152-player ELF and a release build"]
fn manual_stop_and_restart() {
    let refs = screens();
    let mut nano = boot(&refs);
    settle(&mut nano, Event::Rotate(1), "select WAV");
    let start = start_wav(&mut nano, &refs, "start WAV before Stop");
    nano.input(Event::Back);
    // Virtual Back is a ~0.6 s hold. The selected 1.5 s file must still be playing.
    let mut audible_after_back = 0;
    for wait in 1..=36 {
        let pcm = step(&mut nano, "Back/Stop");
        audible_after_back += signal(&pcm);
        assert!(
            !label(&nano, &refs.playing[2]),
            "Back let the queue advance to the MP3"
        );
        if exact(&nano, &refs.tracks[1]) {
            assert!(
                audible_after_back < WAV_FRAMES - 4_000,
                "Back did not cut the WAV short: {audible_after_back} signal frames after Back"
            );
            eprintln!(
                "Back restored WAV browser row after {wait}M instructions, with {audible_after_back} signal frames after Back"
            );
            quiet(&mut nano, &refs.tracks[1], "after manual Stop");
            let restart = start_wav(&mut nano, &refs, "restart WAV after Stop");
            eprintln!("WAV I²S started on step {start}, restarted on step {restart}");
            return;
        }
    }
    show_frame(&nano);
    panic!("Back did not restore the WAV browser row within 36M instructions");
}

#[test]
#[ignore = "requires the existing linked menu152-player ELF and a release build"]
fn eject_during_play_and_reinsert() {
    let refs = screens();
    let mut nano = boot(&refs);
    settle(&mut nano, Event::Rotate(1), "select WAV before ejection");
    nano.suppress_power_down_done();
    start_wav(&mut nano, &refs, "start WAV before ejection");
    mount(&mut nano, vec![]);
    let mut removed = false;
    let mut audible_after_eject = 0;
    for wait in 1..=44 {
        audible_after_eject += signal(&step(&mut nano, "remove active card"));
        if exact(&nano, &refs.missing) {
            eprintln!(
                "NO CARD appeared after {wait}M instructions, with {audible_after_eject} signal frames after eject"
            );
            removed = true;
            break;
        }
    }
    if !removed {
        show_frame(&nano);
    }
    assert!(removed, "ejecting during WAV playback did not show NO CARD");
    assert!(
        audible_after_eject < 2_000,
        "ejection did not promptly silence playback: {audible_after_eject} signal frames"
    );
    quiet(&mut nano, &refs.missing, "card absent after eject");
    mount(&mut nano, album());
    for _ in 0..10 {
        assert_eq!(
            signal(&step(&mut nano, "after reinsertion")),
            0,
            "reinsertion resumed a stale queue"
        );
    }
    settle(&mut nano, Event::Select, "Folders after reinsertion");
    settle(&mut nano, Event::Select, "SD Card retry after reinsertion");
    if !exact(&nano, &refs.album) {
        settle(&mut nano, Event::Select, "open remounted SD card");
    }
    assert!(
        exact(&nano, &refs.album),
        "reinserted SD card did not list ALBUM"
    );
    settle(&mut nano, Event::Select, "open reinserted ALBUM");
    await_screen(&mut nano, &refs.tracks[0], "reload full ALBUM page");
    settle(
        &mut nano,
        Event::Rotate(1),
        "select WAV on the reinserted card",
    );
    let restart = start_wav(&mut nano, &refs, "play WAV after reinsertion");
    eprintln!("WAV I²S resumed on step {restart} after a new Play request");
}

#[test]
#[ignore = "requires the linked player ELF and a release build"]
fn hundred_timed_stops() {
    let refs = screens();
    let mut nano = boot(&refs);
    nano.suppress_power_down_done();
    settle(&mut nano, Event::Rotate(1), "select WAV");
    for cycle in 1..=100 {
        start_wav(&mut nano, &refs, "repeated WAV start");
        nano.input(Event::Back);
        for _ in 0..36 {
            step(&mut nano, "timed Stop");
            assert!(!label(&nano, &refs.playing[2]), "advanced at cycle {cycle}");
            if exact(&nano, &refs.tracks[1]) {
                break;
            }
        }
        assert_eq!(nano.suppressed_power_downs(), cycle);
        quiet(&mut nano, &refs.tracks[1], "between timed stops");
    }
}

#[test]
#[ignore = "requires the linked player ELF and a release build"]
fn pause_resumes_before_timed_stop() {
    let refs = screens();
    let mut nano = boot(&refs);
    nano.suppress_power_down_done();
    settle(&mut nano, Event::Rotate(1), "select WAV");
    start_wav(&mut nano, &refs, "start before pause");
    nano.input(Event::Play);
    for _ in 0..10 {
        step(&mut nano, "pause");
    }
    for _ in 0..12 {
        let pcm = step(&mut nano, "paused");
        assert!(!pcm.is_empty() && pcm.iter().all(|&v| v == 0));
    }
    assert_eq!(nano.suppressed_power_downs(), 0);
    nano.input(Event::Play);
    assert!((0..12).any(|_| {
        wave_polarities(&step(&mut nano, "resume"))
            .into_iter()
            .all(|n| n > 50)
    }));
    nano.input(Event::Back);
    for _ in 0..36 {
        step(&mut nano, "stop after resume");
        if exact(&nano, &refs.tracks[1]) {
            break;
        }
    }
    assert_eq!(nano.suppressed_power_downs(), 1);
    quiet(&mut nano, &refs.tracks[1], "after resume and stop");
}

#[test]
#[ignore = "requires the existing linked menu152-player ELF and a release build"]
fn browse_full_catalog_during_playback() {
    use Event::{Back, Play, Rotate, Select};
    let image = player_image();
    let mut nano = Nano::load(&image).unwrap();
    // Sorted, distinct tags force the compact index to compare every pair.
    // Only the first song needs to outlast the navigation sequence.
    mount(
        &mut nano,
        (0..32)
            .map(|i| {
                (format!("SONG{i:02}.WAV"), {
                    let mut wav = wave_frames(if i == 0 { 480_000 } else { 7200 });
                    let info = format!("LIST\x14\0\0\0INFOIART\x08\0\0\0Artist{i:02}");
                    wav.splice(36..36, info.bytes());
                    let size = (wav.len() - 8) as u32;
                    wav[4..8].copy_from_slice(&size.to_le_bytes());
                    wav
                })
            })
            .collect(),
    );
    for _ in 0..40 {
        step(&mut nano, "index");
    }
    for event in [Select, Rotate(1), Select] {
        settle(&mut nano, event, "Files");
    }
    let expect_page = |nano: &Nano, rows, folders, tracks, at| {
        let expected = list_frame(Directory::Loaded { folders, tracks }, at, rows);
        if !exact(nano, &expected) {
            show_frame(nano);
            panic!("expected rows {rows:?} at index {at}");
        }
    };
    let files = ["SONG00", "SONG01", "SONG02", "SONG03"];
    expect_page(&nano, files, 0, 32, 0);
    nano.input(Play);
    assert!((0..30).any(|_| signal(&step(&mut nano, "Play")) > 100));
    for _ in 0..5 {
        step(&mut nano, "play");
    }
    let browse = |nano: &mut Nano, event| {
        nano.input(event);
        // Allow the rocker to release and the OLED to finish updating.
        for _ in 0..15 {
            let pcm = step(nano, "browse");
            // One million guest instructions at 24 MHz spans 2,000 stereo frames.
            assert_eq!(
                wave_polarities(&pcm).iter().sum::<usize>(),
                2000,
                "lost audio after {event:?}"
            );
        }
    };
    for event in [Select, Back, Rotate(1), Select] {
        browse(&mut nano, event);
    }
    expect_page(
        &nano,
        ["Artist00", "Artist01", "Artist02", "Artist03"],
        32,
        0,
        0,
    );
    browse(&mut nano, Rotate(31));
    expect_page(
        &nano,
        ["Artist28", "Artist29", "Artist30", "Artist31"],
        32,
        0,
        31,
    );
    for event in [Back, Rotate(1), Select] {
        browse(&mut nano, event);
    }
    expect_page(&nano, ["Unknown Album"; 4], 32, 0, 0);
    for event in [Back, Rotate(-2), Select] {
        browse(&mut nano, event);
    }
    expect_page(&nano, files, 0, 32, 0);
}

#[test]
#[ignore = "requires the existing linked menu152-player ELF and a release build"]
fn browse_large_card() {
    use Event::{Rotate, Select};
    let image = player_image();
    let row = |nano: &mut Nano, i: usize| {
        let labels: [String; 4] = std::array::from_fn(|row| {
            let row = i / 4 * 4 + row;
            if row < 805 {
                format!("W{row:04}")
            } else {
                String::new()
            }
        });
        // Both published window sizes (eight folder entries or 32 catalog
        // entries) align to the four-row OLED page.
        let expected = list_frame(
            Directory::Loaded {
                folders: 0,
                tracks: 805,
            },
            i,
            labels.each_ref().map(String::as_str),
        );
        for _ in 0..40 {
            step(nano, "waiting for page");
            if exact(nano, &expected) {
                return;
            }
        }
        show_frame(nano);
        panic!("missing page {labels:?} with W{i:04} selected");
    };
    for files in [true, false] {
        let mut nano = Nano::load(&image).unwrap();
        mount(
            &mut nano,
            (0..805)
                .map(|i| (format!("W{i:04}.WAV"), wave_frames(256)))
                .collect(),
        );
        nano.run(16_000_000).unwrap();
        settle(&mut nano, Select, "Player");
        settle(&mut nano, if files { Rotate(1) } else { Select }, "source");
        settle(&mut nano, Select, "open");
        row(&mut nano, 0);
        settle(&mut nano, Rotate(3), "last row on first display page");
        row(&mut nano, 3);
        settle(&mut nano, Rotate(1), "first row on second display page");
        row(&mut nano, 4);
        settle(&mut nano, Rotate(-4), "return to first display page");
        row(&mut nano, 0);
        if files {
            for i in 1..=25 {
                settle(&mut nano, Rotate(32), "next catalog window");
                row(&mut nano, 32 * i);
            }
            settle(&mut nano, Rotate(4), "last track");
            row(&mut nano, 804);
        } else {
            for i in 1..=5 {
                settle(&mut nano, Rotate(8), "next folder page");
                row(&mut nano, 8 * i);
            }
            settle(&mut nano, Rotate(-1), "previous page");
            row(&mut nano, 39);
        }
    }
}

#[test]
#[ignore = "requires the linked menu152-player ELF"]
fn rocker_moves_one_folder_per_tap_across_pages() {
    use Event::{Back, Next, Previous, Select};
    let image = player_image();
    let mut nano = Nano::load(&image).unwrap();
    // Insertion order matches the reported SD directory, including the
    // Josiah/Maggie boundary between the eight-entry page and the partial page.
    let artists = [
        "Gracie Abrams",
        "Gregory Alan Isakov",
        "Hozier",
        "Mumford & Sons",
        "Noah Kahan",
        "Taylor Swift",
        "The Lumineers",
        "Josiah and the Bonnevilles",
        "Maggie Rogers",
        "Olivia Dean",
        "Phoebe Bridgers",
        "The Head and the Heart",
    ];
    mount(
        &mut nano,
        artists
            .iter()
            .map(|artist| (format!("Music/{artist}/test.wav"), wave_frames(256)))
            .collect(),
    );
    nano.run(16_000_000).unwrap();
    for phase in ["Player", "Folders", "SD Card", "Music"] {
        settle(&mut nano, Select, phase);
    }

    let expect_folder = |nano: &mut Nano, names: &[&str], at: usize| {
        let base = at / 4 * 4;
        let rows = std::array::from_fn(|i| names.get(base + i).copied().unwrap_or(""));
        let expected = list_frame(
            Directory::Loaded {
                folders: names.len() as u16,
                tracks: 0,
            },
            at,
            rows,
        );
        for _ in 0..40 {
            if exact(nano, &expected) {
                return;
            }
            step(nano, "waiting for folder highlight");
        }
        show_frame(nano);
        panic!("expected {rows:?} with {} selected", names[at]);
    };

    expect_folder(&mut nano, &artists, 0);
    for at in 1..artists.len() {
        settle(&mut nano, Next, "Next folder");
        expect_folder(&mut nano, &artists, at);
    }
    settle(&mut nano, Next, "Next at last folder");
    expect_folder(&mut nano, &artists, artists.len() - 1);

    for at in (0..artists.len() - 1).rev() {
        settle(&mut nano, Previous, "Previous folder");
        expect_folder(&mut nano, &artists, at);
    }
    settle(&mut nano, Previous, "Previous at first folder");
    expect_folder(&mut nano, &artists, 0);

    settle(&mut nano, Back, "Hold wheel to leave the Music folder");
    expect_folder(&mut nano, &["Music"], 0);
}

#[test]
#[ignore = "requires the linked player ELF and a release build"]
fn library_cursor_and_selected_marquee() {
    use Event::{Rotate, Select};
    let mut nano = Nano::load(&player_image()).unwrap();
    let long = "A LONG TITLE WITH EXTRA TEXT";
    let rows = ["FOLDER", long, "B SHORT", ""];
    let directory = Directory::Loaded {
        folders: 1,
        tracks: 2,
    };
    mount(
        &mut nano,
        vec![
            ("FOLDER/CHILD.WAV".into(), wave_frames(256)),
            (format!("{long}.WAV"), wave_frames(256)),
            ("B SHORT.WAV".into(), wave_frames(256)),
        ],
    );
    nano.run(16_000_000).unwrap();
    for phase in ["Player", "Folders", "SD Card"] {
        settle(&mut nano, Select, phase);
    }
    let first = list_frame(directory, 0, rows);
    await_screen(&mut nano, &first, "load folder followed by two file rows");
    let original = *nano.frame();
    assert!(original[..5].iter().any(|&column| column != 0));
    assert!(original[128..133].iter().all(|&column| column == 0));
    assert!(original[256..261].iter().all(|&column| column == 0));
    assert_ne!(
        &original[6..13],
        &original[134..141],
        "folder and file icons"
    );
    assert_eq!(
        &original[134..141],
        &original[262..269],
        "matching file icons"
    );
    assert!(original[384..].iter().all(|&column| column == 0));

    let selected = list_frame(directory, 1, rows);
    settle(&mut nano, Rotate(1), "select long file");
    assert!(exact(&nano, &selected));
    let initial = *nano.frame();
    // The cursor alone moves immediately. The other labels stay in place.
    for row in 0..4 {
        let base = row * 128;
        assert_eq!(
            &original[base + 5..base + 128],
            &initial[base + 5..base + 128]
        );
    }
    assert!(initial[..5].iter().all(|&column| column == 0));
    assert!(initial[128..133].iter().any(|&column| column != 0));
    for _ in 0..10 {
        step(&mut nano, "marquee initial dwell");
        assert_eq!(*nano.frame(), initial);
    }
    let mut changed = false;
    for _ in 0..54 {
        step(&mut nano, "marquee advance");
        let frame = nano.frame();
        assert_eq!(
            &frame[..143],
            &initial[..143],
            "folder row, cursor or icon moved"
        );
        assert_eq!(&frame[256..], &initial[256..], "unselected row moved");
        if frame[143..256] != initial[143..256] {
            changed = true;
            break;
        }
    }
    assert!(changed, "the selected long label never scrolled");

    settle(&mut nano, Rotate(1), "select short file");
    let short = list_frame(directory, 2, rows);
    assert!(exact(&nano, &short), "unselected long label did not reset");
    let still = *nano.frame();
    for _ in 0..32 {
        step(&mut nano, "short label idle");
        assert_eq!(*nano.frame(), still);
    }
    settle(&mut nano, Rotate(-1), "reselect long file");
    assert!(
        exact(&nano, &selected),
        "selected long label did not restart at its beginning"
    );

    let mut moved = false;
    let repeated = (0..180).any(|_| {
        step(&mut nano, "marquee repeat");
        let at_start = *nano.frame() == initial;
        if !at_start {
            moved = true;
        }
        moved && at_start
    });
    assert!(repeated, "the marquee did not return to the beginning");
    for _ in 0..12 {
        step(&mut nano, "marquee repeat dwell");
        assert_eq!(*nano.frame(), initial);
    }
}

#[test]
#[ignore = "requires the linked player ELF and a release build"]
fn now_playing_scrolls_long_title_and_resets_on_next() {
    let mut nano = Nano::load(&player_image()).unwrap();
    let title = "ABCDEFGHIJKLMNOPQRSTUV";
    mount(
        &mut nano,
        vec![
            (format!("{title}.WAV"), wave_frames(192_000)),
            ("B SHORT.WAV".into(), wave_frames(WAV_FRAMES)),
        ],
    );
    nano.run(16_000_000).unwrap();
    for phase in ["Player", "Folders", "SD Card"] {
        settle(&mut nano, Event::Select, phase);
    }
    let directory = Directory::Loaded {
        folders: 0,
        tracks: 2,
    };
    let list = list_frame(directory, 0, [title, "B SHORT", "", ""]);
    await_screen(&mut nano, &list, "load long title");

    let mut ui = Ui::standalone();
    ui.set_music_directory(directory, false, 0, 1);
    ui.input(Event::Select);
    ui.set_music_format(MusicFormat::WavPcm16Stereo48k);
    let mut expected = Framebuffer::default();
    ui.render_with_title(&mut expected, title);
    nano.input(Event::Select);
    assert!((0..40).any(|_| {
        step(&mut nano, "start long title");
        label(&nano, &expected)
    }));

    ui.tick(1024);
    ui.render_with_title(&mut expected, title);
    assert!((0..42).any(|_| {
        step(&mut nano, "scroll long title");
        matches_screen(&nano, &expected, 0..15, 116)
    }));

    ui.input(Event::Next);
    ui.render_with_title(&mut expected, "B SHORT");
    nano.input(Event::Next);
    assert!((0..48).any(|_| {
        step(&mut nano, "switch to short title");
        matches_screen(&nano, &expected, 0..7, 128)
    }));
}
