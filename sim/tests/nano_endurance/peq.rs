//! Listener acceptance against a linked PEQ-enabled Virtual Nano player.
//! Use NANO_RX to point at the linked simulator ELF when it is outside the default build directory.

use super::{await_screen, list_frame, mount, player_image, settle, show_frame, step, wave_frames};
use opendac::ui::{Event, MusicRow};
use opendac_sim::nano::{EmmcImage, Nano};

const TITLE: &str = "TUNING.WAV";
const LEFT_PERIOD: usize = 1600; // 30 Hz, well below the Bass Reduction shelf.
const RIGHT_PERIOD: usize = 8; // 6 kHz, well above the shelf.
const LEVEL: f64 = 8000.0;

fn tone(frame: usize, period: usize) -> i16 {
    let phase = (frame % period) as f64 / period as f64;
    (LEVEL * (std::f64::consts::TAU * phase).sin()).round() as i16
}

fn boot(image: &[u8], storage: EmmcImage) -> Nano {
    boot_with_track_length(image, storage, 30)
}

fn boot_with_track_length(image: &[u8], storage: EmmcImage, seconds: usize) -> Nano {
    let mut nano = Nano::load(image).expect("load linked Virtual Nano ELF");
    nano.enable_stack_measurement();
    nano.attach_emmc(storage);
    // Reuse the standard native 48 kHz stereo WAV header.
    let mut wav = wave_frames(seconds * 48_000);
    for (i, frame) in wav[44..].chunks_exact_mut(4).enumerate() {
        frame[..2].copy_from_slice(&tone(i, LEFT_PERIOD).to_le_bytes());
        frame[2..].copy_from_slice(&tone(i, RIGHT_PERIOD).to_le_bytes());
    }
    mount(&mut nano, vec![(TITLE.into(), wav)]);
    for _ in 0..32 {
        step(&mut nano, "boot PEQ-enabled player");
    }
    nano
}

fn start(nano: &mut Nano) {
    for phase in ["open Player", "open Files", "select SD Card"] {
        settle(nano, Event::Select, phase);
    }
    await_screen(
        nano,
        &list_frame("SD CARD", 0, [TITLE, "", ""], [MusicRow::Track; 3]),
        "find test track",
    );
    nano.input(Event::Select);
    for _ in 0..48 {
        let pcm = step(nano, "start test track");
        if nano.codec_unmuted() && pcm.len() >= 2 * LEFT_PERIOD && continuous(&pcm) {
            return;
        }
    }
    show_frame(nano);
    panic!("WAV did not start");
}

fn continuous(pcm: &[i16]) -> bool {
    !pcm.is_empty()
        && pcm.len().is_multiple_of(2)
        && pcm
            .chunks_exact(240 * 2)
            .all(|chunk| chunk.iter().any(|&sample| sample != 0))
}

fn live_step(nano: &mut Nano, phase: &str) -> Vec<i16> {
    let before = nano.cycles();
    let pcm = step(nano, phase);
    let after = nano.cycles();
    // At 48 kHz, one stereo frame takes 1,000 virtual core cycles.
    // Either end of the step can fall between frame boundaries.
    let elapsed = after - before;
    let expected_frames = (elapsed / 1000)..=elapsed.div_ceil(1000);
    let frames = (pcm.len() / 2) as u64;
    let unmuted = nano.codec_unmuted();
    if !continuous(&pcm) || !expected_frames.contains(&frames) || !unmuted {
        let playback = nano.playback_probe();
        let events = nano.codec_events();
        let recent = &events[events.len().saturating_sub(4)..];
        show_frame(nano);
        panic!(
            "{phase}: interrupted playback at cycle {after}: {} PCM samples, \
             expected {expected_frames:?} stereo frames, codec unmuted: {unmuted}; \
             playback: {playback:?}; recent codec writes: {recent:?}",
            pcm.len(),
        );
    }
    pcm
}

fn gesture(nano: &mut Nano, event: Event, phase: &str) {
    nano.input(event);
    // Back is a physical wheel hold in Nano, so allow its release before the
    // next gesture. Also allow foreground rendering to catch up with the panel.
    let steps = match event {
        Event::Back => 24,
        Event::Rotate(delta) if delta.unsigned_abs() > 32 => 12,
        _ => 6,
    };
    for _ in 0..steps {
        live_step(nano, phase);
    }
}

fn capture(nano: &mut Nano, phase: &str) -> Vec<i16> {
    // Wait out prepared audio buffers and coefficient ramps before measuring.
    for _ in 0..12 {
        live_step(nano, phase);
    }
    let mut pcm = Vec::new();
    while pcm.len() < 4 * LEFT_PERIOD {
        pcm.extend(live_step(nano, phase));
    }
    pcm
}

fn assert_bypass(pcm: &[i16], phase: &str) {
    let frames = pcm.chunks_exact(2);
    let offset = (0..LEFT_PERIOD)
        .find(|&offset| {
            frames.clone().take(16).enumerate().all(|(i, pair)| {
                pair == [
                    tone(i + offset, LEFT_PERIOD),
                    tone(i + offset, RIGHT_PERIOD),
                ]
            })
        })
        .unwrap_or_else(|| panic!("{phase}: PCM does not match the source at any phase"));
    assert!(
        frames.enumerate().all(|(i, pair)| {
            pair == [
                tone(i + offset, LEFT_PERIOD),
                tone(i + offset, RIGHT_PERIOD),
            ]
        }),
        "{phase}: bypass PCM differs from the source WAV"
    );
}

// Compare retains the wet bank's trim. For these two low shelves the
// high-frequency reference is within 0.01 dB of that trim. Recover its
// tenth-dB setting independently and check every dry sample against the
// original PCM with only that scalar applied.
fn assert_dry(pcm: &[i16], wet: &[i16], phase: &str) {
    let trim = (channel_gains(wet)[1] * 10.0).round() / 10.0;
    assert!((-0.1..=0.0).contains(&trim), "{phase}: {trim} dB");
    if trim == 0.0 {
        return assert_bypass(pcm, phase);
    }
    let scale = 10.0_f64.powf(trim / 20.0);
    let matches = |i: usize, pair: &[i16]| {
        [LEFT_PERIOD, RIGHT_PERIOD]
            .into_iter()
            .zip(pair)
            .all(|(period, &sample)| {
                (f64::from(sample) - f64::from(tone(i, period)) * scale).abs() <= 1.01
            })
    };
    let aligned = (0..LEFT_PERIOD).any(|offset| {
        pcm.chunks_exact(2)
            .enumerate()
            .all(|(i, pair)| matches(i + offset, pair))
    });
    assert!(aligned, "{phase}: expected dry PCM with {trim} dB trim");
}

fn assert_shelf(pcm: &[i16], expected_db: f64, phase: &str) {
    let db = channel_gains(pcm);
    assert!(
        (db[0] - expected_db).abs() < 0.6 && db[1].abs() < 0.2,
        "{phase}: expected gains [{expected_db}, 0] dB, got {db:?}"
    );
}

fn channel_gains(pcm: &[i16]) -> [f64; 2] {
    let mut power = [0.0; 2];
    for frame in pcm.chunks_exact(2).take(LEFT_PERIOD * 2) {
        for (sum, &sample) in power.iter_mut().zip(frame) {
            *sum += f64::from(sample).powi(2);
        }
    }
    power.map(|sum| 10.0 * (sum / (LEVEL * LEVEL * LEFT_PERIOD as f64)).log10())
}

// Golden 5-row text regions from the Nano OLED layout. Ignore unrelated
// pixels such as the plot, battery, and playback progress.
fn text_pixels(label: &str) -> (usize, [u128; 5]) {
    match label {
        "SETTINGS" => (
            36,
            [
                0x77bbba4e7,
                0x841113508,
                0x671112d66,
                0x141112521,
                0xe7913a4ee,
            ],
        ),
        "SCAN SD CARD" => (
            57,
            [
                0xe73240ee0399ce,
                0x1084b4109042529,
                0xc84ac0c90425c9,
                0x287a4029043d49,
                0x1c74a41ce03a52e,
            ],
        ),
        "EQ OFF" => (28, [0xf3019ef, 0x8482508, 0xe4825ce, 0x8582508, 0xf381908]),
        "OFF" => (14, [0x19ef, 0x2508, 0x25ce, 0x2508, 0x1908]),
        "ON" => (9, [0xc9, 0x12d, 0x12b, 0x129, 0xc9]),
        "DRY" => (13, [0x1ce5, 0x1295, 0x12e2, 0x12a2, 0x1c92]),
        "PRESETS" => (
            33,
            [
                0x1ce79dee7,
                0x129421048,
                0x1ce719c46,
                0x10a405041,
                0x1097b9e4e,
            ],
        ),
        "BUILT IN" => (
            35,
            [
                0x725d0e0e9,
                0x4a490404d,
                0x72490404b,
                0x4a4904049,
                0x719de40e9,
            ],
        ),
        "APPLY PROFILE?" => (
            66,
            [
                0x19ce42839c67ba1ee,
                0x25294282529412101,
                0x25ce41039c97121c2,
                0x3d084102149412100,
                0x2508790212643bde2,
            ],
        ),
        "ENABLE + APPLY" => (
            66,
            [
                0x3d26721e000339c85,
                0x21a94a100404a5285,
                0x3969721c0e04b9c82,
                0x212f4a100407a1082,
                0x3d2973de0004a10f2,
            ],
        ),
        "BASS REDUCTION" => (
            66,
            [
                0x38c73839ee49ddcc9,
                0x25284025094a0892d,
                0x39263039c94a0892b,
                0x25e10829094a08929,
                0x392e7025ee31c9cc9,
            ],
        ),
        "EDIT BANDS" => (
            46,
            [
                0x3dcee0e325c7,
                0x21244094b528,
                0x392440e4ad26,
                0x21244097a521,
                0x3dce40e4a5ce,
            ],
        ),
        "GAIN / DB" => (
            41,
            [
                0xe6748041ce,
                0x10926808129,
                0x1692580812e,
                0x12f24810129,
                0xe9748201ce,
            ],
        ),
        "+0.0" => (17, [0x606, 0x8909, 0x1c909, 0x8909, 0x646]),
        "-0.1" => (16, [0x302, 0x486, 0xe482, 0x482, 0x327]),
        "-0.2" => (17, [0x60e, 0x901, 0x1c906, 0x908, 0x64f]),
        "-0.3" => (17, [0x60e, 0x901, 0x1c906, 0x901, 0x64e]),
        "-0.4" => (17, [0x609, 0x909, 0x1c90f, 0x901, 0x641]),
        "-0.5" => (17, [0x60f, 0x908, 0x1c90e, 0x901, 0x64e]),
        "-0.6" => (17, [0x606, 0x908, 0x1c90e, 0x909, 0x646]),
        "-0.7" => (17, [0x60f, 0x901, 0x1c902, 0x902, 0x644]),
        "-0.8" => (17, [0x606, 0x909, 0x1c906, 0x909, 0x646]),
        "-0.9" => (17, [0x606, 0x909, 0x1c907, 0x901, 0x646]),
        "-4.0" => (17, [0x906, 0x909, 0x1cf09, 0x109, 0x146]),
        "-12.0" => (21, [0x4e06, 0xc109, 0x1c4609, 0x4809, 0xef46]),
        "GAIN" => (18, [0x1cce9, 0x2124d, 0x2d24b, 0x25e49, 0x1d2e9]),
        "SAVE" => (20, [0x7322f, 0x84a28, 0x64a2e, 0x17948, 0xe488f]),
        "PRESET NAME" => (
            53,
            [
                0x1ce79dee09322f,
                0x129421040d4b68,
                0x1ce719c40b4aae,
                0x10a40504097a28,
                0x1097b9e4094a2f,
            ],
        ),
        "USER 01" => (
            32,
            [0x93bdc062, 0x94212096, 0x9339c092, 0x90a14092, 0x673d2067],
        ),
        "SET / HOLD UNDO" => (
            70,
            [
                0x1dee0104990e04a5c6,
                0x21040204a50904b529,
                0x19c40207a50904ad29,
                0x5040404a50904a529,
                0x39e4080499ee0325c6,
            ],
        ),
        "SET TO APPLY" => (
            54,
            [
                0x1dee0e60339c85,
                0x210404904a5285,
                0x19c404904b9c82,
                0x50404907a1082,
                0x39e404604a10f2,
            ],
        ),
        "01" => (8, [0x62, 0x96, 0x92, 0x92, 0x67]),
        "02" => (9, [0xce, 0x121, 0x126, 0x128, 0xcf]),
        "03" => (9, [0xce, 0x121, 0x126, 0x121, 0xce]),
        "04" => (9, [0xc9, 0x129, 0x12f, 0x121, 0xc1]),
        "05" => (9, [0xcf, 0x128, 0x12e, 0x121, 0xce]),
        "06" => (9, [0xc6, 0x128, 0x12e, 0x129, 0xc6]),
        "07" => (9, [0xcf, 0x121, 0x122, 0x122, 0xc4]),
        "08" => (9, [0xc6, 0x129, 0x126, 0x129, 0xc6]),
        "09" => (9, [0xc6, 0x129, 0x127, 0x121, 0xc6]),
        "10" => (8, [0x46, 0xc9, 0x49, 0x49, 0xe6]),
        "RESPONSE" => (
            39,
            [
                0x73cee324ef,
                0x4a1094b508,
                0x738ce4acce,
                0x520284a428,
                0x4bdc8325cf,
            ],
        ),
        "GRAPH" => (24, [0x7719c9, 0x84a529, 0xb725cf, 0x953d09, 0x74a509]),
        "PEAK" => (19, [0x73cc9, 0x4a12a, 0x7392c, 0x421ea, 0x43d29]),
        "LOW SHELF" => (
            44,
            [
                0x8322074bd0f,
                0x84a2084a108,
                0x84aa067b90e,
                0x84aa014a108,
                0xf3140e4bde8,
            ],
        ),
        "120" => (13, [0x9c6, 0x1829, 0x8c9, 0x909, 0x1de6]),
        "1000" => (18, [0x118c6, 0x32529, 0x12529, 0x12529, 0x398c6]),
        "FREQUENCY" => (
            43,
            [
                0x7b9e64bd275,
                0x425094a1a85,
                0x739c94b9682,
                0x4290b4a1282,
                0x425e733d272,
            ],
        ),
        _ => panic!("missing OLED fixture for {label}"),
    }
}

fn shows(nano: &Nano, label: &str, x: usize, y: usize, scale: usize, inverse: bool) -> bool {
    let (width, rows) = text_pixels(label);
    rows.into_iter().enumerate().all(|(row, pixels)| {
        (0..width).all(|column| {
            let px = x + column * scale;
            let py = y + row * scale;
            let actual = nano.frame()[128 * (py / 8) + px] >> (py % 8) & 1 != 0;
            let expected = pixels >> (width - 1 - column) & 1 != 0;
            actual == (expected != inverse)
        })
    })
}

fn require_text(nano: &Nano, label: &str, x: usize, y: usize, scale: usize, inverse: bool) {
    if !shows(nano, label, x, y, scale, inverse) {
        show_frame(nano);
        panic!("expected OLED label {label} at ({x}, {y})");
    }
}

fn chip(nano: &Nano, label: &str) {
    require_text(nano, label, 126 - text_pixels(label).0, 0, 1, true);
}

fn gain(nano: &Nano, label: &str) {
    require_text(nano, "GAIN / DB", 2, 0, 1, false);
    require_text(nano, label, 64 - text_pixels(label).0, 11, 2, true);
}

fn open_bass_reduction(nano: &mut Nano) -> Vec<i16> {
    use Event::{Back, Rotate, Select};

    gesture(nano, Back, "browse from Now Playing");
    for phase in ["Files", "Library", "Home"] {
        gesture(nano, Back, phase);
    }
    gesture(nano, Rotate(3), "highlight Settings on Home");
    gesture(nano, Select, "open Settings");
    gesture(nano, Rotate(7), "highlight Equalizer");
    require_text(nano, "SETTINGS", 2, 0, 1, false);
    require_text(nano, "EQ OFF", 24, 24, 1, false);
    gesture(nano, Rotate(1), "highlight Rebuild Library");
    require_text(nano, "SCAN SD CARD", 24, 24, 1, false);
    gesture(nano, Rotate(-1), "return to Equalizer");
    require_text(nano, "EQ OFF", 24, 24, 1, false);

    gesture(nano, Select, "open Equalizer");
    for _ in 0..40 {
        if shows(nano, "PRESETS", 2, 25, 1, true) {
            break;
        }
        live_step(nano, "first-entry hint");
    }
    require_text(nano, "PRESETS", 2, 25, 1, true);
    chip(nano, "OFF");
    gesture(nano, Select, "open preset sources");
    require_text(nano, "BUILT IN", 2, 9, 1, true);
    gesture(nano, Select, "open Built In");
    gesture(nano, Rotate(1), "highlight Bass Boost");
    gesture(nano, Rotate(1), "highlight Bass Reduction");
    assert_bypass(&capture(nano, "scroll presets"), "preset scroll");
    gesture(nano, Select, "request Bass Reduction");
    require_text(nano, "APPLY PROFILE?", 2, 0, 1, false);
    chip(nano, "OFF");
    assert_bypass(&capture(nano, "before confirmation"), "pending apply");
    gesture(nano, Rotate(1), "highlight Enable + Apply");
    require_text(nano, "ENABLE + APPLY", 2, 17, 1, true);
    gesture(nano, Select, "enable Bass Reduction");
    let wet = capture(nano, "apply Bass Reduction");
    assert_shelf(&wet, -4.0, "wet preset");
    gesture(nano, Back, "return to preset sources");
    gesture(nano, Back, "return to overview");
    require_text(nano, "BASS REDUCTION", 2, 0, 1, false);
    chip(nano, "ON");
    wet
}

#[test]
#[ignore = "requires the linked PEQ-enabled Virtual Nano player ELF"]
fn peq_listener_flow_during_playback() {
    use Event::{Back, Next, Previous, Rotate, Select};

    let image = player_image();
    let mut nano = boot(&image, EmmcImage::formatted());
    start(&mut nano);
    assert_bypass(&capture(&mut nano, "untouched WAV"), "EQ off");

    let wet = open_bass_reduction(&mut nano);

    gesture(&mut nano, Previous, "audition dry");
    assert_dry(
        &capture(&mut nano, "dry comparison"),
        &wet,
        "dry comparison",
    );
    chip(&nano, "DRY");
    gesture(&mut nano, Next, "restore wet");
    assert_shelf(
        &capture(&mut nano, "wet comparison"),
        -4.0,
        "wet comparison",
    );
    chip(&nano, "ON");

    gesture(&mut nano, Rotate(1), "highlight Edit");
    gesture(&mut nano, Select, "open bands");
    require_text(&nano, "EDIT BANDS", 2, 0, 1, false);
    gesture(&mut nano, Select, "inspect slot 01");
    gesture(&mut nano, Rotate(1), "highlight Gain");
    gesture(&mut nano, Select, "edit Gain");
    gain(&nano, "-4.0");
    // Saturate at the minimum so the test is independent of wheel acceleration.
    gesture(&mut nano, Rotate(-100), "lower gain to -12 dB");
    gain(&nano, "-12.0");
    let preview_db = if shows(&nano, "SET / HOLD UNDO", 2, 25, 1, false) {
        -12.0
    } else {
        require_text(&nano, "SET TO APPLY", 2, 25, 1, false);
        -4.0
    };
    assert_shelf(
        &capture(&mut nano, "preview Gain"),
        preview_db,
        "preview Gain",
    );
    gesture(&mut nano, Back, "undo field with a wheel hold");
    require_text(&nano, "GAIN", 2, 17, 1, true);
    assert_shelf(&capture(&mut nano, "undo Gain"), -4.0, "undo Gain");

    gesture(&mut nano, Select, "reopen Gain");
    gain(&nano, "-4.0");
    gesture(&mut nano, Rotate(-100), "lower gain again");
    gain(&nano, "-12.0");
    gesture(&mut nano, Select, "commit field to draft");
    assert_shelf(&capture(&mut nano, "commit Gain"), -12.0, "edited profile");
    gesture(&mut nano, Back, "return to bands");
    gesture(&mut nano, Back, "return to overview with Edit focused");

    gesture(&mut nano, Rotate(3), "highlight Save");
    require_text(&nano, "SAVE", 2, 25, 1, true);
    gesture(&mut nano, Select, "fork protected preset");
    require_text(&nano, "PRESET NAME", 2, 0, 1, false);
    gesture(&mut nano, Select, "save with the default user name");
    for _ in 0..48 {
        if shows(&nano, "USER 01", 2, 0, 1, false) {
            break;
        }
        live_step(&mut nano, "await storage acknowledgement");
    }
    require_text(&nano, "USER 01", 2, 0, 1, false);
    chip(&nano, "ON");
    let saved = capture(&mut nano, "saved Gain");
    assert_shelf(&saved, -12.0, "saved profile");

    gesture(&mut nano, Previous, "compare saved profile");
    assert_dry(
        &capture(&mut nano, "saved profile dry"),
        &saved,
        "saved profile dry",
    );
    gesture(&mut nano, Back, "leave EQ from a saved state");
    require_text(&nano, "SETTINGS", 2, 0, 1, false);
    require_text(&nano, "USER 01", 24, 24, 1, false);
    assert_shelf(
        &capture(&mut nano, "wet restored on exit"),
        -12.0,
        "exit compare",
    );

    let storage = nano.take_emmc().expect("retain saved virtual eMMC");
    let mut nano = boot(&image, storage);
    start(&mut nano);
    assert_shelf(&capture(&mut nano, "cold boot"), -12.0, "persisted profile");
}

const SLOT_LABELS: [&str; 10] = ["01", "02", "03", "04", "05", "06", "07", "08", "09", "10"];

fn require_band_row(nano: &Nano, slot: usize, y: usize, inverse: bool, first_gain: &str) {
    let (kind, hz, gain) = if slot == 0 {
        ("LOW SHELF", "120", first_gain)
    } else {
        ("PEAK", "1000", "OFF")
    };
    require_text(nano, SLOT_LABELS[slot], 2, y, 1, inverse);
    require_text(nano, kind, 20, y, 1, inverse);
    require_text(nano, hz, 71, y, 1, inverse);
    require_text(nano, gain, 125 - text_pixels(gain).0, y, 1, inverse);
}

fn require_selected_list_band(nano: &Nano, selected: usize, first_gain: &str) {
    require_text(nano, "EDIT BANDS", 2, 0, 1, false);
    let first = selected.saturating_sub(1).min(7);
    for (row, slot) in (first..first + 3).enumerate() {
        require_band_row(nano, slot, 9 + row * 8, slot == selected, first_gain);
    }
}

fn require_disabled_marker(nano: &Nano) {
    // A 1 kHz marker is centered at (72, 16) on the expanded 20 Hz–20 kHz plot.
    for (row, expected) in [0b11111, 0b10001, 0b10001, 0b10001, 0b11111]
        .into_iter()
        .enumerate()
    {
        let y = 14 + row;
        for col in 0..5 {
            let x = 70 + col;
            let pixel = nano.frame()[128 * (y / 8) + x] >> (y % 8) & 1;
            assert_eq!(
                pixel,
                expected >> (4 - col) & 1,
                "disabled marker pixel ({x}, {y})"
            );
        }
    }
}

fn open_list_slot_gain(nano: &mut Nano, slot: &str) {
    gesture(nano, Event::Select, "open inspector from list");
    require_text(nano, slot, 2, 0, 1, false);
    gesture(nano, Event::Rotate(1), "highlight Gain");
    require_text(nano, "GAIN", 2, 17, 1, true);
    gesture(nano, Event::Select, "open Gain");
}

#[test]
#[ignore = "requires the linked PEQ-enabled Virtual Nano player ELF"]
fn peq_listener_selects_all_bands_from_list_and_graph() {
    use Event::{Back, Rotate, Select};

    // Keep the track playing through the list and graph checks and all gain edits.
    let mut nano = boot_with_track_length(&player_image(), EmmcImage::formatted(), 120);
    start(&mut nano);
    open_bass_reduction(&mut nano);

    gesture(&mut nano, Rotate(1), "highlight Edit");
    gesture(&mut nano, Select, "open band list");
    let mut inspectors = [[0; 512]; SLOT_LABELS.len()];
    for (slot, inspector) in inspectors.iter_mut().enumerate() {
        if slot != 0 {
            gesture(&mut nano, Rotate(1), "advance one list slot");
        }
        require_selected_list_band(&nano, slot, "-4.0");
        gesture(&mut nano, Select, "open inspector from list");
        require_text(&nano, SLOT_LABELS[slot], 2, 0, 1, false);
        require_text(&nano, "FREQUENCY", 2, 9, 1, true);
        *inspector = *nano.frame();
        gesture(&mut nano, Back, "hold back to the same list slot");
        require_selected_list_band(&nano, slot, "-4.0");
    }

    gesture(&mut nano, Back, "return to overview");
    gesture(&mut nano, Rotate(2), "highlight Graph");
    require_text(&nano, "GRAPH", 2, 25, 1, true);
    gesture(&mut nano, Select, "open graph on the last list slot");

    // Slots 02–10 are all disabled at 1 kHz, so their hollow markers
    // share a column. Each detent must still select a different slot.
    for (slot, inspector) in inspectors.iter().enumerate().rev() {
        if slot != 9 {
            gesture(&mut nano, Rotate(-1), "retreat one graph slot");
        }
        require_text(&nano, "RESPONSE", 2, 0, 1, false);
        require_band_row(&nano, slot, 27, false, "-4.0");
        if slot != 0 {
            require_disabled_marker(&nano);
        }
        gesture(&mut nano, Select, "open inspector from graph");
        assert!(
            nano.frame() == inspector,
            "graph and list opened different inspectors for slot {}",
            SLOT_LABELS[slot]
        );
        gesture(&mut nano, Back, "hold back to the same graph slot");
        require_text(&nano, "RESPONSE", 2, 0, 1, false);
        require_band_row(&nano, slot, 27, false, "-4.0");
    }

    gesture(&mut nano, Select, "inspect slot 01 from graph");
    gesture(&mut nano, Rotate(1), "highlight Gain");
    gesture(&mut nano, Select, "edit Gain from graph");
    gain(&nano, "-4.0");
    gesture(&mut nano, Rotate(-100), "lower gain to -12 dB");
    gain(&nano, "-12.0");
    gesture(&mut nano, Back, "undo Gain with a wheel hold");
    require_text(&nano, "01", 2, 0, 1, false);
    require_text(&nano, "GAIN", 2, 17, 1, true);
    gesture(&mut nano, Select, "reopen Gain after undo");
    gain(&nano, "-4.0");
    gesture(&mut nano, Rotate(-100), "lower gain again");
    gesture(&mut nano, Select, "commit Gain from graph");
    gesture(&mut nano, Back, "return to graph on slot 01");
    require_text(&nano, "RESPONSE", 2, 0, 1, false);
    require_band_row(&nano, 0, 27, false, "-12.0");
    gesture(&mut nano, Back, "return to overview");
    gesture(&mut nano, Rotate(-2), "highlight Edit");
    gesture(&mut nano, Select, "reopen list after graph edit");
    require_selected_list_band(&nano, 0, "-12.0");

    // Give each disabled band a distinct draft gain.
    let edited_gains = [
        "-0.1", "-0.2", "-0.3", "-0.4", "-0.5", "-0.6", "-0.7", "-0.8", "-0.9",
    ];
    let edits = SLOT_LABELS[1..].iter().zip(edited_gains).enumerate();
    for (index, (slot, edited)) in edits.clone() {
        gesture(&mut nano, Rotate(1), "advance to the next band to edit");
        open_list_slot_gain(&mut nano, slot);
        gain(&nano, "+0.0");
        for _ in 0..=index {
            // Allow 275 ms at 48 MHz so wheel acceleration stays at 0.1 dB per detent.
            let next_detent = nano.cycles() + 13_200_000;
            nano.input(Rotate(-1));
            while nano.cycles() < next_detent {
                live_step(&mut nano, "lower Gain by one tenth");
            }
        }
        gain(&nano, edited);
        gesture(&mut nano, Select, "commit Gain");
        gesture(&mut nano, Back, "return to the band list");
        require_selected_list_band(&nano, index + 1, "-12.0");
    }

    // Reopen after all edits so a shared or overwritten draft gain cannot pass.
    for (index, (slot, edited)) in edits.rev() {
        if index + 1 != edited_gains.len() {
            gesture(&mut nano, Rotate(-1), "retreat to the previous edited band");
        }
        open_list_slot_gain(&mut nano, slot);
        gain(&nano, edited);
        gesture(&mut nano, Select, "close Gain without changing it");
        gesture(&mut nano, Back, "return to the band list");
    }
}

#[test]
#[ignore = "requires the linked PLY1 player"]
fn playback_screen_replacement() {
    use Event::{Back, Rotate, Select};
    let image = player_image();
    let mut nano = boot(&image, EmmcImage::formatted());
    nano.device_enumerate().unwrap();
    start(&mut nano);
    assert_bypass(&capture(&mut nano, "start"), "start");
    for phase in ["browse", "Files", "Library", "Home"] {
        gesture(&mut nano, Back, phase);
    }
    gesture(&mut nano, Rotate(3), "Settings");
    for (i, (event, id)) in [(Select, 1), (Rotate(7), 1), (Select, 2), (Back, 1)]
        .into_iter()
        .enumerate()
    {
        gesture(&mut nano, event, "swap");
        assert_bypass(&capture(&mut nano, "overlay"), "overlay");
        let mut request = [0; 64];
        request[..4].copy_from_slice(&[1, 0x26, i as u8 + 1, 0]);
        let reply = nano.device_exchange(&request).unwrap();
        assert_eq!(&reply[4..8], b"OVL1");
        let report: [u32; 6] = core::array::from_fn(|j| {
            u32::from_le_bytes(reply[8 + 4 * j..12 + 4 * j].try_into().unwrap())
        });
        eprintln!(
            "{event:?} {report:?} {:?}",
            nano.stack_watermarks().unwrap()
        );
        assert_eq!((report[0], report[4], report[5]), (id, 1, 0));
        if id == 1 {
            require_text(&nano, "SETTINGS", 2, 0, 1, false);
        }
        nano.drain();
    }
}

#[test]
#[ignore = "requires a linked player with PLY1 screens"]
fn wheel_change_during_playback() {
    use Event::{Back, Rotate, Select};
    let mut nano = boot(&player_image(), EmmcImage::formatted());
    start(&mut nano);
    for event in [Back, Back, Back, Back, Rotate(3), Select, Rotate(6)] {
        gesture(&mut nano, event, "highlight Display");
    }
    assert_bypass(&capture(&mut nano, "before wheel change"), "before");
    require_text(&nano, "SETTINGS", 2, 0, 1, false);
    let settings = opendac::device_protocol::framebuffer(nano.frame());
    for event in [Select, Select, Rotate(-1), Select, Back] {
        gesture(&mut nano, event, "switch to wheel left");
    }
    assert_bypass(&capture(&mut nano, "after wheel change"), "after");
    let mut turned = opendac::device_protocol::framebuffer(nano.frame());
    turned.rotate_180();
    assert_eq!(turned, settings);
    for event in [Back, Select] {
        gesture(&mut nano, event, "reopen Settings");
    }
    assert_bypass(&capture(&mut nano, "reopened Settings"), "reopened");
    let mut reopened = opendac::device_protocol::framebuffer(nano.frame());
    reopened.rotate_180();
    assert_eq!(reopened, settings);
}
