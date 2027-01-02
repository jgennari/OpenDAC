//! Offline endurance checks for the linked Nano player. All inputs and outputs are virtual.
//! Run with `cargo test --offline --locked --release -p opendac-sim --test nano_endurance -- --ignored --nocapture`.
use opendac::device_protocol::{Command as Control, Reply};
use opendac::ui::{Directory, Event, Framebuffer, MusicFormat, MusicList, MusicRow, Ui};
use opendac_sim::nano::Nano;
use std::path::{Path, PathBuf};

#[path = "nano_endurance/peq.rs"]
mod peq;

// The default Virtual Nano conversion is 800 counts, in the third band.
const BOOT_BATTERY: opendac::battery::Battery = opendac::battery::Battery {
    supply: opendac::battery::Supply::Battery,
    level: Some(3),
    percent: None,
    low: false,
};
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
    let path = opendac_xtask::player::test_image();
    std::fs::read(root().join(&path))
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

fn browser_frame(
    rows: [&str; 3],
    focus: usize,
    parent: &str,
    position: (u32, u32),
    kinds: [MusicRow; 3],
    playing: Option<Option<u8>>,
) -> Framebuffer {
    transport_frame(rows, focus, parent, position, kinds, playing, false)
}

fn transport_frame(
    rows: [&str; 3],
    focus: usize,
    parent: &str,
    position: (u32, u32),
    kinds: [MusicRow; 3],
    playing: Option<Option<u8>>,
    paused: bool,
) -> Framebuffer {
    let mut ui = Ui::nano();
    ui.set_battery(BOOT_BATTERY);
    ui.enable_music();
    ui.input(Event::Select);
    let directory = Directory::Loaded {
        folders: 0,
        tracks: 3,
    };
    ui.set_music_directory(directory, true, focus, 1);
    if playing.is_some() {
        ui.input(Event::Play);
        if paused {
            ui.input(Event::Play);
        }
        ui.input(Event::Select);
    }
    let [first, second, third] = rows;
    let mut expected = Framebuffer::default();
    ui.render_music_list_serviced(
        &mut expected,
        [first, second, third, ""],
        MusicList {
            parent,
            position: position.0,
            total: position.1,
            kinds,
            active: playing.flatten(),
        },
        &mut || {},
    );
    expected
}

fn list_frame(parent: &str, index: usize, rows: [&str; 3], kinds: [MusicRow; 3]) -> Framebuffer {
    let total = rows.iter().filter(|row| !row.is_empty()).count() as u32;
    browser_frame(rows, index, parent, (index as u32 + 1, total), kinds, None)
}

// Browser progress moves during playback. The header, markers, and rows must match.
fn active_browser(nano: &Nano, expected: &Framebuffer) -> bool {
    // Find the inline rule, the only run of more than five lit pixels.
    let start = (0..=122).find(|&x| (x..x + 6).all(|i| expected.pixel(i, 2)));
    let Some(left) = start else {
        return exact(nano, expected);
    };
    let right = (left..128).find(|&i| !expected.pixel(i, 2)).unwrap_or(128);
    matches_screen(nano, expected, 5..32, 128)
        && matches_region(nano, expected, 0..5, 0..left)
        && matches_region(nano, expected, 0..5, right..128)
        && matches_region(nano, expected, 2..3, left..right)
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
            read("board/tests/fixtures/cadence.flac"),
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

fn device_input(nano: &mut Nano, seq: u16, event: Event) {
    assert_eq!(
        nano.device_command(seq, Control::Input(event)).unwrap(),
        Reply::Ack
    );
}

// Compare rendered OLED regions. The reference UI never controls Nano.
fn matches_screen(
    nano: &Nano,
    expected: &Framebuffer,
    rows: impl Iterator<Item = usize>,
    width: usize,
) -> bool {
    matches_region(nano, expected, rows, 0..width)
}

fn matches_region(
    nano: &Nano,
    expected: &Framebuffer,
    mut rows: impl Iterator<Item = usize>,
    columns: std::ops::Range<usize>,
) -> bool {
    rows.all(|y| {
        columns
            .clone()
            .all(|x| (nano.frame()[128 * (y / 8) + x] >> (y % 8) & 1 != 0) == expected.pixel(x, y))
    })
}

struct Screens {
    album: Framebuffer,
    missing: Framebuffer,
    mounted: Framebuffer,
    tracks: [Framebuffer; 3],
    playing: [Framebuffer; 3],
    failed: Framebuffer,
}

fn screens() -> Screens {
    let mut ui = Ui::nano();
    ui.set_battery(BOOT_BATTERY);
    let render = |ui: &Ui, name| {
        let mut frame = Framebuffer::default();
        ui.render_music_serviced(&mut frame, name, || {});
        frame
    };
    ui.enable_music();
    ui.input(Event::Select);

    ui.set_card_status(Directory::Loaded {
        folders: 1,
        tracks: 0,
    });
    let mounted = render(&ui, "");
    let album = list_frame("SD CARD", 0, ["ALBUM", "", ""], [MusicRow::Folder; 3]);
    let directory = Directory::Loaded {
        folders: 0,
        tracks: 3,
    };
    let tracks = std::array::from_fn(|i| list_frame("ALBUM", i, TRACKS, [MusicRow::Track; 3]));
    let playing = std::array::from_fn(|i| {
        ui.set_music_directory(directory, true, i, 2);
        ui.input(Event::Play);
        ui.set_music_format(FORMATS[i]);
        let mut frame = Framebuffer::default();
        ui.render_music_rows_serviced(
            &mut frame,
            [
                if i == 2 { "07 MPEG PULSE" } else { TRACKS[i] },
                "ALBUM",
                "",
                "",
            ],
            || {},
        );
        ui.input(Event::Back);
        frame
    });
    ui.input(Event::Play);
    ui.music_status(opendac::ui::Transport::Failed);
    let failed = render(&ui, "");
    ui.set_card_status(Directory::Missing);
    let missing = render(&ui, "");
    Screens {
        album,
        missing,
        mounted,
        tracks,
        playing,
        failed,
    }
}

fn label(nano: &Nano, expected: &Framebuffer) -> bool {
    matches_screen(nano, expected, 0..7, 128)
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
    await_screen(nano, &refs.mounted, "mounted Files card");
    settle(nano, Event::Select, "open Files");
    assert!(exact(nano, &refs.album), "SD root did not list ALBUM");
    settle(nano, Event::Select, "open ALBUM");
    await_screen(nano, &refs.tracks[0], "load full ALBUM page");
}

fn boot(refs: &Screens) -> Nano {
    let image = player_image();
    let mut nano = Nano::load(&image).expect("load linked Virtual Nano ELF");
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

// A native stop can end while a sliced OLED refresh is still in flight. The
// firmware leaves the completed mirror in place and skips a redundant full
// redraw in update_panel, so nudge a new frame and return the WAV selection.
fn redraw_stopped_album_row(nano: &mut Nano, refs: &Screens, phase: &str) {
    settle(nano, Event::Rotate(1), phase);
    for _ in 0..20 {
        step(nano, phase);
    }
    settle(nano, Event::Rotate(-1), phase);
    await_screen(nano, &refs.tracks[1], phase);
}

fn play_album(nano: &mut Nano, refs: &Screens, phase: &str) {
    nano.input(Event::Play);
    let mut seen = 0;
    let mut audible = [0; 3];
    let mut wave = [0; 2];
    let mut browser_at = None;
    let mut first_screen = [None; 3];
    let mut first_format = [None; 3];
    let mut first_signal = [None; 3];
    let mut last_signal = [None; 3];
    let mut frames = [0; 3];
    // Each step advances approximately 41.7 ms in the board model.
    for at in 1..=ALBUM_STEPS {
        let pcm = step(nano, phase);
        assert!(
            !matches_screen(nano, &refs.failed, 9..16, 89),
            "{phase}: OLED reported AUDIO ERROR"
        );
        // At a gapless transition, the WAV can reach I²S while the
        // OLED still shows FLAC. Count the stereo pattern on the wire.
        for (total, count) in wave.iter_mut().zip(wave_polarities(&pcm)) {
            *total += count;
        }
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
            if matches_region(nano, &refs.playing[i], 25..32, 40..88) {
                first_format[i].get_or_insert(at);
            }
            frames[i] += pcm.len() / 2;
            let count = signal(&pcm);
            audible[i] += count;
            if count > 0 {
                first_signal[i].get_or_insert(at);
                last_signal[i] = Some(at);
            }
        } else if seen == TRACKS.len() && exact(nano, &refs.tracks[2]) {
            browser_at = Some(at);
            break;
        }
    }
    eprintln!(
        "{phase}: Now Playing steps={first_screen:?}, first format steps={first_format:?}, \
         first/last signal steps={first_signal:?}/{last_signal:?}, \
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
    for (name, (count, format_at)) in TRACKS
        .into_iter()
        .zip(audible.into_iter().zip(first_format))
    {
        assert!(
            format_at.is_some(),
            "{phase}: {name} did not show its source format"
        );
        assert!(
            count > 10_000,
            "{phase}: {name} produced only {count} audible stereo frames"
        );
    }
    assert!(
        wave.into_iter()
            .all(|count| count.abs_diff(WAV_FRAMES / 2) <= 100),
        "{phase}: missing WAV stereo pattern: {wave:?}"
    );
    quiet(nano, &refs.tracks[2], phase);
}

#[test]
#[ignore = "requires the existing linked Virtual Nano ELF and a release build"]
fn mixed_album_auto_advances_and_restarts() {
    let refs = screens();
    let mut nano = boot(&refs);
    play_album(&mut nano, &refs, "first album pass");
    nano.input(Event::Rotate(-2));
    await_screen(&mut nano, &refs.tracks[0], "rewind album selection");
    assert!(
        exact(&nano, &refs.tracks[0]),
        "could not select the FLAC for replay"
    );
    nano.suppress_power_down_done();
    play_album(&mut nano, &refs, "second album pass");
    assert_eq!(
        nano.suppressed_power_downs(),
        2,
        "48 kHz FLAC and WAV share one power-down, then 44.1 kHz MP3 has its own"
    );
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
#[ignore = "requires the existing linked Virtual Nano ELF and a release build"]
fn manual_stop_and_restart() {
    let refs = screens();
    let mut nano = boot(&refs);
    settle(&mut nano, Event::Rotate(1), "select WAV");
    nano.device_enumerate().expect("enumerate Control HID");
    let start = start_wav(&mut nano, &refs, "start WAV before Stop");
    device_input(&mut nano, 1, Event::Back);
    let mut audible_after_back = 0;
    let mut restored = false;
    for wait in 1..=36 {
        let pcm = step(&mut nano, "Back/Stop");
        audible_after_back += signal(&pcm);
        assert!(
            !label(&nano, &refs.playing[2]),
            "Back let the queue advance to the MP3"
        );
        if exact(&nano, &refs.tracks[1]) {
            eprintln!(
                "Back restored WAV browser row after {wait}M instructions, with {audible_after_back} signal frames after Back"
            );
            restored = true;
            break;
        }
    }
    if !restored {
        redraw_stopped_album_row(&mut nano, &refs, "redraw after manual Stop");
        eprintln!(
            "Back stopped WAV playback with {audible_after_back} signal frames after Back; forced a full redraw"
        );
    }
    assert!(
        audible_after_back < WAV_FRAMES - 4_000,
        "Back did not cut the WAV short: {audible_after_back} signal frames after Back"
    );
    quiet(&mut nano, &refs.tracks[1], "after manual Stop");
    let restart = start_wav(&mut nano, &refs, "restart WAV after Stop");
    eprintln!("WAV I²S started on step {start}, restarted on step {restart}");
}

#[test]
#[ignore = "requires the existing linked Virtual Nano ELF and a release build"]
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
    if exact(&nano, &refs.missing) {
        settle(&mut nano, Event::Select, "retry after reinsertion");
    }
    await_screen(&mut nano, &refs.album, "reinserted root lists ALBUM");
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
#[ignore = "requires the existing linked Virtual Nano ELF and a release build"]
fn eject_during_flac_play_and_reinsert() {
    let refs = screens();
    let mut nano = boot(&refs);
    nano.device_enumerate().expect("enumerate Control HID");
    let mut seq = 1;
    let mut status = |nano: &mut Nano| {
        let words = nano.device_ntv1(seq).expect("read Control HID NTV1");
        seq += 1;
        words
    };
    let active_before_halfway =
        |words: [u32; 14]| words[0] == 2 && words[2] > 0 && words[2] < words[3] / 2;
    nano.input(Event::Play);
    let started = (0..44)
        .find_map(|_| {
            let pcm = step(&mut nano, "start FLAC on original card");
            let words = status(&mut nano);
            (signal(&pcm) > 100 && label(&nano, &refs.playing[0]) && active_before_halfway(words))
                .then_some(words)
        })
        .expect("FLAC never reached audible playback before halfway");
    assert_eq!((started[1], started[4], started[6]), (48_000, 0, 0));
    let active = nano.playback_probe();
    assert!(
        active.tx && active.dma_channels != 0 && !active.cal_idle,
        "{active:?}"
    );
    // Discard audio captured by the last USB exchange before removing the card.
    nano.drain();
    mount(&mut nano, vec![]);
    let mut after_eject = 0;
    let removed = (1..=44)
        .find(|_| {
            after_eject += signal(&step(&mut nano, "eject during active FLAC"));
            exact(&nano, &refs.missing)
        })
        .expect("ejecting during FLAC playback did not show NO CARD");
    assert!(
        after_eject < 2_000,
        "FLAC ejection did not promptly silence playback: {after_eject} signal frames"
    );
    for _ in 0..12 {
        assert!(
            step(&mut nano, "FLAC card absent")
                .iter()
                .all(|&sample| sample == 0)
        );
        assert!(exact(&nano, &refs.missing), "NO CARD did not stay visible");
    }
    let retired = status(&mut nano);
    assert!(nano.drain().iter().all(|&sample| sample == 0));
    assert_eq!(
        (retired[0], retired[4], retired[6], retired[9]),
        (5, 0xf1, 0, 0),
        "expected removal with no underrun or cleanup fault: {retired:?}"
    );
    assert!(
        (started[2]..started[3]).contains(&retired[2]),
        "{retired:?}"
    );
    let assert_idle = |nano: &mut Nano, phase: &str| {
        let probe = nano.playback_probe();
        assert!(
            !probe.tx && probe.dma_channels == 0 && probe.fifo_empty,
            "{phase}: output still owns resources: {probe:?}"
        );
        assert!(
            probe.sd_idle && probe.cal_idle && probe.stack_floors_intact,
            "{phase}: SD or Core B did not retire cleanly: {probe:?}"
        );
        assert!(
            !probe.codec_awake && !probe.headphone_rail && !nano.codec_unmuted(),
            "{phase}: codec or headphone output still powered: {probe:?}"
        );
        probe.dma_starts
    };
    let idle_starts = assert_idle(&mut nano, "after eject");
    eprintln!(
        "FLAC NO CARD on step {removed} with {after_eject} signal frames after eject \
         (excluding pre-eject USB traffic), live NTV1={started:?}, retired NTV1={retired:?}"
    );

    // A different catalog and FLAC source distinguish a fresh mount and
    // decoder session from reuse of the old queue.
    let root = list_frame("SD CARD", 0, ["FRESH", "", ""], [MusicRow::Folder; 3]);
    let row = list_frame("FRESH", 0, ["NEW.flac", "", ""], [MusicRow::Track; 3]);
    let silent_step = |nano: &mut Nano, phase: &str| {
        assert!(
            step(nano, phase).iter().all(|&sample| sample == 0),
            "{phase}: unexpected audio before new Play request"
        );
        assert_eq!(nano.playback_probe().dma_starts, idle_starts, "{phase}");
    };
    mount(
        &mut nano,
        vec![(
            "FRESH/NEW.flac".into(),
            read("board/tests/fixtures/pulse.flac"),
        )],
    );
    for _ in 0..12 {
        silent_step(&mut nano, "reinsert FLAC card");
    }
    if exact(&nano, &refs.missing) {
        nano.input(Event::Select);
    }
    let await_silent_page = |nano: &mut Nano, expected: &Framebuffer, phase: &str| {
        assert!(
            (0..40).any(|_| {
                silent_step(nano, phase);
                exact(nano, expected)
            }),
            "{phase}: expected catalog page"
        );
    };
    await_silent_page(&mut nano, &root, "remount new SD root");
    nano.input(Event::Select);
    await_silent_page(&mut nano, &row, "open new FLAC folder");
    for _ in 0..12 {
        silent_step(&mut nano, "idle on replacement track");
        assert!(exact(&nano, &row), "replacement track row changed");
    }
    assert_eq!(assert_idle(&mut nano, "before new Play"), idle_starts);
    let remounted = status(&mut nano);
    assert_eq!(remounted, retired, "remount changed retired NTV1");
    assert!(nano.drain().iter().all(|&sample| sample == 0));
    assert_eq!(nano.playback_probe().dma_starts, idle_starts);

    nano.input(Event::Play);
    let restarted = (0..44)
        .find_map(|_| {
            let pcm = step(&mut nano, "explicit Play on replacement card");
            let words = status(&mut nano);
            (signal(&pcm) > 100 && active_before_halfway(words)).then_some(words)
        })
        .expect("replacement FLAC never reached audible playback before halfway");
    assert_eq!(restarted[1], started[1]);
    assert_eq!(
        restarted[3], 12_289,
        "replacement FLAC length: {restarted:?}"
    );
    assert_ne!(restarted[3], started[3]);
    let pcm = step(&mut nano, "replacement FLAC advances");
    let advancing = status(&mut nano);
    assert!(
        signal(&pcm) > 100 && advancing[2] > restarted[2],
        "{advancing:?}"
    );
    assert_eq!(
        (advancing[0], advancing[4], advancing[6], advancing[9]),
        (2, 0, 0, 0),
        "{advancing:?}"
    );
    let active = nano.playback_probe();
    assert!(
        active.tx && !active.cal_idle && active.dma_starts > idle_starts,
        "{active:?}"
    );

    // The replacement has no successor. Its natural EOF must leave the
    // single-track browser idle without arming output for the old queue.
    await_screen(&mut nano, &row, "replacement FLAC EOF");
    let finished = status(&mut nano);
    assert_eq!(
        &finished[..5],
        &[4, restarted[1], restarted[3], restarted[3], 0],
        "{finished:?}"
    );
    assert_eq!((finished[6], finished[9]), (0, 0), "{finished:?}");
    assert!(nano.drain().iter().all(|&sample| sample == 0));
    let eof_starts = assert_idle(&mut nano, "replacement FLAC EOF");
    for _ in 0..12 {
        assert!(
            step(&mut nano, "after replacement FLAC EOF")
                .iter()
                .all(|&sample| sample == 0)
        );
        assert!(
            exact(&nano, &row),
            "replacement track row changed after EOF"
        );
    }
    assert_eq!(
        assert_idle(&mut nano, "after replacement FLAC EOF"),
        eof_starts
    );
    eprintln!(
        "replacement FLAC NTV1 remounted={remounted:?}, restarted={restarted:?}, \
         advancing={advancing:?}, EOF={finished:?}"
    );
}

#[test]
#[ignore = "requires the existing linked Virtual Nano ELF and a release build"]
fn cross_folder_browse_during_playback_and_stop_restores_origin() {
    use Event::{Back, Play, Rotate, Select};
    let mut nano = Nano::load(&player_image()).unwrap();
    let mut files = vec![
        ("ALBUM01/TEST.wav".into(), wave_frames(960_000)),
        ("ALBUM01/ALT.wav".into(), wave_frames(7200)),
        ("ALBUM02/OTHER.wav".into(), wave_frames(7200)),
    ];
    for album in 3..=10 {
        files.push((format!("ALBUM{album:02}/DUMMY.wav"), Vec::new()));
    }
    mount(&mut nano, files);
    nano.device_enumerate().expect("enumerate Control HID");
    for _ in 0..16 {
        step(&mut nano, "boot");
    }
    settle(&mut nano, Select, "open Player");
    settle(&mut nano, Select, "open Files");

    let directories = |index: usize, playing: bool| {
        let top = index.saturating_sub(2);
        let rows: [String; 3] = std::array::from_fn(|row| format!("ALBUM{:02}", top + row + 1));
        browser_frame(
            rows.each_ref().map(String::as_str),
            index - top,
            "SD CARD",
            (index as u32 + 1, if index >= 8 { 10 } else { 0 }),
            [MusicRow::Folder; 3],
            playing.then_some(None),
        )
    };
    await_screen(&mut nano, &directories(0, false), "SD root albums");
    nano.input(Rotate(9));
    await_screen(
        &mut nano,
        &directories(9, false),
        "viewport crosses into second folder window",
    );
    nano.input(Rotate(-9));
    await_screen(
        &mut nano,
        &directories(0, false),
        "first folder viewport restored",
    );

    let rows = ["TEST.wav", "ALT.wav", ""];
    let album1 = list_frame("ALBUM01", 0, rows, [MusicRow::Track; 3]);
    let album1_alt = list_frame("ALBUM01", 1, rows, [MusicRow::Track; 3]);
    let album1_playing = browser_frame(
        rows,
        0,
        "ALBUM01",
        (1, 2),
        [MusicRow::Track; 3],
        Some(Some(0)),
    );
    let album2_playing = browser_frame(
        ["OTHER.wav", "", ""],
        0,
        "ALBUM02",
        (1, 1),
        [MusicRow::Track; 3],
        Some(None),
    );
    settle(&mut nano, Select, "open ALBUM01");
    await_screen(&mut nano, &album1, "ALBUM01 tracks");
    nano.input(Play);
    assert!(
        (0..30).any(|_| signal(&step(&mut nano, "play TEST")) > 100),
        "ALBUM01 track produced no audio"
    );
    for _ in 0..5 {
        step(&mut nano, "play TEST");
    }

    // A Thumb instruction can straddle a drain boundary. Wire capture
    // publishes both channels together every 1,000 cycles at 48 kHz.
    // Require one common clock phase for every cumulative frame count.
    let start = nano.cycles();
    let wire = std::cell::RefCell::new(Vec::new());
    let phase_range = std::cell::Cell::new((0i64, 0i64));
    let check_audio = |nano: &mut Nano, phase: &str| {
        let mut wire = wire.borrow_mut();
        let block = step(nano, phase);
        assert_eq!(block.len() % 2, 0);
        assert_eq!(
            wave_polarities(&block).iter().sum::<usize>(),
            block.len() / 2,
            "{phase}"
        );
        wire.extend(block);
        let elapsed = nano.cycles() - start;
        let delta = wire.len() as i64 / 2 * 1000 - elapsed as i64;
        let (low, high) = phase_range.get();
        let range = (low.min(delta), high.max(delta));
        assert!(
            range.1 - range.0 < 1000,
            "{phase}: lost frame cadence {range:?}"
        );
        phase_range.set(range);
    };
    let await_playing = |nano: &mut Nano, expected: &Framebuffer, phase: &str| {
        for _ in 0..80 {
            if active_browser(nano, expected) {
                return;
            }
            check_audio(nano, phase);
        }
        show_frame(nano);
        panic!("{phase}: OLED did not show the expected page");
    };

    // Use the album browser's Back preview as the OLED reference.
    let mut browser = Ui::standalone();
    browser.set_battery(BOOT_BATTERY);
    browser.set_music_directory(
        Directory::Loaded {
            folders: 0,
            tracks: 2,
        },
        true,
        0,
        1,
    );
    browser.input(Event::WheelPress);
    browser.input(Event::WheelPreview(1));
    let mut back_preview = Framebuffer::default();
    browser.render_hold_preview(&mut back_preview);
    assert!((2..47).any(|x| (0..7).any(|y| back_preview.pixel(x, y))));

    // The hold previews Back and returns to the list while audio continues.
    nano.input(Back);
    assert!(
        (0..12).any(|_| {
            check_audio(&mut nano, "preview Back");
            matches_region(&nano, &back_preview, 0..7, 0..47)
        }),
        "Now Playing did not preview Back"
    );
    await_playing(&mut nano, &album1_playing, "Now Playing to list");
    // Back out of ALBUM01 and cross pages while TEST keeps playing.
    nano.input(Back);
    await_playing(&mut nano, &directories(0, true), "back to SD root");
    nano.input(Rotate(1));
    await_playing(&mut nano, &directories(1, true), "browse to ALBUM02");
    nano.input(Select);
    await_playing(&mut nano, &album2_playing, "browse into ALBUM02");
    assert!(!exact(&nano, &album1), "ALBUM02 did not replace the list");

    // Return to ALBUM01 and open the active TEST row to regain Now Playing.
    nano.input(Back);
    await_playing(&mut nano, &directories(1, true), "back to ALBUM02 row");
    nano.input(Rotate(-1));
    await_playing(&mut nano, &directories(0, true), "ALBUM01 row selected");
    nano.input(Select);
    await_playing(&mut nano, &album1_playing, "reopen ALBUM01");
    nano.input(Select);

    let mut ui = Ui::standalone();
    ui.set_battery(BOOT_BATTERY);
    let directory = Directory::Loaded {
        folders: 0,
        tracks: 2,
    };
    ui.set_music_directory(directory, true, 0, 1);
    ui.input(Event::Play);
    ui.set_music_format(MusicFormat::WavPcm16Stereo48k);
    let mut now = Framebuffer::default();
    ui.render_music_rows_serviced(&mut now, ["TEST.wav", "ALBUM01", "", ""], || {});
    let mut now_shown = false;
    for _ in 0..80 {
        if label(&nano, &now) {
            now_shown = true;
            break;
        }
        check_audio(&mut nano, "original Now Playing");
    }
    assert!(
        now_shown,
        "browsing did not return to the original Now Playing track"
    );

    // Control HID Select still browses, and Back from Now Playing stops.
    device_input(&mut nano, 1, Select);
    assert!(
        (0..30).any(|_| {
            check_audio(&mut nano, "HID Select to list");
            active_browser(&nano, &album1_playing)
        }),
        "HID Select did not return to the active track list"
    );
    nano.input(Select);
    assert!((0..30).any(|_| {
        check_audio(&mut nano, "reopen Now Playing after HID Select");
        label(&nano, &now)
    }));
    let wire = wire.into_inner();
    // The fixture reverses polarity every 120 frames. Check across drains.
    assert!(wire.len() > 480);
    for i in (240..wire.len()).step_by(2) {
        assert_ne!(
            wire[i] < 0,
            wire[i - 240] < 0,
            "wave discontinuity at sample {i}"
        );
    }

    device_input(&mut nano, 2, Back);
    let mut audible_after_back = 0;
    for _ in 0..36 {
        audible_after_back += signal(&step(&mut nano, "Stop after cross-folder browse"));
    }
    assert!(
        audible_after_back < 960_000 - 4_000,
        "cross-folder Back did not stop the WAV promptly: {audible_after_back} frames"
    );
    if !exact(&nano, &album1) {
        // Native Stop can leave the sliced panel refresh incomplete; nudge a
        // full redraw through the sibling row and back to the original track.
        nano.input(Rotate(1));
        for _ in 0..20 {
            step(&mut nano, "redraw ALT row");
        }
        await_screen(&mut nano, &album1_alt, "redraw ALT row");
        nano.input(Rotate(-1));
        await_screen(&mut nano, &album1, "redraw restored TEST row");
    }
    for _ in 0..12 {
        let pcm = step(&mut nano, "quiet after cross-folder Stop");
        assert_eq!(signal(&pcm), 0, "unexpected audio after cross-folder Stop");
        assert!(exact(&nano, &album1), "restored ALBUM01 row moved");
    }
}

#[test]
#[ignore = "requires the linked player ELF and a release build"]
fn hundred_timed_stops() {
    let refs = screens();
    let mut nano = boot(&refs);
    nano.device_enumerate().expect("enumerate Control HID");
    nano.suppress_power_down_done();
    settle(&mut nano, Event::Rotate(1), "select WAV");
    for cycle in 1..=100 {
        nano.input(Event::Play);
        let mut started = false;
        for _ in 0..30 {
            let pcm = step(&mut nano, "repeated WAV start");
            if wave_polarities(&pcm).into_iter().all(|count| count > 50) {
                started = true;
                break;
            }
        }
        assert!(
            started,
            "repeated WAV start did not produce audio at cycle {cycle}"
        );
        device_input(&mut nano, cycle, Event::Back);
        let mut audible_after_back = 0;
        let mut silent = 0;
        let mut stopped = false;
        for _ in 0..36 {
            let pcm = step(&mut nano, "timed Stop");
            audible_after_back += signal(&pcm);
            assert!(!label(&nano, &refs.playing[2]), "advanced at cycle {cycle}");
            if signal(&pcm) == 0 {
                silent += 1;
                if silent == 12 {
                    stopped = true;
                    break;
                }
            } else {
                silent = 0;
            }
        }
        assert!(stopped, "timed Stop did not silence WAV at cycle {cycle}");
        assert!(
            audible_after_back < WAV_FRAMES - 4_000,
            "timed Stop did not cut the WAV short at cycle {cycle}: {audible_after_back}"
        );
        assert_eq!(
            nano.suppressed_power_downs(),
            u32::from(cycle),
            "headphone playback should complete one codec power-down per cycle at {cycle}"
        );
    }
    if !exact(&nano, &refs.tracks[1]) {
        redraw_stopped_album_row(&mut nano, &refs, "redraw after timed stops");
    }
    assert!(
        exact(&nano, &refs.tracks[1]),
        "WAV row was not restored after timed stops"
    );
    quiet(&mut nano, &refs.tracks[1], "after timed stops");
}

#[test]
#[ignore = "requires the linked player ELF and a release build"]
fn play_tap_pauses_and_resumes_then_play_hold_stops_from_library() {
    let refs = screens();
    let mut nano = boot(&refs);
    nano.suppress_power_down_done();
    settle(&mut nano, Event::Rotate(1), "select WAV");
    nano.device_enumerate().expect("enumerate Control HID");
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
    // The wheel hold browses without ending the native output session.
    nano.input(Event::Back);
    for _ in 0..20 {
        step(&mut nano, "hold wheel");
    }
    assert!(nano.playback_probe().tx);
    nano.input(Event::Stop);
    let mut restored = false;
    for _ in 0..36 {
        step(&mut nano, "stop after resume");
        if exact(&nano, &refs.tracks[1]) {
            restored = true;
            break;
        }
    }
    if !restored {
        redraw_stopped_album_row(&mut nano, &refs, "redraw after resume and stop");
    }
    assert_eq!(
        nano.suppressed_power_downs(),
        1,
        "resume and Stop should complete one codec power-down"
    );
    quiet(&mut nano, &refs.tracks[1], "after resume and stop");
}

#[test]
#[ignore = "requires the linked Virtual Nano player ELF and a release build"]
fn player_control_latency() {
    const CYCLES_PER_MS: u64 = 48_000;
    const SAMPLE: u32 = 24_000; // Nano::run budgets two model cycles per unit.
    const TIMEOUT_MS: u64 = 1_000;
    const DWELL_MS: u64 = 100;

    fn track_signal(pcm: &[i16], loud_channel: usize) -> bool {
        !pcm.is_empty()
            && pcm.len().is_multiple_of(2)
            && pcm.chunks_exact(2).all(|pair| {
                let loud = i32::from(pair[loud_channel]);
                let quiet = i32::from(pair[1 - loud_channel]);
                loud.abs() > 32 && (loud + 2 * quiet).abs() <= 2
            })
    }

    let mut nano = Nano::load(&player_image()).expect("load linked Virtual Nano ELF");
    let names = ["A.WAV", "B.WAV", ""];
    let first = wave_frames(192_000);
    let mut second = first.clone();
    // Distinguish the destination track on I²S even if the title updates early.
    for frame in second[44..].chunks_exact_mut(4) {
        frame.rotate_left(2);
    }
    mount(
        &mut nano,
        vec![(names[0].into(), first), (names[1].into(), second)],
    );
    nano.run(16 * STEP).expect("boot Virtual Nano");
    settle(&mut nano, Event::Select, "open Player");
    settle(&mut nano, Event::Select, "open Files");
    await_screen(
        &mut nano,
        &list_frame("SD CARD", 0, names, [MusicRow::Track; 3]),
        "load the control benchmark tracks",
    );
    nano.drain();

    type Observation = fn(&mut Nano, &[i16]) -> bool;
    let first_track: Observation = |_, pcm| track_signal(pcm, 0);
    let paused: Observation = |nano, pcm| {
        !pcm.is_empty() && pcm.iter().all(|&sample| sample == 0) && nano.playback_probe().tx
    };
    let second_track: Observation = |_, pcm| track_signal(pcm, 1);
    let stopped: Observation = |nano, pcm| pcm.is_empty() && !nano.playback_probe().tx;

    for (phase, event, reached) in [
        ("Start", Event::Play, first_track),
        ("Pause", Event::Play, paused),
        ("Resume", Event::Play, first_track),
        ("Track switch", Event::Next, second_track),
        ("Stop", Event::Stop, stopped),
    ] {
        let start = nano.cycles();
        nano.input(event);
        let observed = loop {
            nano.run(SAMPLE)
                .unwrap_or_else(|error| panic!("{phase}: {error}"));
            let pcm = nano.drain();
            let elapsed = nano.cycles() - start;
            assert!(
                elapsed <= TIMEOUT_MS * CYCLES_PER_MS,
                "{phase}: expected transition did not occur within {TIMEOUT_MS} ms"
            );
            if reached(&mut nano, &pcm) {
                break elapsed;
            }
        };
        if phase != "Start" {
            eprintln!("{phase}: {:.2} ms", observed as f64 / CYCLES_PER_MS as f64);
        }

        // Verify that the observation persists. This also lets short gestures
        // release and clears their modeled cooldown before the next enqueue.
        let observed_at = nano.cycles();
        while nano.cycles() - observed_at < DWELL_MS * CYCLES_PER_MS {
            nano.run(SAMPLE)
                .unwrap_or_else(|error| panic!("{phase}: {error}"));
            let pcm = nano.drain();
            assert!(
                reached(&mut nano, &pcm),
                "{phase}: transition did not persist"
            );
        }
    }
}

#[test]
#[ignore = "requires the existing linked Virtual Nano ELF and a release build"]
fn browse_full_catalog_during_playback() {
    use Event::{Back, Play, Rotate, Select};
    let image = player_image();
    let mut nano = Nano::load(&image).unwrap();
    let cat_request = |seq: u16| {
        let mut request = [0; 64];
        request[..2].copy_from_slice(&[1, 0x23]);
        request[2..4].copy_from_slice(&seq.to_le_bytes());
        request
    };
    let check_cat = |nano: &mut Nano, seq, owned, complete, tracks: u16| {
        let request = cat_request(seq);
        let reply = nano.device_exchange(&request).expect("CAT1 USB exchange");
        let mut expected = request;
        expected[1] = 0xa3;
        expected[4..8].copy_from_slice(b"CAT1");
        expected[8] = owned;
        expected[9] = complete;
        expected[10..12].copy_from_slice(&tracks.to_le_bytes());
        assert_eq!(reply, expected);
    };
    nano.device_enumerate().expect("enumerate Control HID");
    check_cat(&mut nano, 0x1234, 0, 0, 0);
    let mut malformed = cat_request(0x1235);
    malformed[63] = 1;
    assert_eq!(nano.device_exchange(&malformed).unwrap()[1], 0xff);
    let tagged_wave = |frames, artist: &str| {
        assert_eq!(artist.len(), 8);
        let mut wav = wave_frames(frames);
        let info = format!("LIST\x14\0\0\0INFOIART\x08\0\0\0{artist}");
        wav.splice(36..36, info.bytes());
        let size = (wav.len() - 8) as u32;
        wav[4..8].copy_from_slice(&size.to_le_bytes());
        wav
    };
    let in_catalog = |nano: &Nano, tag: &str| {
        nano.catalog_ram()
            .windows(tag.len())
            .any(|bytes| bytes == tag.as_bytes())
    };
    // Sorted, distinct tags exercise a full window without collapsing groups.
    // Only the first song needs to outlast the navigation sequence.
    mount(
        &mut nano,
        (0..32)
            .map(|i| {
                (
                    format!("SONG{i:02}.WAV"),
                    tagged_wave(
                        if i == 0 { 960_000 } else { 7200 },
                        &format!("Artist{i:02}"),
                    ),
                )
            })
            .collect(),
    );
    for _ in 0..40 {
        step(&mut nano, "index");
    }
    settle(&mut nano, Select, "Player");
    settle(&mut nano, Select, "Files");
    let expect_page = |nano: &mut Nano, expected: &Framebuffer, phase, playing| {
        for _ in 0..80 {
            if if playing {
                active_browser(nano, expected)
            } else {
                exact(nano, expected)
            } {
                return;
            }
            let pcm = step(nano, phase);
            if playing {
                // One million guest instructions at 24 MHz spans 2,000 stereo frames.
                assert_eq!(
                    wave_polarities(&pcm).iter().sum::<usize>(),
                    2000,
                    "{phase}: lost audio"
                );
            }
        }
        show_frame(nano);
        panic!("{phase}: expected browser viewport");
    };
    let folder = |playing: Option<Option<u8>>| {
        browser_frame(
            ["SONG00.WAV", "SONG01.WAV", "SONG02.WAV"],
            0,
            "SD CARD",
            (1, 0),
            [MusicRow::Track; 3],
            playing,
        )
    };
    expect_page(&mut nano, &folder(None), "SD root", false);
    nano.input(Play);
    assert!((0..30).any(|_| signal(&step(&mut nano, "Play")) > 100));
    for _ in 0..5 {
        step(&mut nano, "play");
    }
    let mut navigation_frames = 0;
    let mut browse = |nano: &mut Nano, event| {
        nano.input(event);
        // Allow the rocker to release and the OLED to finish updating.
        for _ in 0..15 {
            let before = nano.cycles();
            let pcm = step(nano, "browse");
            // A step ends on an instruction boundary. At 48 kHz a stereo
            // frame occupies 1,000 cycles and may straddle a step boundary.
            let cycles = nano.cycles() - before;
            let frames = wave_polarities(&pcm).iter().sum::<usize>();
            assert_eq!(frames * 2, pcm.len(), "invalid PCM after {event:?}");
            assert!(
                (cycles / 1000..=cycles.div_ceil(1000)).contains(&(frames as u64)),
                "lost audio after {event:?}: {frames} frames over {cycles} cycles"
            );
            navigation_frames += frames;
        }
    };
    for event in [Back, Back, Rotate(1), Select] {
        browse(&mut nano, event);
    }
    let artists = |rows, focus, position| {
        browser_frame(
            rows,
            focus,
            "Artists",
            (position, 32),
            [MusicRow::Artist; 3],
            Some(None),
        )
    };
    expect_page(
        &mut nano,
        &artists(["Artist00", "Artist01", "Artist02"], 0, 1),
        "Artists",
        true,
    );
    browse(&mut nano, Rotate(31));
    expect_page(
        &mut nano,
        &artists(["Artist29", "Artist30", "Artist31"], 2, 32),
        "last artist",
        true,
    );
    for event in [Back, Rotate(1), Select] {
        browse(&mut nano, event);
    }
    let albums = browser_frame(
        ["Unknown Album"; 3],
        0,
        "Albums",
        (1, 32),
        [MusicRow::Album; 3],
        Some(None),
    );
    expect_page(&mut nano, &albums, "Albums", true);
    for event in [Back, Rotate(-2), Select] {
        browse(&mut nano, event);
    }
    expect_page(
        &mut nano,
        &folder(Some(Some(0))),
        "return to active file",
        true,
    );

    for i in 0..32 {
        let tag = format!("Artist{i:02}");
        assert!(in_catalog(&nano, &tag), "missing {tag} in live catalog RAM");
    }
    let live = nano.playback_probe();
    assert!(live.tx && live.dma_channels != 0, "{live:?}");

    check_cat(&mut nano, 0x1236, 1, 1, 32);
    let pcm = nano.drain();
    assert!(!pcm.is_empty(), "no audio during CAT1 exchange");
    assert_eq!(wave_polarities(&pcm).iter().sum::<usize>(), pcm.len() / 2);

    mount(&mut nano, vec![]);
    let missing = screens().missing;
    await_screen(&mut nano, &missing, "eject indexed card");
    quiet(&mut nano, &missing, "indexed card absent");
    let retired = nano.playback_probe();
    assert!(
        !retired.tx && retired.dma_channels == 0 && retired.sd_idle && retired.cal_idle,
        "{retired:?}"
    );
    assert_eq!(retired.dma_starts, live.dma_starts);
    check_cat(&mut nano, 0x1237, 0, 0, 0);

    mount(
        &mut nano,
        (0..3)
            .map(|i| {
                (
                    format!("NEW{i}.WAV"),
                    tagged_wave(7200, &format!("Fresh0{i}x")),
                )
            })
            .collect(),
    );
    for _ in 0..12 {
        assert_eq!(signal(&step(&mut nano, "insert replacement card")), 0);
    }
    if exact(&nano, &missing) {
        nano.input(Select);
    }
    let new_files = list_frame(
        "SD CARD",
        0,
        ["NEW0.WAV", "NEW1.WAV", "NEW2.WAV"],
        [MusicRow::Track; 3],
    );
    expect_page(&mut nano, &new_files, "replacement SD root", false);
    for event in [Back, Rotate(1), Select] {
        settle(&mut nano, event, "open replacement Artists");
    }
    let new_artists = list_frame(
        "Artists",
        0,
        ["Fresh00x", "Fresh01x", "Fresh02x"],
        [MusicRow::Artist; 3],
    );
    expect_page(&mut nano, &new_artists, "replacement Artists", false);
    quiet(
        &mut nano,
        &new_artists,
        "replacement catalog stays published",
    );
    for tag in ["Fresh00x", "Fresh01x", "Fresh02x"] {
        assert!(
            in_catalog(&nano, tag),
            "missing {tag} in remounted catalog RAM"
        );
    }
    check_cat(&mut nano, 0x1238, 1, 1, 3);
    assert_eq!(nano.playback_probe().dma_starts, retired.dma_starts);
    eprintln!(
        "catalog: {} bytes, 32 live artist tags, {navigation_frames} valid WAV frames during navigation, \
         3 replacement artist tags, zero additional DMA starts after eject",
        nano.catalog_ram().len(),
    );
}

#[test]
#[ignore = "requires the existing linked Virtual Nano ELF and a release build"]
fn duplicate_catalog_titles_have_visible_file_and_folder_hints() {
    use Event::{Rotate, Select};

    let mut nano = Nano::load(&player_image()).unwrap();
    let tagged_wave = |title: &[u8; 6]| {
        let mut wav = wave_frames(256);
        // Keep every track in one album even when folder fallback is available.
        let info = [
            b"LIST\x2e\0\0\0INFOIART\x06\0\0\0ArtistIPRD\x06\0\0\0RecordINAM\x06\0\0\0".as_slice(),
            title,
        ]
        .concat();
        wav.splice(36..36, info);
        let size = (wav.len() - 8) as u32;
        wav[4..8].copy_from_slice(&size.to_le_bytes());
        wav
    };
    let leaf = "An identically named album with a long directory name";
    let filename = "An identically named track with a long filename.wav";
    mount(
        &mut nano,
        vec![
            ("ALT.WAV".into(), tagged_wave(b"Shared")),
            (format!("LIVE/{leaf}/{filename}"), tagged_wave(b"Shared")),
            (format!("STUDIO/{leaf}/{filename}"), tagged_wave(b"Shared")),
            ("SOLO.WAV".into(), tagged_wave(b"Unique")),
        ],
    );
    nano.run(16_000_000).unwrap();
    for event in [Select, Rotate(2), Select, Select] {
        settle(&mut nano, event, "Albums → Record");
    }
    let rows = ["ALT Shared", "DIR LIVE Shared", "DIR STUDIO Shared"];
    let expected = |index: usize| {
        browser_frame(
            if index == 2 {
                [rows[1], rows[2], "Unique"]
            } else {
                rows
            },
            index.min(1),
            "Record",
            (index as u32 + 1, 4),
            [MusicRow::Track; 3],
            None,
        )
    };
    await_screen(&mut nano, &expected(0), "duplicate titles");
    settle(&mut nano, Rotate(2), "select the studio track");
    await_screen(&mut nano, &expected(2), "selected studio track");
}

#[test]
#[ignore = "requires the existing linked Virtual Nano ELF and a release build"]
fn browse_large_card() {
    use Event::{Rotate, Select};
    let image = player_image();
    let row = |nano: &mut Nano, albums: bool, index: usize, top: usize| {
        let extension = if albums { "" } else { ".WAV" };
        let labels: [String; 3] =
            std::array::from_fn(|row| format!("W{:04}{extension}", top + row));
        let position = if albums && index >= 32 {
            0
        } else {
            index as u32 + 1
        };
        let expected = browser_frame(
            labels.each_ref().map(String::as_str),
            index - top,
            if albums { "Albums" } else { "SD CARD" },
            (position, 0),
            [if albums {
                MusicRow::Album
            } else {
                MusicRow::Track
            }; 3],
            None,
        );
        await_screen(
            nano,
            &expected,
            &format!("viewport {labels:?} at W{index:04}"),
        );
    };
    for albums in [true, false] {
        let mut nano = Nano::load(&image).unwrap();
        mount(
            &mut nano,
            (0..805)
                .map(|i| {
                    let name = format!("W{i:04}");
                    let mut wav = wave_frames(256);
                    let info = format!("LIST\x12\0\0\0INFOIPRD\x05\0\0\0{name}\0");
                    wav.splice(36..36, info.bytes());
                    let size = (wav.len() - 8) as u32;
                    wav[4..8].copy_from_slice(&size.to_le_bytes());
                    (format!("{name}.WAV"), wav)
                })
                .collect(),
        );
        nano.run(16_000_000).unwrap();
        settle(&mut nano, Select, "Player");
        if albums {
            settle(&mut nano, Rotate(2), "focus Albums");
        }
        settle(&mut nano, Select, "open listing");
        row(&mut nano, albums, 0, 0);
        settle(&mut nano, Rotate(3), "slide down one row");
        row(&mut nano, albums, 3, 2);
        settle(&mut nano, Rotate(1), "slide down another row");
        row(&mut nano, albums, 4, 3);
        settle(&mut nano, Rotate(-4), "return to first row");
        row(&mut nano, albums, 0, 0);
        if albums {
            for i in 1..=25 {
                settle(&mut nano, Rotate(32), "next catalog window");
                row(&mut nano, albums, 32 * i, 32 * i - 2);
            }
            settle(&mut nano, Rotate(4), "last album");
            row(&mut nano, albums, 804, 802);
        } else {
            for i in 1..=5 {
                settle(&mut nano, Rotate(8), "next folder window");
                row(&mut nano, albums, 8 * i, 8 * i - 1);
            }
            settle(&mut nano, Rotate(-1), "previous folder window");
            row(&mut nano, albums, 39, 39);
        }
    }
}

#[test]
#[ignore = "requires the linked Virtual Nano ELF"]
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
    for phase in ["Player", "Files", "Music"] {
        settle(&mut nano, Select, phase);
    }

    let expect_folder = |nano: &mut Nano, names: &[&str], at: usize, top: usize, parent, total| {
        let rows = std::array::from_fn(|i| names.get(top + i).copied().unwrap_or(""));
        let expected = browser_frame(
            rows,
            at - top,
            parent,
            (at as u32 + 1, total),
            [MusicRow::Folder; 3],
            None,
        );
        await_screen(
            nano,
            &expected,
            &format!("viewport {rows:?} with {} selected", names[at]),
        );
    };

    expect_folder(&mut nano, &artists, 0, 0, "Music", 0);
    for at in 1..artists.len() {
        settle(&mut nano, Next, "Next folder");
        expect_folder(
            &mut nano,
            &artists,
            at,
            [0, 0, 1, 2, 3, 4, 5, 5, 7, 8, 9, 9][at],
            "Music",
            if at >= 8 { 12 } else { 0 },
        );
    }
    settle(&mut nano, Next, "Next at last folder");
    expect_folder(&mut nano, &artists, 11, 9, "Music", 12);

    for at in (0..artists.len() - 1).rev() {
        settle(&mut nano, Previous, "Previous folder");
        expect_folder(
            &mut nano,
            &artists,
            at,
            [0, 0, 1, 2, 3, 4, 6, 7, 8, 8, 9][at],
            "Music",
            if at >= 8 { 12 } else { 0 },
        );
    }
    settle(&mut nano, Previous, "Previous at first folder");
    expect_folder(&mut nano, &artists, 0, 0, "Music", 0);

    settle(&mut nano, Back, "Hold wheel to leave the Music folder");
    expect_folder(&mut nano, &["Music"], 0, 0, "SD CARD", 1);
}

#[test]
#[ignore = "requires the linked player ELF and a release build"]
fn live_sine_frequency_refresh() {
    use Event::{Play, Rotate, Select};
    const CYCLES_PER_MS: u64 = 48_000;
    const CYCLES_PER_FRAME: u64 = 1_000; // 48 kHz I²S
    const SAMPLE: u32 = 6_000; // Approximately 0.25 ms of board time.
    const DEADLINE: u64 = 220 * CYCLES_PER_MS;

    let mut nano = Nano::load(&player_image()).unwrap();
    nano.run(16_000_000).unwrap();
    let mut ui = Ui::nano();
    ui.enable_music();
    ui.enable_usb();
    ui.equalizer().restore(None, false, Default::default());
    ui.set_battery(BOOT_BATTERY);
    for event in [Rotate(1), Select] {
        settle(&mut nano, event, "open Tools");
        assert_eq!(ui.nano_input(event), None);
    }
    nano.input(Play);
    assert_eq!(
        ui.nano_input(Play),
        Some(opendac::signal::Signal::Sine(440))
    );
    ui.begin_live_tool();
    let mut old = Framebuffer::default();
    ui.render(&mut old);
    await_screen(&mut nano, &old, "live 440 Hz");
    assert!(
        (0..30).any(|_| {
            let pcm = step(&mut nano, "start live sine");
            nano.codec_unmuted() && signal(&pcm) > 0
        }),
        "sine did not start"
    );

    // Each virtual wheel detent must publish its own complete number. Reverse
    // direction on the second edit to exercise switching back to the first bank.
    for (detent, hz) in [(1, 441), (-1, 440)] {
        let event = Rotate(detent);
        assert_eq!(
            ui.live_tool_input(event),
            Some(opendac::signal::Signal::Sine(hz))
        );
        let mut new = Framebuffer::default();
        ui.render(&mut new);
        assert!(new.changed_pages(&old).count_ones() > 1);
        assert!(exact(&nano, &old));
        let start = nano.cycles();
        nano.input(event);
        let mut pcm = Vec::new();
        loop {
            nano.run(SAMPLE).unwrap();
            pcm.extend(nano.drain());
            let elapsed = nano.cycles() - start;
            assert!(elapsed <= DEADLINE, "{hz} Hz: OLED update timed out");
            if exact(&nano, &new) {
                let frames = pcm.len() as u64 / 2;
                assert!(
                    pcm.len().is_multiple_of(2)
                        && (elapsed / CYCLES_PER_FRAME..=elapsed.div_ceil(CYCLES_PER_FRAME))
                            .contains(&frames)
                        && pcm.chunks_exact(480).all(|chunk| signal(chunk) > 0),
                    "{hz} Hz: I²S gap in {frames} frames over {elapsed} cycles"
                );
                eprintln!(
                    "{hz} Hz: {:.2} ms, {frames} stereo frames",
                    elapsed as f64 / CYCLES_PER_MS as f64
                );
                break;
            }
            assert!(
                exact(&nano, &old),
                "{hz} Hz: mixed OLED frame at {elapsed} cycles"
            );
        }
        old = new;
    }
}

// With flac on PATH, run from the repository root against an existing linked player ELF:
// NANO_RX=/absolute/path/to/player cargo test --offline --locked --release -p opendac-sim --test nano_endurance flac_navigation_latency -- --ignored --exact --nocapture
#[test]
#[ignore = "requires flac, a linked player ELF and a release build"]
fn flac_navigation_latency() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };

    const RATE: u64 = 44_100;
    // Encode a long version of the stereo fixture so no action is close to EOF.
    let mut encoder = Command::new("flac")
        .args([
            "--silent",
            "--stdout",
            "--no-padding",
            "--no-seektable",
            "--tag=ALBUM=North",
            "--tag=TRACKNUMBER=4",
            "--tag=TITLE=Test",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run flac");
    let mut input = encoder.stdin.take().unwrap();
    let encoded = std::thread::scope(|scope| {
        scope.spawn(move || {
            let mut wav = wave_frames(12 * RATE as usize);
            wav[24..28].copy_from_slice(&(RATE as u32).to_le_bytes());
            wav[28..32].copy_from_slice(&(4 * RATE as u32).to_le_bytes());
            input.write_all(&wav).unwrap();
        });
        encoder.wait_with_output().unwrap()
    });
    assert!(
        encoded.status.success(),
        "FLAC encoding failed: {}",
        String::from_utf8_lossy(&encoded.stderr)
    );

    check_flac_navigation(encoded.stdout.clone(), false);
    check_flac_navigation(encoded.stdout, true);
}

fn check_flac_navigation(flac: Vec<u8>, paused: bool) {
    use Event::{Back, Next, Play, Rotate, Select};
    const RATE: u64 = 44_100;
    const CLOCK: u64 = 48_000_000;
    const SAMPLE: u32 = 6_000; // Approximately 0.25 ms of board time.
    const DEADLINE: u64 = 180 * CLOCK / 1000;
    const DWELL: u64 = CLOCK / 10; // Watch the new page through subsequent redraws.

    let mut files = vec![("ALBUM01/TEST_04.flac".into(), flac)];
    for i in 2..=12 {
        files.push((format!("ALBUM{i:02}/DUMMY.wav"), wave_frames(256)));
    }
    let mut nano = Nano::load(&player_image()).unwrap();
    mount(&mut nano, files);
    nano.run(16_000_000).unwrap();
    nano.device_enumerate().unwrap();
    for phase in ["Player", "Files", "ALBUM01"] {
        settle(&mut nano, Select, phase);
    }
    let tracks = ["TEST_04.flac", "", ""];
    await_screen(
        &mut nano,
        &list_frame("ALBUM01", 0, tracks, [MusicRow::Track; 3]),
        "FLAC row",
    );
    nano.input(Play);
    let mut ui = Ui::standalone();
    ui.set_battery(BOOT_BATTERY);
    ui.set_music_directory(
        Directory::Loaded {
            folders: 0,
            tracks: 1,
        },
        true,
        0,
        1,
    );
    ui.input(Play);
    let mut tagged = Framebuffer::default();
    ui.render_music_serviced(&mut tagged, "04 Test", || {});
    let mut audible = false;
    assert!(
        (0..30).any(|_| {
            audible |= signal(&step(&mut nano, "start FLAC")) > 100;
            audible && label(&nano, &tagged)
        }),
        "FLAC did not play with its tagged caption"
    );
    if paused {
        settle(&mut nano, Select, "pause on Now Playing");
        nano.run(6_000_000).unwrap();
        assert_eq!(
            signal(&nano.drain()),
            0,
            "FLAC remained audible after pause"
        );
    }
    settle(&mut nano, Back, "browse from Now Playing");
    let active_tracks = transport_frame(
        tracks,
        0,
        "ALBUM01",
        (1, 1),
        [MusicRow::Track; 3],
        Some(Some(0)),
        paused,
    );
    assert!(
        (0..30).any(|_| {
            step(&mut nano, "await active FLAC list");
            active_browser(&nano, &active_tracks)
        }),
        "Now Playing did not return to the active FLAC list"
    );
    nano.input(Back);

    let page = |index: usize, top, total| {
        let rows: [String; 3] = std::array::from_fn(|i| format!("ALBUM{:02}", top + i + 1));
        transport_frame(
            rows.each_ref().map(String::as_str),
            index - top,
            "SD CARD",
            (index as u32 + 1, total),
            [MusicRow::Folder; 3],
            Some(None),
            paused,
        )
    };
    let root = page(0, 0, 0);
    if !(0..40).any(|_| {
        step(&mut nano, "await SD root");
        active_browser(&nano, &root)
    }) {
        show_frame(&nano);
        panic!("did not return to SD root");
    }
    // The parent can appear before the long Back gesture has released.
    nano.run((DWELL / 2) as u32).unwrap();
    // Each tap must reach its own completed frame before the next tap.
    // A fixed five-step sleep can end during a FLAC refill or OLED transfer.
    for at in 1usize..=7 {
        let expected = page(at, (at - 1).min(5), 0);
        nano.input(Next);
        let start = nano.cycles();
        loop {
            step(&mut nano, "advance to edge of first folder page");
            let elapsed = nano.cycles() - start;
            if elapsed >= DWELL && active_browser(&nano, &expected) {
                break;
            }
            assert!(elapsed < CLOCK / 2, "setup tap {at} did not settle");
        }
    }

    let before_samples = battery_snapshot(&mut nano, 31);
    let start_status = nano.device_ntv1(1).unwrap();
    nano.drain();
    assert_eq!(&start_status[..2], &[2, RATE as u32], "{start_status:?}");
    // Measure from input enqueue through the first sampled destination frame.
    let first_start = nano.cycles();
    let mut frames = 0;
    for (phase, event, old, new) in [
        (
            "forward across boundary",
            Rotate(1),
            page(7, 5, 0),
            page(8, 7, 12),
        ),
        (
            "advance within next page",
            Rotate(1),
            page(8, 7, 12),
            page(9, 8, 12),
        ),
        (
            "rocker during sampling",
            Next,
            page(9, 8, 12),
            page(10, 9, 12),
        ),
    ] {
        if !active_browser(&nano, &old) {
            show_frame(&nano);
            panic!("{phase}: wrong starting page");
        }
        // The simulated rocker is held for 45 ms and fires on release.
        // Apply the wheel deadline from rocker release.
        let deadline = DEADLINE + if event == Next { 45 * CLOCK / 1000 } else { 0 };
        let start = nano.cycles();
        nano.input(event);
        let mut published = None;
        let mut retained = false;
        loop {
            let before = nano.cycles();
            nano.run(SAMPLE).unwrap();
            let pcm = nano.drain();
            let elapsed = nano.cycles() - start;
            let expected = (nano.cycles() - before) * RATE;
            let captured = pcm.len() as u64 / 2;
            assert!(
                pcm.len().is_multiple_of(2)
                    && (expected / CLOCK..=expected.div_ceil(CLOCK)).contains(&captured)
                    && (paused || signal(&pcm) > 0),
                "{phase}: I²S gap at {elapsed} cycles with {captured} frames"
            );
            if paused {
                assert_eq!(signal(&pcm), 0, "{phase}: audio during pause");
            }
            frames += captured;
            if active_browser(&nano, &new) {
                if published.is_none() {
                    assert!(elapsed <= deadline, "{phase}: missed input deadline");
                    published = Some(elapsed);
                }
            } else if published.is_none() && active_browser(&nano, &old) {
                retained = true;
            } else {
                show_frame(&nano);
                panic!("{phase}: unexpected OLED frame at {elapsed} cycles");
            }
            if let Some(at) = published {
                if elapsed - at >= DWELL {
                    assert!(retained, "{phase}: old page was never sampled");
                    eprintln!("{phase}: {:.2} ms", at as f64 / (CLOCK / 1000) as f64);
                    break;
                }
            } else {
                assert!(elapsed < deadline, "{phase}: missed input deadline");
            }
        }
    }
    let expected = (nano.cycles() - first_start) * RATE;
    assert!(
        (expected / CLOCK..=expected.div_ceil(CLOCK)).contains(&frames),
        "cumulative I²S gap after {frames} frames"
    );
    let end_status = nano.device_ntv1(2).unwrap();
    assert_eq!(&end_status[..2], &[2, RATE as u32], "{end_status:?}");
    // NTV1 reports firmware faults and underruns at words 4 and 6.
    assert_eq!([end_status[4], end_status[6]], [0, 0], "{end_status:?}");
    if !paused {
        assert!(end_status[2] > start_status[2], "FLAC stopped advancing");
    }
    let after_samples = battery_snapshot(&mut nano, 32);
    assert_ne!(before_samples[12..16], after_samples[12..16]);
    assert_eq!(after_samples[22..24], 800u16.to_le_bytes());
    eprintln!("{frames} continuous stereo frames, paused={paused}, zero faults and underruns");
}

#[test]
#[ignore = "requires the linked player ELF and a release build"]
fn library_cursor_and_selected_marquee() {
    use Event::{Rotate, Select};
    let mut nano = Nano::load(&player_image()).unwrap();
    let long = "A LONG TITLE WITH [EXTRA_TEXT].WAV";
    let rows = ["FOLDER", long, "B SHORT.WAV"];
    let kinds = [MusicRow::Folder, MusicRow::Track, MusicRow::Track];
    mount(
        &mut nano,
        vec![
            ("FOLDER/CHILD.WAV".into(), wave_frames(256)),
            (long.into(), wave_frames(256)),
            ("B SHORT.WAV".into(), wave_frames(256)),
        ],
    );
    nano.run(16_000_000).unwrap();
    for phase in ["Player", "Files"] {
        settle(&mut nano, Select, phase);
    }
    let first = list_frame("SD CARD", 0, rows, kinds);
    await_screen(&mut nano, &first, "load folder followed by two file rows");
    assert!(
        first.pixel(1, 7),
        "focused folder has a full-width highlight"
    );

    let selected = list_frame("SD CARD", 1, rows, kinds);
    nano.input(Rotate(1));
    // Include data packet boundaries. The highlight must never be split
    // between the selected row and the previous one.
    for _ in 0..500 {
        nano.run(10_000).unwrap();
        assert!(
            exact(&nano, &first) || exact(&nano, &selected),
            "partial selection repaint"
        );
    }
    nano.drain();
    assert!(exact(&nano, &selected));
    assert!(!selected.pixel(0, 7) && selected.pixel(1, 15));
    let initial = *nano.frame();
    for _ in 0..6 {
        step(&mut nano, "marquee initial dwell");
        assert_eq!(*nano.frame(), initial);
    }
    let prefix = list_frame(
        "SD CARD",
        1,
        ["FOLDER", "A LONG TITLE WITH", "B SHORT.WAV"],
        kinds,
    );
    let moved_by_pixels = (0..54).any(|_| {
        step(&mut nano, "marquee advance");
        assert!(
            matches_screen(&nano, &selected, (0..16).chain(23..32), 128)
                && matches_screen(&nano, &selected, 16..23, 13),
            "marquee changed the header, highlight, icon or an unselected row"
        );
        (1..6).any(|offset| {
            (16..23).all(|y| {
                (13..95).all(|x| {
                    let lit = nano.frame()[128 * (y / 8) + x] >> (y % 8) & 1 != 0;
                    lit == prefix.pixel(x + offset, y)
                })
            })
        })
    });
    assert!(
        moved_by_pixels,
        "the selected label never moved within a glyph"
    );

    settle(&mut nano, Rotate(1), "select short file");
    let short = list_frame("SD CARD", 2, rows, kinds);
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
    let repeated = (0..220).any(|_| {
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
fn now_playing_scrolls_long_title_and_shows_temporary_volume() {
    let mut nano = Nano::load(&player_image()).unwrap();
    let title = "ABCDEFGHIJKLMNOPQRSTUV";
    mount(
        &mut nano,
        vec![
            (format!("{title}.WAV"), wave_frames(192_000)),
            ("B SHORT.WAV".into(), wave_frames(192_000)),
        ],
    );
    nano.run(16_000_000).unwrap();
    for phase in ["Player", "Files"] {
        settle(&mut nano, Event::Select, phase);
    }
    let directory = Directory::Loaded {
        folders: 0,
        tracks: 2,
    };
    let list = list_frame(
        "SD CARD",
        0,
        ["ABCDEFGHIJKLMNOPQRSTUV.WAV", "B SHORT.WAV", ""],
        [MusicRow::Track; 3],
    );
    await_screen(&mut nano, &list, "load long title");

    let mut ui = Ui::nano();
    ui.set_battery(BOOT_BATTERY);
    ui.enable_music();
    ui.input(Event::Select);
    ui.set_music_directory(directory, false, 0, 1);
    ui.input(Event::Select);
    ui.set_music_format(MusicFormat::WavPcm16Stereo48k);
    let mut expected = Framebuffer::default();
    ui.render_music_serviced(&mut expected, title, || {});
    nano.input(Event::Select);
    assert!((0..40).any(|_| {
        step(&mut nano, "start long title");
        label(&nano, &expected)
    }));

    ui.tick(750);
    // Cover two 125 ms display refreshes in 32 ms marquee steps. A queued
    // WAV now stages the decoder mirror before the first meter update.
    let scrolled_titles: [Framebuffer; 8] = std::array::from_fn(|_| {
        let mut frame = Framebuffer::default();
        ui.tick(32);
        ui.render_music_serviced(&mut frame, title, || {});
        frame
    });
    // Sample any early pixel offset to allow for startup and panel refresh pacing.
    let scrolled = (0..62).any(|_| {
        step(&mut nano, "scroll long title");
        !label(&nano, &expected) && scrolled_titles.iter().any(|frame| label(&nano, frame))
    });
    if !scrolled {
        show_frame(&nano);
    }
    assert!(scrolled, "Now Playing did not show the scrolled title");

    ui.input(Event::Next);
    ui.set_music_format(MusicFormat::WavPcm16Stereo48k);
    ui.render_music_serviced(&mut expected, "B SHORT", || {});
    nano.input(Event::Next);
    assert!((0..48).any(|_| {
        // The new title and nonzero I²S samples can precede the first
        // active meter frame during a track switch. Wait for both channels
        // at x=91 (rows 9–11 and 13–15) before testing playback controls.
        let pcm = step(&mut nano, "switch to short title");
        let meters = nano.frame()[128 + 91] & 0xee == 0xee;
        meters
            && signal(&pcm) > 100
            && label(&nano, &expected)
            && matches_region(&nano, &expected, 25..32, 40..88)
    }));

    let details = expected.clone();
    ui.input(Event::Rotate(1));
    ui.render_music_serviced(&mut expected, "B SHORT", || {});
    assert_ne!(
        expected, details,
        "wheel changed the reference volume feedback"
    );
    nano.input(Event::Rotate(1));
    assert!(
        (0..36).any(|_| {
            step(&mut nano, "show listening volume");
            matches_screen(&nano, &expected, 0..16, 128)
                && matches_region(&nano, &expected, 25..32, 40..88)
        }),
        "volume overlay failed to preserve title, transport indicator, and format"
    );
    assert!(
        (0..40).any(|_| {
            step(&mut nano, "expire listening volume");
            matches_screen(&nano, &details, 0..16, 90)
        }),
        "secondary row did not return after volume feedback"
    );
}

fn power_report(
    nano: &mut Nano,
    seq: u16,
    command: opendac::device_protocol::power::Command,
) -> [u8; 2] {
    use opendac::device_protocol::power;
    let request = power::request(seq, command);
    let reply = nano.device_exchange(&request).expect("USB power reply");
    assert_eq!(
        reply[..8],
        [1, 0x9c, request[2], request[3], b'P', b'W', b'R', b'1']
    );
    assert!(reply[10..].iter().all(|&byte| byte == 0));
    [reply[8], reply[9]]
}

#[test]
#[ignore = "requires the existing linked Virtual Nano ELF and a release build"]
fn usb_shutdown_stops_active_playback_and_remains_quiesced() {
    use opendac::device_protocol::{
        Command as Control, Reply, diagnostic,
        power::{Command, Stage},
    };

    let refs = screens();
    let mut nano = boot(&refs);
    nano.device_enumerate().expect("enumerate Control HID");
    assert_eq!(
        power_report(&mut nano, 1, Command::Status),
        [Stage::Running as u8, 0]
    );
    settle(&mut nano, Event::Rotate(1), "select WAV for shutdown");
    start_wav(&mut nano, &refs, "start WAV before explicit shutdown");

    let mut malformed = opendac::device_protocol::power::request(2, Command::Shutdown);
    malformed[5] = 0;
    assert_eq!(nano.device_exchange(&malformed).unwrap()[1], 0xff);
    assert_eq!(
        power_report(&mut nano, 3, Command::Status),
        [Stage::Running as u8, 0]
    );
    assert!(nano.playback_probe().tx);
    assert_ne!(nano.frame(), &[0; 512]);

    // Leave Now Playing to force a paced OLED refresh while WAV keeps playing.
    assert_eq!(
        nano.device_command(10, Control::Input(Event::Select))
            .unwrap(),
        Reply::Ack
    );
    // Submit SET_REPORT while the transfer owns the display bus.
    for _ in 0..24_000 {
        if nano.oled_transfer_active() {
            break;
        }
        nano.run(512).unwrap();
    }
    assert!(
        nano.oled_transfer_active(),
        "did not reach an in-flight OLED transfer"
    );
    assert!(nano.playback_probe().tx);
    assert_eq!(
        power_report(&mut nano, 4, Command::Shutdown),
        [Stage::SilenceAudio as u8, 0]
    );
    let mut signal_after_request = 0;
    for _ in 0..48 {
        signal_after_request += signal(&step(&mut nano, "quiesce while locally playing"));
        let state = power_report(&mut nano, 5, Command::Status);
        assert_eq!(state[1], 0, "shutdown blocked at stage {}", state[0]);
        if state[0] == Stage::Quiesced as u8 {
            break;
        }
    }
    assert_eq!(
        power_report(&mut nano, 6, Command::Status),
        [Stage::Quiesced as u8, 0]
    );
    assert!(
        signal_after_request < 12_000,
        "WAV should stop well before EOF"
    );

    let stopped = nano.playback_probe();
    assert!(!stopped.tx && stopped.dma_channels == 0 && stopped.irq_closed);
    assert!(stopped.sd_idle && stopped.cal_idle && stopped.stack_floors_intact);
    assert!(!stopped.codec_awake && !stopped.headphone_rail && !nano.codec_unmuted());
    assert_eq!(nano.frame(), &[0; 512]);
    assert!(!nano.oled_transfer_active());

    assert_eq!(
        nano.device_command(7, Control::Input(Event::Play)).unwrap(),
        Reply::Error
    );
    assert_eq!(
        nano.device_exchange(&diagnostic::loader_request(8))
            .unwrap()[1],
        0xff
    );
    nano.input(Event::Play);
    mount(&mut nano, album());
    nano.device_enumerate()
        .expect("re-enumerate after quiescence");
    quiet(
        &mut nano,
        &Framebuffer::default(),
        "remain quiescent after reconnect",
    );
    assert_eq!(
        power_report(&mut nano, 9, Command::Shutdown),
        [Stage::Quiesced as u8, 0]
    );
    assert_eq!(nano.playback_probe().dma_arms, stopped.dma_arms);
}

#[test]
#[ignore = "requires the existing linked Virtual Nano ELF and a release build"]
fn usb_shutdown_panel_failure_stays_blocked() {
    use opendac::device_protocol::{
        Command as Control, Reply,
        power::{Command, Stage},
    };

    let refs = screens();
    let mut nano = boot(&refs);
    nano.device_enumerate().expect("enumerate Control HID");
    let before = *nano.frame();
    nano.set_oled_acknowledge(false);

    assert_eq!(
        power_report(&mut nano, 1, Command::Shutdown),
        [Stage::SilenceAudio as u8, 0]
    );
    step(&mut nano, "bounded OLED NACK");
    assert_eq!(
        power_report(&mut nano, 2, Command::Status),
        [Stage::BlankDisplay as u8, 1]
    );
    assert_eq!(nano.frame(), &before);
    assert!(nano.playback_probe().sd_idle);

    nano.set_oled_acknowledge(true);
    nano.input(Event::Play);
    assert_eq!(
        nano.device_command(3, Control::Input(Event::Select))
            .unwrap(),
        Reply::Error
    );
    assert_eq!(
        signal(&step(&mut nano, "blocked shutdown rejects input")),
        0
    );
    assert_eq!(
        power_report(&mut nano, 4, Command::Shutdown),
        [Stage::BlankDisplay as u8, 1]
    );
    assert_eq!(nano.frame(), &before);
}

#[test]
#[ignore = "requires the existing linked Virtual Nano ELF and a release build"]
fn usb_shutdown_near_eof_prevents_queue_advance() {
    use opendac::device_protocol::power::{Command, Stage};

    let refs = screens();
    let mut nano = boot(&refs);
    nano.device_enumerate().expect("enumerate Control HID");
    settle(
        &mut nano,
        Event::Rotate(1),
        "select WAV for near-EOF shutdown",
    );
    start_wav(&mut nano, &refs, "start WAV before near-EOF shutdown");

    // Submit a report in the last 125 ms of playback. Keep advancing in
    // short slices so the MP3 cannot already have become the current owner.
    let mut near_eof = false;
    for seq in 0..120 {
        let status = nano.device_ntv1(seq).expect("read playback progress");
        if status[0] == 2 && status[2] >= WAV_FRAMES as u32 - 6_000 {
            near_eof = true;
            break;
        }
        nano.run(250_000).unwrap();
        nano.drain();
    }
    assert!(near_eof, "did not reach the end of the WAV while playing");
    nano.clear_codec_events();
    assert_eq!(
        power_report(&mut nano, 1, Command::Shutdown),
        [Stage::SilenceAudio as u8, 0]
    );
    for _ in 0..48 {
        step(&mut nano, "stop near EOF");
        assert!(!label(&nano, &refs.playing[2]), "queue advanced to MP3");
        if power_report(&mut nano, 2, Command::Status) == [Stage::Quiesced as u8, 0] {
            break;
        }
    }
    assert_eq!(
        power_report(&mut nano, 3, Command::Status),
        [Stage::Quiesced as u8, 0]
    );
    let stopped = nano.playback_probe();
    quiet(
        &mut nano,
        &Framebuffer::default(),
        "no auto-advance after EOF",
    );
    assert_eq!(nano.playback_probe().dma_arms, stopped.dma_arms);
    assert!(
        nano.codec_events()
            .iter()
            .all(|event| event.register != 0x090003 || event.value & 7 != 4),
        "codec unmuted again after shutdown was latched"
    );
}

#[test]
#[ignore = "requires the linked player"]
fn stereo_peaks_follow_source_and_clear_when_paused() {
    let mut nano = Nano::load(&player_image()).unwrap();
    mount(&mut nano, vec![("LEVELS.WAV".into(), wave_frames(480_000))]);
    nano.run(16_000_000).unwrap();
    for phase in ["Player", "Files", "track"] {
        settle(&mut nano, Event::Select, phase);
    }
    let widths = |nano: &Nano| {
        [0x0e, 0xe0].map(|mask| {
            (0..12)
                .filter(|&i| {
                    let x = 128 + 91 + i * 3;
                    (x..x + 2).all(|j| nano.frame()[j] & mask == mask)
                        && (i == 11 || nano.frame()[x + 2] & mask == 0)
                })
                .count()
        })
    };
    for (event, expected) in [
        (None, [6, 5]),
        (Some(Event::Rotate(-5)), [0, 0]),
        (None, [6, 5]),
        (Some(Event::Play), [0, 0]),
        (Some(Event::Play), [6, 5]),
    ] {
        if let Some(input) = event {
            settle(&mut nano, input, "meter input");
        }
        assert!(
            (0..48).any(|_| {
                step(&mut nano, "meter update");
                widths(&nano) == expected
            }),
            "meter widths {:?}",
            widths(&nano)
        );
    }
}

#[test]
#[ignore = "requires the linked player"]
fn settings_and_home_keep_music_running_until_explicit_return() {
    let mut nano = Nano::load(&player_image()).unwrap();
    mount(&mut nano, vec![("RETURN.WAV".into(), wave_frames(720_000))]);
    nano.run(16_000_000).unwrap();
    let home = *nano.frame();
    for phase in ["Player", "Files", "start"] {
        settle(&mut nano, Event::Select, phase);
    }
    for _ in 0..24 {
        step(&mut nano, "playing");
    }
    let title = nano.frame()[..128].to_vec();
    settle(&mut nano, Event::Back, "browse");
    settle(&mut nano, Event::Back, "library");
    settle(&mut nano, Event::Back, "home");
    assert!(
        (0..48).any(|_| {
            step(&mut nano, "publish Home");
            nano.frame() == &home
        }),
        "Home unreachable"
    );
    let start = nano.cycles();
    while nano.cycles() - start < 6 * 48_000_000 {
        let pcm = step(&mut nano, "idle at Home");
        assert!(signal(&pcm) > 0, "audio stopped at Home");
        assert_eq!(*nano.frame(), home);
    }
    let mut ui = Ui::nano();
    ui.set_battery(BOOT_BATTERY);
    ui.enable_music();
    ui.enable_usb();
    ui.equalizer().restore(None, false, Default::default());
    for event in [
        Event::Rotate(3),
        Event::Select,
        Event::Rotate(1),
        Event::Select,
        Event::Rotate(1),
        Event::Back,
        Event::Back,
    ] {
        ui.input(event);
        let mut expected = Framebuffer::default();
        ui.render(&mut expected);
        nano.input(event);
        assert!(
            (0..48).any(|_| {
                let pcm = step(&mut nano, "navigate Settings");
                assert!(signal(&pcm) > 0, "audio stopped in Settings");
                // The linked player also renders battery and rocker status.
                matches_screen(&nano, &expected, 8..32, 128)
            }),
            "Settings did not publish after {event:?}"
        );
    }
    nano.input(Event::Back);
    assert!(
        (0..48).any(|_| {
            let pcm = step(&mut nano, "return");
            assert!(signal(&pcm) > 0);
            nano.frame()[..128] == title
        }),
        "title missing after explicit return"
    );
}

fn battery_snapshot(nano: &mut Nano, seq: u16) -> [u8; 64] {
    let mut request = opendac::device_protocol::battery::request(seq);
    let reply = nano.device_exchange(&request).unwrap();
    request[1] |= 0x80;
    assert_eq!(reply[..4], request[..4]);
    assert_eq!(&reply[4..8], b"BAT1");
    reply
}

#[test]
#[ignore = "requires linked player"]
fn battery_supply_and_timeout() {
    use opendac::battery::{Battery, Supply};
    let battery = Battery {
        percent: Some(86),
        ..BOOT_BATTERY
    };
    let empty = Battery {
        level: Some(0),
        percent: Some(0),
        ..Battery::default()
    };
    let full = Battery {
        supply: Supply::Full,
        level: Some(4),
        percent: Some(100),
        ..Battery::default()
    };
    let mut nano = Nano::load(&player_image()).unwrap();
    nano.run(24_000_000).unwrap();
    nano.device_enumerate().unwrap();
    let mut ui = Ui::nano();
    ui.enable_music();
    ui.enable_usb();
    ui.equalizer().restore(None, false, Default::default());
    let mut check = |nano: &mut Nano, battery, label| {
        ui.set_battery(battery);
        let mut frame = Framebuffer::default();
        ui.render(&mut frame);
        await_screen(nano, &frame, label);
    };
    check(&mut nano, battery, "battery");
    nano.set_power_inputs(true, true);
    nano.set_battery_adc(Some(870));
    for (level, label) in [(0, "attach"), (1, "charging animation")] {
        check(
            &mut nano,
            Battery {
                supply: Supply::Charging,
                level: Some(level),
                ..Battery::default()
            },
            label,
        );
    }
    for _ in 0..60 {
        step(&mut nano, "sustained USB");
    }
    check(&mut nano, full, "full after sustained USB");
    let r = battery_snapshot(&mut nano, 1);
    assert_eq!((r[8], r[16], r[20], r[32]), (7, 1, 1, 1));
    assert_eq!(r[22..24], 870u16.to_le_bytes());
    assert_eq!(r[34..36], 800u16.to_le_bytes());
    nano.set_battery_adc(Some(707));
    nano.set_power_inputs(false, false);
    check(&mut nano, empty, "detach");
    let r = battery_snapshot(&mut nano, 2);
    assert_eq!((r[8], r[16]), (4, 2));
    assert_eq!(r[34..36], 707u16.to_le_bytes());
    nano.set_battery_adc(None);
    for _ in 0..100 {
        step(&mut nano, "ADC timeout");
    }
    check(&mut nano, Battery::default(), "stale");
    nano.set_battery_adc(Some(800));
    check(&mut nano, battery, "recovery");

    nano.set_power_inputs(true, false);
    nano.set_battery_adc(Some(870));
    for _ in 0..60 {
        step(&mut nano, "sustained USB with GPIO low");
    }
    check(&mut nano, full, "full with GPIO low");
    nano.set_battery_adc(Some(707));
    nano.set_power_inputs(false, true);
    check(&mut nano, empty, "battery supply restored");
}

#[test]
#[ignore = "requires the linked Virtual Nano ELF"]
fn first_group_load_reuses_background_scan() {
    use Event::{Back, Rotate, Select};
    let image = player_image();
    let files = || {
        (0..256)
            .rev()
            .map(|i| {
                let mut wav = wave_frames(128);
                let info =
                    format!("LIST\x20\0\0\0INFOIART\x05\0\0\0A{i:04}\0IPRD\x05\0\0\0B{i:04}\0");
                wav.splice(36..36, info.bytes());
                let size = (wav.len() - 8) as u32;
                wav[4..8].copy_from_slice(&size.to_le_bytes());
                (format!("S{i:04}.WAV"), wav)
            })
            .collect()
    };
    for view in [1, 2] {
        let expected = if view == 1 {
            browser_frame(
                ["A0000", "A0001", "A0002"],
                0,
                "Artists",
                (1, 0),
                [MusicRow::Artist; 3],
                None,
            )
        } else {
            browser_frame(
                ["B0000", "B0001", "B0002"],
                0,
                "Albums",
                (1, 0),
                [MusicRow::Album; 3],
                None,
            )
        };
        let mut total = None;
        for idle in [0, 4_000_000, 12_000_000] {
            let mut nano = Nano::load(&image).unwrap();
            mount(&mut nano, files());
            nano.run(16_000_000).unwrap();
            nano.input(Select);
            nano.run(2_000_000).unwrap();
            nano.input(Rotate(view));
            nano.run(2_000_000 + idle).unwrap();
            for visit in 0..2 {
                let before = nano.sd_reads();
                let start = nano.cycles();
                nano.input(Select);
                // Resolve completion within the last 200k-cycle interval
                // before the deadline. Each budget unit runs two cycles.
                for _ in 0..8000 {
                    nano.run(10_000).unwrap();
                    if exact(&nano, &expected) {
                        break;
                    }
                }
                let elapsed = nano.cycles() - start;
                let reads = nano.sd_reads() - before;
                eprintln!(
                    "view={view} idle={idle} visit={visit} cycles={elapsed} reads={reads} total={}",
                    nano.sd_reads()
                );
                assert!(exact(&nano, &expected));
                // All schedules must finish the same single pass.
                assert_eq!(*total.get_or_insert(nano.sd_reads()), nano.sd_reads());
                if idle >= 12_000_000 || visit > 0 {
                    assert_eq!(reads, 0);
                    assert!(elapsed < 6_000_000);
                } else if idle > 0 {
                    assert!(reads > 0 && reads < 600);
                } else {
                    assert!(elapsed < 21_000_000);
                }
                if visit == 0 {
                    nano.input(Back);
                    // A physical Back is a 575 ms hold followed by release.
                    nano.run(18_000_000).unwrap();
                    assert!(!exact(&nano, &expected));
                }
            }
        }
    }
}

#[test]
#[ignore = "requires the linked player"]
fn emmc_settings_survive_cold_boot() {
    use Event::{Back, Rotate, Select};
    use opendac::device_protocol::power::{Command, Stage};
    use opendac_sim::nano::EmmcImage;
    let image = player_image();
    let cold_boot = |storage| {
        let mut n = Nano::load(&image).unwrap();
        n.attach_emmc(storage);
        n.enable_stack_measurement();
        mount(&mut n, vec![("LEVEL.WAV".into(), wave_frames(240_000))]);
        n.run(16_000_000).unwrap();
        n
    };
    fn play(n: &mut Nano, percent: u8) {
        n.clear_codec_events();
        for phase in ["Player", "Files", "SD Card", "play"] {
            settle(n, Select, phase);
        }
        n.run(20_000_000).unwrap();
        let target = ((100 - percent) as u16 * 145 + 49) / 99;
        assert!(n.codec_unmuted());
        // The firmware links both channels to the A volume register.
        let register = 0x090002;
        assert_eq!(
            n.codec_events()
                .iter()
                .rfind(|e| e.register == register)
                .unwrap()
                .value,
            target as u8,
            "expected {percent}%"
        );
    }
    fn shutdown(n: &mut Nano) -> EmmcImage {
        n.device_enumerate().unwrap();
        power_report(n, 1, Command::Shutdown);
        for seq in 2..60 {
            step(n, "save before shutdown");
            if power_report(n, seq, Command::Status) == [Stage::Quiesced as u8, 0] {
                eprintln!("settings stack {:?}", n.stack_watermarks().unwrap());
                return n.take_emmc().unwrap();
            }
        }
        panic!("shutdown did not quiesce");
    }
    fn edit(n: &mut Nano, delta: i32) {
        for event in [Rotate(3), Select, Rotate(4), Select, Rotate(delta), Select] {
            settle(n, event, "startup volume");
        }
    }

    fn return_to_player(n: &mut Nano) {
        // Back holds the physical wheel for 575 ms followed by a 25 ms
        // release. Finish the gesture before rotating away from Settings.
        n.input(Back);
        for _ in 0..24 {
            step(n, "release wheel at Home");
        }
        settle(n, Rotate(-3), "Player");
    }

    let mut n = cold_boot(EmmcImage::formatted());
    edit(&mut n, 2);
    for event in [Rotate(1), Select, Rotate(3), Select] {
        settle(&mut n, event, "fixed volume 18%");
    }
    // Idle save without a shutdown signal. Only the medium crosses resets.
    n.run(100_000_000).unwrap();
    let mut n = cold_boot(n.take_emmc().unwrap());
    edit(&mut n, -1);
    return_to_player(&mut n);
    play(&mut n, 18);
    settle(&mut n, Rotate(-1), "raise to 19%");
    let mut n = cold_boot(shutdown(&mut n));
    edit(&mut n, -1);
    return_to_player(&mut n);
    play(&mut n, 19);
    let mut n = cold_boot(shutdown(&mut n));
    play(&mut n, 15);
}

#[test]
#[ignore = "requires the linked player"]
fn emmc_settings_save_counts() {
    use Event::{Rotate, Select};
    use opendac::device_protocol::power::{Command, Stage};
    use opendac_sim::nano::EmmcImage;

    fn expect_counts(nano: &mut Nano, seq: u16, counts: [u32; 2]) {
        let mut request = [0; 64];
        request[..2].copy_from_slice(&[1, 0x22]);
        request[2..4].copy_from_slice(&seq.to_le_bytes());
        let mut expected = request;
        expected[1] = 0xa2;
        expected[4..8].copy_from_slice(b"CFG1");
        expected[8..12].copy_from_slice(&counts[0].to_le_bytes());
        expected[12..16].copy_from_slice(&counts[1].to_le_bytes());
        assert_eq!(nano.device_exchange(&request).unwrap(), expected);
    }

    let image = player_image();
    let boot = |storage| {
        let mut nano = Nano::load(&image).unwrap();
        nano.attach_emmc(storage);
        nano.run(16_000_000).unwrap();
        nano.device_enumerate().unwrap();
        nano
    };
    let mut nano = boot(EmmcImage::formatted_internal_sd());
    expect_counts(&mut nano, 0x1234, [0, 0]);
    let mut malformed = [0; 64];
    malformed[..4].copy_from_slice(&[1, 0x22, 0x35, 0x12]);
    for byte in [4, 63] {
        malformed[byte] = 1;
        let reply = nano.device_exchange(&malformed).unwrap();
        assert_eq!(reply[..4], [1, 0xff, 0x35, 0x12]);
        malformed[byte] = 0;
    }

    for event in [Rotate(3), Select, Select, Rotate(2), Select] {
        settle(&mut nano, event, "commit 30-second screen timeout");
    }
    expect_counts(&mut nano, 0x1236, [0, 0]);
    nano.run(75_000_000).unwrap();
    expect_counts(&mut nano, 0x1237, [1, 0]);
    expect_counts(&mut nano, 0x1238, [1, 0]);

    for event in [Select, Rotate(1), Select] {
        settle(&mut nano, event, "commit 60-second screen timeout");
    }
    expect_counts(&mut nano, 0x1239, [1, 0]);
    power_report(&mut nano, 1, Command::Shutdown);
    assert!((2..60).any(|seq| {
        step(&mut nano, "flush settings at shutdown");
        power_report(&mut nano, seq, Command::Status) == [Stage::Quiesced as u8, 0]
    }));
    expect_counts(&mut nano, 0x123a, [1, 1]);
    expect_counts(&mut nano, 0x123b, [1, 1]);

    // First allocated data cluster of the formatted internal SD fixture.
    const RECORD: u32 = 471_104 + 320 + 2 * 3936 + 1;
    let storage = nano.take_emmc().unwrap();
    let record = storage.read_sector(RECORD).unwrap();
    assert_eq!(&record[..8], b"ODCFG001");
    assert_eq!(record[11], 3);

    let mut nano = boot(storage.with_short_transfer(24, RECORD, 64));
    expect_counts(&mut nano, 0x123c, [0, 0]);
    for event in [Rotate(3), Select, Select, Rotate(-1), Select] {
        settle(&mut nano, event, "edit timeout before write fault");
    }
    nano.run(75_000_000).unwrap();
    expect_counts(&mut nano, 0x123d, [0, 0]);
    assert_eq!(nano.take_emmc().unwrap().read_sector(RECORD), Some(record));
}

#[test]
#[ignore = "requires the linked player"]
fn emmc_settings_interrupted_idle_writes() {
    use Event::{Rotate, Select};
    use opendac_sim::nano::EmmcImage;

    // Physical LBAs on the clean formatted_internal_sd fixture. Cluster 2
    // is the root and cluster 3 is the first free cluster.
    const FAT: u32 = 471_104 + 320;
    const FAT_MIRROR: u32 = FAT + 3936;
    const ROOT: u32 = FAT_MIRROR + 3936;
    const RECORD: u32 = ROOT + 1;
    const IDLE_SAVE: u32 = 75_000_000; // 3.125 seconds at 48 MHz
    const TIMEOUT_EDITOR: [Event; 3] = [Rotate(3), Select, Select];

    let image = player_image();
    let cold_boot = |storage| {
        let mut nano = Nano::load(&image).unwrap();
        nano.attach_emmc(storage);
        nano.run(16_000_000).unwrap();
        nano
    };
    fn open_timeout(nano: &mut Nano, expected_index: u8) {
        let mut ui = Ui::nano();
        ui.enable_music();
        ui.enable_usb();
        ui.equalizer().restore(None, false, Default::default());
        let mut settings = ui.settings_bytes();
        settings[3] = expected_index;
        assert!(ui.restore_settings(settings));
        for event in TIMEOUT_EDITOR {
            settle(nano, event, "open screen timeout");
            ui.input(event);
        }
        let mut expected = Framebuffer::default();
        ui.render(&mut expected);
        assert!(
            matches_screen(nano, &expected, 7..32, 128),
            "expected screen timeout option {expected_index}"
        );
    }

    fn commit_timeout(nano: &mut Nano, delta: i32, idle: u32) {
        settle(nano, Rotate(delta), "choose screen timeout");
        settle(nano, Select, "commit screen timeout");
        nano.run(idle).unwrap();
        assert_eq!(nano.sd_reads(), 0);
    }

    fn record(storage: &EmmcImage, timeout_index: u8) -> [u8; 512] {
        let sector = storage.read_sector(RECORD).unwrap();
        assert_eq!(&sector[..8], b"ODCFG001");
        assert_eq!(sector[11], timeout_index);
        sector
    }

    // Fail the final root publication after data and both FAT writes.
    let blank = EmmcImage::formatted_internal_sd();
    let mut nano = cold_boot(blank.with_data_timeout(24, ROOT, 64));
    open_timeout(&mut nano, 0);
    commit_timeout(&mut nano, 2, IDLE_SAVE);
    let interrupted = nano.take_emmc().unwrap();
    record(&interrupted, 2);
    for lba in [FAT, FAT_MIRROR] {
        let fat = interrupted.read_sector(lba).unwrap();
        assert_eq!(fat[12..16], 0x0fff_ffff_u32.to_le_bytes());
    }
    assert_eq!(interrupted.read_sector(ROOT), Some([0; 512]));
    let mut nano = cold_boot(interrupted);
    open_timeout(&mut nano, 0);

    // Establish a published 30-second setting on clean media by waiting idle.
    let mut nano = cold_boot(EmmcImage::formatted_internal_sd());
    open_timeout(&mut nano, 0);
    commit_timeout(&mut nano, 2, IDLE_SAVE);
    let saved = nano.take_emmc().unwrap();
    let old_record = record(&saved, 2);
    let root = saved.read_sector(ROOT).unwrap();
    assert_eq!(&root[..12], b"OPENDAC CFG\x22");
    assert_eq!(root[26..32], [3, 0, 20, 0, 0, 0]);

    // Interrupt the in-place update halfway through CMD24's FIFO transfer.
    let mut nano = cold_boot(saved.with_short_transfer(24, RECORD, 64));
    open_timeout(&mut nano, 2);
    commit_timeout(&mut nano, 1, IDLE_SAVE);
    let interrupted = nano.take_emmc().unwrap();
    assert_eq!(interrupted.read_sector(RECORD), Some(old_record));
    assert_eq!(interrupted.read_sector(ROOT), Some(root));
    let mut nano = cold_boot(interrupted);
    open_timeout(&mut nano, 2);

    // Repeat the fault and leave this instance idle through the one-minute
    // retry interval. The one-shot fault is gone by the time of the retry.
    let saved = nano.take_emmc().unwrap();
    let mut nano = cold_boot(saved.with_short_transfer(24, RECORD, 64));
    open_timeout(&mut nano, 2);
    commit_timeout(&mut nano, 1, IDLE_SAVE + 60 * 24_000_000);
    let retried = nano.take_emmc().unwrap();
    record(&retried, 3);
    assert_eq!(retried.read_sector(ROOT), Some(root));
    let mut nano = cold_boot(retried);
    open_timeout(&mut nano, 3);
}

#[test]
#[ignore = "requires the linked player"]
fn wheel_position_survives_cold_boot() {
    use Event::{Next, Previous, Rotate, Select};
    use opendac_sim::nano::EmmcImage;

    let image = player_image();
    let boot = |storage| {
        let mut nano = Nano::load(&image).unwrap();
        nano.attach_emmc(storage);
        nano.run(24_000_000).unwrap();
        nano
    };
    let mut nano = boot(EmmcImage::formatted_internal_sd());
    let home = opendac::device_protocol::framebuffer(nano.frame());
    assert!(!home.is_blank());
    settle(&mut nano, Next, "right rocker to Tools");
    let tools = opendac::device_protocol::framebuffer(nano.frame());
    assert_ne!(home, tools);
    settle(&mut nano, Previous, "left rocker to Home");
    assert!(matches_screen(&nano, &home, 9..32, 128));
    for event in [
        Rotate(3),
        Select,
        Rotate(6),
        Select,
        Select,
        Rotate(-1),
        Select,
    ] {
        settle(&mut nano, event, "choose wheel left");
    }
    nano.run(75_000_000).unwrap();
    let mut nano = boot(nano.take_emmc().unwrap());
    let upright = |nano: &Nano| {
        let mut frame = opendac::device_protocol::framebuffer(nano.frame());
        frame.rotate_180();
        frame
    };
    assert_eq!(upright(&nano), home);
    // The same physical rocker end now goes forward and the wheel reverses.
    settle(&mut nano, Previous, "left chassis forward rocker");
    assert_eq!(upright(&nano), tools);
    settle(&mut nano, Rotate(1), "left chassis scroll up");
    assert_eq!(upright(&nano), home);
}
