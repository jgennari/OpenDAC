//! Offline endurance checks for the linked Nano player. All inputs and outputs are virtual.
//! Run with `cargo test --offline --locked --release -p echolab-sim --test nano_endurance -- --ignored --nocapture`.
use echolab::ui::{Directory, Event, Framebuffer, Ui};
use echolab_sim::nano::Nano;
use std::path::{Path, PathBuf};

const STEP: u32 = 1_000_000;
// The fixtures contain 2.6 s of PCM. Allow for codec preparation and teardown
// on each track as well. The linked player returned to the browser at ~166M.
const ALBUM_STEPS: u32 = 240;
const TRACKS: [&str; 3] = ["A-FLAC.flac", "B-WAVE.wav", "C-MP3.mp3"];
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

// Compare the title and track name where the OLED has no dynamic progress,
// duration, or playing indicator pixels. The reference UI never controls Nano.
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
    ui.set_music_directory(
        Directory::Loaded {
            folders: 1,
            tracks: 0,
        },
        false,
        0,
        1,
    );
    let album = render(&ui, "ALBUM");
    let directory = Directory::Loaded {
        folders: 0,
        tracks: 3,
    };
    let tracks = std::array::from_fn(|i| {
        ui.set_music_directory(directory, true, i, 2);
        render(&ui, TRACKS[i])
    });
    let playing = std::array::from_fn(|i| {
        ui.set_music_directory(directory, true, i, 2);
        ui.input(Event::Play);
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

const NAME_ROWS: [usize; 14] = [0, 1, 2, 3, 4, 5, 6, 12, 13, 14, 15, 16, 17, 18];

fn label(nano: &Nano, expected: &Framebuffer) -> bool {
    matches_screen(nano, expected, NAME_ROWS.into_iter(), 110)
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
    assert!(
        exact(nano, &refs.tracks[0]),
        "ALBUM did not select its FLAC"
    );
}

fn boot(refs: &Screens) -> Nano {
    let image = read("target/live-player-verify/thumbv7m-none-eabi/release/menu");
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
    let mut first_signal = [None; 3];
    let mut last_signal = [None; 3];
    let mut frames = [0; 3];
    // Each step advances approximately 41.7 ms in the board model.
    for at in 1..=ALBUM_STEPS {
        let pcm = step(nano, phase);
        assert!(
            !matches_screen(nano, &refs.failed, 0..7, 110),
            "{phase}: OLED reported AUDIO ERROR"
        );
        if let Some(i) = refs.playing.iter().position(|screen| label(nano, screen)) {
            assert!(
                i == seen || i + 1 == seen,
                "{phase}: unexpected Now Playing order: saw {} after {seen} tracks",
                TRACKS[i]
            );
            seen = i + 1;
            first_screen[i].get_or_insert(at);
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
    for (name, count) in TRACKS.into_iter().zip(audible) {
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
    assert!(
        exact(&nano, &refs.tracks[0]),
        "reinserted ALBUM did not select its FLAC"
    );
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
    let image = read("target/live-player-verify/thumbv7m-none-eabi/release/menu");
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
    let mut ui = Ui::nano();
    ui.enable_music();
    ui.input(Select);
    let mut expect_row = |nano: &Nano, name: &str, folders, tracks, at| {
        let mut expected = Framebuffer::default();
        ui.set_music_directory(Directory::Loaded { folders, tracks }, false, at, 1);
        ui.render_music_serviced(&mut expected, name, || {});
        if !label(nano, &expected) {
            show_frame(nano);
            panic!("expected {name}");
        }
    };
    expect_row(&nano, "SONG00", 0, 32, 0);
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
    expect_row(&nano, "Artist00", 32, 0, 0);
    browse(&mut nano, Rotate(31));
    expect_row(&nano, "Artist31", 32, 0, 31);
    for event in [Back, Rotate(1), Select] {
        browse(&mut nano, event);
    }
    expect_row(&nano, "Unknown Album", 32, 0, 0);
    for event in [Back, Rotate(-2), Select] {
        browse(&mut nano, event);
    }
    expect_row(&nano, "SONG00", 0, 32, 0);
}

#[test]
#[ignore = "requires the existing linked menu152-player ELF and a release build"]
fn browse_large_card() {
    use Event::{Rotate, Select};
    let image =
        read(&std::env::var("NANO_RX").unwrap_or_else(|_| {
            "target/live-player-verify/thumbv7m-none-eabi/release/menu".into()
        }));
    let mut ui = Ui::nano();
    ui.enable_music();
    ui.input(Select);
    let mut row = |nano: &mut Nano, i: usize| {
        let mut expected = Framebuffer::default();
        ui.set_music_directory(
            Directory::Loaded {
                folders: 0,
                tracks: 8,
            },
            false,
            0,
            1,
        );
        let name = format!("W{i:04}");
        ui.render_music_serviced(&mut expected, &name, || {});
        for _ in 0..40 {
            step(nano, "waiting for page");
            if label(nano, &expected) {
                return;
            }
        }
        show_frame(nano);
        panic!("missing {name}");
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
    let image =
        read(&std::env::var("NANO_RX").unwrap_or_else(|_| {
            "target/live-player-verify/thumbv7m-none-eabi/release/menu".into()
        }));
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

    let expect_folder = |nano: &mut Nano, name: &str| {
        let mut ui = Ui::standalone();
        ui.set_music_directory(
            Directory::Loaded {
                folders: 1,
                tracks: 0,
            },
            true,
            0,
            1,
        );
        let mut expected = Framebuffer::default();
        ui.render_music_serviced(&mut expected, name, || {});
        for _ in 0..40 {
            if label(nano, &expected) {
                return;
            }
            step(nano, "waiting for folder highlight");
        }
        show_frame(nano);
        panic!("expected folder {name}");
    };

    expect_folder(&mut nano, artists[0]);
    for artist in &artists[1..] {
        settle(&mut nano, Next, "Next folder");
        expect_folder(&mut nano, artist);
    }
    settle(&mut nano, Next, "Next at last folder");
    expect_folder(&mut nano, artists.last().unwrap());

    for artist in artists[..artists.len() - 1].iter().rev() {
        settle(&mut nano, Previous, "Previous folder");
        expect_folder(&mut nano, artist);
    }
    settle(&mut nano, Previous, "Previous at first folder");
    expect_folder(&mut nano, artists[0]);

    settle(&mut nano, Back, "Hold wheel to leave the Music folder");
    expect_folder(&mut nano, "Music");
}
