//! Linked Virtual Nano endurance checks. Set NANO_RX to the release player ELF.
//! A paired ELF requires the simulator's paired-image loader.
//!
//! CARGO_BUILD_JOBS=1 cargo test --release -p opendac-sim --test peq_matrix -- --ignored --test-threads=1
//! For the matching EQ-off runs, set NANO_PEQ_OFF_MATRIX=1 and pass
//! `linked_peq_off_baseline --ignored --exact --nocapture` after `--`.

use opendac::{
    device_protocol::{Command, Reply},
    peq::{
        Band, Kind, Profile,
        dsp::{Engine, Prepared},
    },
    ui::Event,
};
use opendac_sim::nano::{EmmcImage, Nano};
use opendac_xtask::metrics::{MIN_STACK_FREE_BYTES, MSP_BYTES, PSP_BYTES};

#[path = "common/pcm_fixtures.rs"]
mod pcm_fixtures;
use pcm_fixtures::{mp3_reference, wav_fixture};

const RATE_96: u32 = 96_000;
const PREAMP: i16 = -60;
const BANDS: [u16; 10] = [40, 90, 180, 310, 550, 900, 1800, 3600, 7200, 14_000];

fn profile() -> Profile {
    Profile {
        preamp: PREAMP,
        bands: std::array::from_fn(|index| Band {
            enabled: true,
            kind: if index == 0 {
                Kind::LowShelf
            } else {
                Kind::Peak
            },
            hz: BANDS[index],
            gain: -45,
            q: 100,
        }),
    }
}

fn preset_text() -> Vec<u8> {
    use std::fmt::Write;
    let mut text = String::from("Preamp: -6.0 dB\n");
    for (index, band) in profile().bands.iter().enumerate() {
        let kind = if index == 0 { "LSC" } else { "PK" };
        writeln!(
            text,
            "Filter {}: ON {kind} Fc {} Hz Gain -4.5 dB Q 1.0",
            index + 1,
            band.hz,
        )
        .unwrap();
    }
    text.into_bytes()
}

struct Player {
    nano: Nano,
    seq: u16,
}

impl Player {
    fn boot(elf: &[u8], disk: EmmcImage, media: Vec<(String, Vec<u8>)>) -> Self {
        let mut nano = Nano::load(elf).expect("load linked PEQ player ELF");
        nano.attach_emmc(disk);
        nano.mount(media).unwrap();
        nano.enable_stack_measurement();
        let mut player = Self { nano, seq: 0 };
        player.settle(20);
        player.nano.device_enumerate().unwrap();
        player
    }

    fn next_seq(&mut self) -> u16 {
        self.seq += 1;
        self.seq
    }

    fn settle(&mut self, slices: usize) {
        for _ in 0..slices {
            self.nano.run(1_000_000).unwrap();
            self.nano.drain_wire();
            self.nano.drain_host();
        }
    }

    fn input(&mut self, event: Event) {
        let seq = self.next_seq();
        assert_eq!(
            self.nano
                .device_command(seq, Command::Input(event))
                .unwrap(),
            Reply::Ack,
            "{event:?}",
        );
    }

    fn gesture(&mut self, event: Event, slices: usize) {
        self.input(event);
        self.settle(slices);
    }

    fn select_first_track(&mut self) {
        for _ in 0..3 {
            // Home > Player > Files > SD Card
            self.gesture(Event::Select, 3);
        }
    }

    fn report<const N: usize>(&mut self, opcode: u8, fourcc: &[u8; 4], page: u8) -> [u32; N] {
        let [lo, hi] = self.next_seq().to_le_bytes();
        let mut request = [0; 64];
        request[..5].copy_from_slice(&[1, opcode, lo, hi, page]);
        let reply = self.nano.device_exchange(&request).unwrap();
        assert_eq!(&reply[..4], &[1, opcode | 0x80, lo, hi]);
        assert_eq!(&reply[4..8], fourcc);
        assert!(reply[8 + N * 4..].iter().all(|&byte| byte == 0));
        std::array::from_fn(|i| {
            u32::from_le_bytes(reply[8 + i * 4..12 + i * 4].try_into().unwrap())
        })
    }

    fn status(&mut self) -> [u32; 14] {
        let seq = self.next_seq();
        self.nano.device_ntv1(seq).unwrap()
    }

    fn assert_stack(&mut self) {
        let probe = self.nano.playback_probe();
        assert!(probe.stack_floors_intact && probe.psp_selected, "{probe:?}");
        let stacks = self.report::<14>(0x11, b"SD01", 1);
        let model = self.nano.stack_watermarks().unwrap();
        match stacks[9].to_le_bytes() {
            marker if marker == *b"CAL1" => {
                const CAL_STACK_BYTES: u32 = 8192;
                let peak = stacks[10];
                assert!((1..=CAL_STACK_BYTES - MIN_STACK_FREE_BYTES).contains(&peak));
                eprintln!("CAL stack {peak}/{CAL_STACK_BYTES} B");
            }
            [0, 0, 0, 0] => eprintln!("CAL stack watermark unavailable"),
            marker => panic!("unexpected SD01 stack marker {marker:?}"),
        }
        for (name, capacity, guest_peak, model_peak) in [
            ("MSP", MSP_BYTES, stacks[12], model.msp_peak_bytes),
            ("PSP", PSP_BYTES, stacks[13], model.psp_peak_bytes),
        ] {
            eprintln!(
                "{name}: firmware {guest_peak} B, model {model_peak} B, capacity {capacity} B"
            );
            for peak in [guest_peak, model_peak] {
                assert!(
                    (1..=capacity - MIN_STACK_FREE_BYTES).contains(&peak),
                    "{name}: {peak}/{capacity} B"
                );
            }
        }
    }
}

fn panel(frame: &[u8; 512]) -> String {
    (0..32)
        .map(|y| {
            (0..128)
                .map(|x| {
                    if frame[128 * (y / 8) + x] >> (y % 8) & 1 != 0 {
                        '#'
                    } else {
                        ' '
                    }
                })
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn firmware() -> Vec<u8> {
    let path = opendac_xtask::player::test_image();
    std::fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

fn seed(elf: &[u8]) -> EmmcImage {
    use Event::{Back, Rotate, Select};

    let text = preset_text();
    assert_eq!(
        opendac::peq::import::parse("MATRIX.txt", &text, 48_000),
        Ok(opendac::peq::import::Import::Ready(profile())),
    );
    let mut player = Player::boot(
        elf,
        EmmcImage::formatted(),
        vec![("EQ/MATRIX.txt".into(), text)],
    );
    player.gesture(Rotate(3), 3); // Settings on Home
    player.gesture(Select, 3);
    player.gesture(Rotate(7), 3); // Equalizer
    player.gesture(Select, 76); // Overview and first-entry hint
    player.gesture(Select, 3); // Preset sources
    player.gesture(Rotate(1), 3); // Imported
    player.gesture(Select, 16); // Rescan is row zero
    player.gesture(Rotate(1), 3); // MATRIX
    player.gesture(Select, 16); // Read and validate the source file
    player.gesture(Rotate(1), 3); // Enable + Apply
    player.gesture(Select, 120); // Complete ten-band coefficient design before leaving
    player.gesture(Back, 3); // Sources
    player.gesture(Back, 3); // Overview with Presets selected
    player.gesture(Rotate(4), 3); // Save
    player.gesture(Select, 3); // Fork import to a user preset
    player.input(Select); // Confirm the default name and commit
    // Match the same "USER 01" OLED title used by the listener test.
    let user_title = [0x93bdc062, 0x94212096, 0x9339c092, 0x90a14092, 0x673d2067];
    for _ in 0..64 {
        player.settle(1);
        let saved = user_title.into_iter().enumerate().all(|(y, row)| {
            (0..32).all(|column| {
                let x = 2 + column;
                let bit = player.nano.frame()[x] >> y & 1;
                u32::from(bit) == (row >> (31 - column)) & 1
            })
        });
        if saved {
            // The next boot has no MATRIX.txt, only the saved Internal store.
            return player.nano.take_emmc().unwrap();
        }
    }
    panic!("user preset was not saved:\n{}", panel(player.nano.frame()))
}

struct Track {
    fixture: &'static str,
    name: &'static str,
    bytes: Vec<u8>,
    rate: u32,
    dry: Vec<[i32; 2]>,
}

impl Track {
    fn frames(&self) -> u32 {
        self.dry.len() as u32
    }

    fn wet_reference(&self) -> Vec<[i32; 2]> {
        let prepared = Prepared::new(&profile(), self.rate).unwrap();
        let mut dsp = Engine::new();
        dsp.reset(&prepared);
        let mut pcm = self.dry.clone();
        dsp.process(&mut pcm);
        pcm
    }
}

fn stereo(words: impl IntoIterator<Item = i32>) -> Vec<[i32; 2]> {
    words
        .into_iter()
        .collect::<Vec<_>>()
        .chunks_exact(2)
        .map(|pair| [pair[0], pair[1]])
        .collect()
}

fn crc(bytes: &[u8], polynomial: u16, high_bit: u16) -> u16 {
    bytes.iter().fold(0, |crc, &byte| {
        (0..8).fold(crc ^ (u16::from(byte) * (high_bit >> 7)), |crc, _| {
            (crc << 1) ^ if crc & high_bit == 0 { 0 } else { polynomial }
        })
    })
}

// Synthetic stereo constant-subframe stream, using the framing from
// board/tests/native_pipeline.rs. Vary the sign and amplitude each block
// and keep nonzero low bits at both precisions.
fn flac(rate: u32, bits: u8) -> Track {
    flac_with_block_size(rate, bits, 512)
}

fn flac_with_block_size(rate: u32, bits: u8, frames: u16) -> Track {
    const BLOCKS: u8 = 120;
    let size_code = match frames {
        512 => 0x90,
        2048 => 0xb0,
        _ => unreachable!(),
    };
    let rate_code = match rate {
        44_100 => 9,
        48_000 => 10,
        88_200 => 1,
        96_000 => 11,
        _ => unreachable!(),
    };
    let mut bytes = Vec::from(*b"fLaC\x80\0\0\x22");
    bytes.extend(frames.to_be_bytes()); // Minimum block size.
    bytes.extend(frames.to_be_bytes()); // Maximum block size.
    bytes.extend([0; 6]); // Frame sizes are unspecified.
    let stream_info = (u64::from(rate) << 44)
        | (1 << 41)
        | (u64::from(bits - 1) << 36)
        | (u64::from(BLOCKS) * u64::from(frames));
    bytes.extend(stream_info.to_be_bytes());
    bytes.extend([0; 16]);
    let mut dry = Vec::new();
    for index in 0..BLOCKS {
        let depth_code = if bits == 16 { 8 } else { 12 };
        let mut frame = vec![0xff, 0xf8, size_code | rate_code, 0x10 | depth_code, index];
        frame.push(crc(&frame, 7, 128) as u8);
        let mut samples = [0; 2];
        for (channel, word) in samples.iter_mut().enumerate() {
            let i = i32::from(index);
            let mut sample = [5003 - 27 * i, 3107 + 13 * i][channel];
            if (usize::from(index) + channel).is_multiple_of(2) {
                sample = -sample;
            }
            if bits == 24 {
                sample = sample * 256 + 19;
            }
            frame.push(0);
            frame.extend(&sample.to_be_bytes()[4 - usize::from(bits / 8)..]);
            *word = sample << (32 - bits);
        }
        frame.extend(crc(&frame, 0x8005, 0x8000).to_be_bytes());
        bytes.extend(frame);
        dry.extend(std::iter::repeat_n(samples, usize::from(frames)));
    }
    Track {
        fixture: if bits == 16 {
            "FLAC PCM16"
        } else {
            "FLAC PCM24"
        },
        name: "01.FLAC",
        bytes,
        rate,
        dry,
    }
}

fn streaming_flac_96() -> Track {
    let words = include_bytes!("../src/nano/testdata/restart-96000-24.s32le")
        .chunks_exact(4)
        .map(|word| i32::from_le_bytes(word.try_into().unwrap()));
    Track {
        fixture: "streaming FLAC PCM24",
        name: "01.FLAC",
        bytes: include_bytes!("../src/nano/testdata/restart-96000-24.flac").to_vec(),
        rate: RATE_96,
        dry: stereo(words),
    }
}

fn wav() -> Track {
    let rate = 48_000;
    let (bytes, words) = wav_fixture(48_017, rate);
    Track {
        fixture: "WAV PCM16",
        name: "01.WAV",
        bytes,
        rate,
        dry: stereo(words.into_iter().map(|word| word as i32)),
    }
}

fn mp3(native: bool) -> Track {
    let (bytes, fixture, channels, encoded_rate, rate) = if native {
        (
            include_bytes!("../../board/tests/fixtures/mp3-pulse.mp3").as_slice(),
            "mp3-pulse",
            2,
            44_100,
            44_100,
        )
    } else {
        (
            include_bytes!("../src/nano/testdata/mp3-32000.mp3").as_slice(),
            "mp3-32000",
            1,
            32_000,
            48_000,
        )
    };
    Track {
        fixture,
        name: "02.MP3",
        bytes: bytes.to_vec(),
        rate,
        dry: stereo(
            mp3_reference(fixture, channels, encoded_rate)
                .into_iter()
                .map(|sample| i32::from(sample) << 16),
        ),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EqMode {
    Wet,
    Off,
}

impl EqMode {
    fn retired_flags(self) -> u32 {
        match self {
            Self::Wet => (10 << 16) | 1,
            Self::Off => 0,
        }
    }
}

fn assert_peq(track: &Track, mode: EqMode, peq: [u32; 14], prf: [u32; 4]) {
    eprintln!(
        "{mode:?} {} at {} Hz: PEQ1 {peq:?}, PRF1 {prf:?}",
        track.fixture, track.rate
    );
    assert_eq!(peq[0], track.rate);
    assert!(
        peq[3] != 0 && peq[1] == peq[2] && peq[2] == peq[3],
        "{peq:?}"
    );
    assert_eq!(peq[4] & 0x000f_ffff, mode.retired_flags(), "{peq:?}");
    assert!(peq[5] > 0 && peq[6] >= peq[5] && peq[7] > 0, "{peq:?}");
    assert_eq!(&peq[11..13], &[0, 0], "{peq:?}");
    assert_eq!((peq[13] >> 16) & 0xff, 0, "{peq:?}");

    assert!((1..87_382).contains(&prf[0]), "{prf:?}");
    assert!((1..349_526).contains(&prf[1]), "{prf:?}");
    assert!(
        prf[2] <= (8192 * 1_000_000u64 / u64::from(track.rate)) as u32,
        "{prf:?}"
    );
    assert_eq!(prf[3], 0, "{prf:?}");
}

fn rms_difference(a: &[[i32; 2]], b: &[[i32; 2]]) -> f64 {
    assert_eq!(a.len(), b.len());
    let sum: f64 = a
        .iter()
        .zip(b)
        .flat_map(|(a, b)| [0, 1].map(|ch| (f64::from(a[ch]) - f64::from(b[ch])).powi(2)))
        .sum();
    (sum / (a.len() * 2) as f64).sqrt()
}

fn check_wire<'a>(wire: &'a [u32], track: &Track, mode: EqMode) -> &'a [u32] {
    let start = wire
        .iter()
        .position(|&word| word != 0)
        .expect("source never reached I²S")
        & !1;
    let end = start + track.dry.len() * 2;
    assert!(wire.len() >= end, "{}: short wire capture", track.name);
    let pcm = stereo(wire[start..end].iter().map(|&word| word as i32));
    if mode == EqMode::Off {
        check_dry_pcm(track, &pcm);
        return &wire[end..];
    }
    let wet = track.wet_reference();
    // Skip the ramp and initial coefficient preparation. Compare a long
    // steady section before the EOF drain, where the filter is DMA-retired.
    let steady = pcm.len() * 2 / 3..pcm.len() - 256;
    let expected_change = rms_difference(&wet[steady.clone()], &track.dry[steady.clone()]);
    let observed_error = rms_difference(&pcm[steady.clone()], &wet[steady]);
    assert!(
        expected_change > 1_000_000.0,
        "{}: weak PCM witness",
        track.name
    );
    assert!(
        observed_error < expected_change * 0.05,
        "{} at {} Hz: wet-reference RMS error {observed_error}, expected change from source {expected_change}",
        track.name,
        track.rate,
    );
    &wire[end..]
}

fn check_dry_pcm(track: &Track, pcm: &[[i32; 2]]) {
    assert_ne!(track.dry[0], [0, 0], "{}: ambiguous start", track.fixture);
    // The linked fixed-point MP3 decoder can round differently from FFmpeg.
    // Keep the independent per-slot FFmpeg bound and pin the exact EQ-off
    // I²S words for the native and resampled decoder fixtures.
    let mp3_checksum = match track.fixture {
        "mp3-pulse" => Some(0x2803_3485_5fcc_52a4),
        "mp3-32000" => Some(0xee52_74b7_8e62_f421),
        _ => None,
    };
    for (slot, (&actual, &expected)) in pcm
        .iter()
        .flatten()
        .zip(track.dry.iter().flatten())
        .enumerate()
    {
        if mp3_checksum.is_some() {
            assert_eq!(actual & 0xffff, 0, "{}: slot {slot}", track.fixture);
            assert!(
                ((actual >> 16) - (expected >> 16)).abs() <= 3,
                "{}: slot {slot}, {actual} vs {expected}",
                track.fixture
            );
        } else {
            assert_eq!(
                actual, expected,
                "{} at {} Hz: slot {slot}",
                track.fixture, track.rate
            );
        }
    }
    if let Some(expected) = mp3_checksum {
        let checksum = pcm
            .iter()
            .flatten()
            .flat_map(|word| word.to_le_bytes())
            .fold(0xcbf29ce484222325u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
            });
        assert_eq!(checksum, expected, "{}: MP3 wire checksum", track.fixture);
    }
}

fn run_tracks(
    elf: &[u8],
    disk: EmmcImage,
    tracks: &[Track],
    stress: bool,
    mode: EqMode,
) -> EmmcImage {
    let mut media: Vec<_> = tracks
        .iter()
        .map(|track| (track.name.into(), track.bytes.clone()))
        .collect();
    if stress {
        // Enough eligible files that SD discovery can overlap track input.
        // The restored user preset is independent of these import candidates.
        let mut preset = preset_text();
        while preset.len() < 1700 {
            preset.extend(b"# Additional synthetic discovery metadata\n");
        }
        media.extend((0..128).map(|i| (format!("EQ/SCAN{i:03}.txt"), preset.clone())));
    }
    let mut player = Player::boot(elf, disk, media);
    player.select_first_track();
    let before_play = *player.nano.frame();
    let idle = player.nano.playback_probe();
    let mut wire = Vec::new();
    let mut live = vec![None; tracks.len()];
    let mut status = [0; 14];
    let mut active_sd_reads = None;
    player.input(Event::Play);
    // One slice is about 21 ms of modeled time. Bound the entire session,
    // including startup, the two-rate transition and shutdown.
    for _ in 0..160 {
        player.nano.run(1_000_000).unwrap();
        status = player.status();
        assert_eq!(
            (status[4], status[6], status[9]),
            (0, 0, 0),
            "NTV1 {status:?}"
        );
        if stress && status[0] == 2 && status[1] == tracks[0].rate {
            let reads = player.nano.sd_reads();
            let (_, last) = active_sd_reads.get_or_insert((reads, reads));
            if status[2] < tracks[0].frames() * 3 / 4 {
                *last = reads;
            }
        }
        if tracks.len() > 1 && status[0] == 2 {
            let index = tracks
                .iter()
                .position(|track| track.rate == status[1])
                .unwrap();
            if live[index].is_none() {
                let peq = player.report::<14>(0x25, b"PEQ1", 0);
                if peq[0] == tracks[index].rate
                    && peq[4] & 0x000f_ffff == mode.retired_flags()
                    && (mode == EqMode::Wet
                        || (peq[3] != 0 && peq[1] == peq[3] && peq[2] == peq[3]))
                {
                    let prf = player.report::<4>(0x21, b"PRF1", 0);
                    live[index] = Some((peq, prf));
                }
            }
        }
        wire.extend(player.nano.drain_wire());
        player.nano.drain_host();
        if status[0] == 4 && status[1] == tracks.last().unwrap().rate {
            break;
        }
    }
    let last = tracks.last().unwrap();
    assert_eq!(
        &status[..5],
        &[4, last.rate, last.frames(), last.frames(), 0],
        "playback did not retire as expected. NTV1 {status:?}\nBefore Play:\n{}\nFinal:\n{}",
        panel(&before_play),
        panel(player.nano.frame()),
    );
    if stress {
        let (first, last) = active_sd_reads.unwrap_or_else(|| {
            panic!(
                "missing active SD playback interval. Before Play:\n{}",
                panel(&before_play)
            )
        });
        let reads = last - first;
        assert!(
            reads >= 64,
            "only {reads} SD sectors read during 96 kHz playback"
        );
        eprintln!("96 kHz active SD playback: {reads} sectors read before the rate transition");
    }
    assert_eq!(
        (status[6], status[9], status[12]),
        (0, 0, 0),
        "NTV1 {status:?}"
    );

    let peq = player.report::<14>(0x25, b"PEQ1", 0);
    let prf = player.report::<4>(0x21, b"PRF1", 0);
    assert_peq(last, mode, peq, prf);
    if tracks.len() > 1 {
        for (track, sample) in tracks.iter().zip(live) {
            let (peq, prf) =
                sample.expect("missing live DMA-retired PEQ report across rate change");
            assert_peq(track, mode, peq, prf);
        }
    }
    let probe = player.nano.playback_probe();
    assert_eq!(probe.dma_starts - idle.dma_starts, tracks.len() as u64);
    assert!(
        !probe.tx && probe.dma_channels == 0 && probe.fifo_empty && probe.cal_idle,
        "{probe:?}"
    );
    assert!(!player.nano.codec_unmuted());

    let mut tail = wire.as_slice();
    for track in tracks {
        tail = check_wire(tail, track, mode);
    }
    assert!(
        tail.len() >= 960 && tail.iter().all(|&word| word == 0),
        "missing clean EOF wire tail"
    );
    player.assert_stack();
    player.nano.take_emmc().unwrap()
}

fn replace_playback_screens(
    player: &mut Player,
    track: &Track,
    directory: &[u8; opendac::playback_store::DIRECTORY],
    mut position: u32,
) {
    use Event::{Back, Rotate, Select};
    use opendac::playback_store::Screen;

    assert_eq!(player.report::<6>(0x26, b"OVL1", 0), [0; 6]);
    let starts = player.nano.playback_probe().dma_starts;
    // Logical Select opens the browser from Now Playing. The Nano wheel
    // hold maps to this action on that screen.
    for event in [Select, Back, Back, Back, Rotate(3)] {
        player.input(event);
        player.nano.run(3_000_000).unwrap();
    }
    let mut previous = [0; 6];
    for (event, screen) in [
        (Select, Screen::Settings),
        (Rotate(7), Screen::Settings),
        (Select, Screen::Eq),
        (Back, Screen::Settings),
    ] {
        let arms = player.nano.playback_probe().dma_arms;
        player.input(event);
        player.nano.run(3_000_000).unwrap();
        let overlay = player.report::<6>(0x26, b"OVL1", 0);
        let peq = player.report::<14>(0x25, b"PEQ1", 0);
        let prf = player.report::<4>(0x21, b"PRF1", 0);
        let active = player.status();
        eprintln!("{event:?} {screen:?}: OVL1 {overlay:?}, NTV1 {active:?}");
        let [id, len, crc, ticks, ready, error] = overlay;
        assert_eq!(
            (id, len as usize, crc, ready, error),
            (
                screen as u32,
                screen.length(directory),
                screen.checksum(directory),
                1,
                0
            ),
            "{event:?} {screen:?}\n{}",
            panel(player.nano.frame()),
        );
        assert!(ticks > 0, "{overlay:?}");
        if event == Rotate(7) {
            assert_eq!(overlay, previous, "wheel movement reloaded Settings");
        }
        previous = overlay;
        assert_eq!(
            (active[0], active[1], active[3]),
            (2, RATE_96, track.frames()),
            "{active:?}"
        );
        assert_eq!((active[4], active[6], active[9]), (0, 0, 0), "{active:?}");
        assert!(active[2] > position && active[2] < active[3], "{active:?}");
        position = active[2];

        assert_peq(track, EqMode::Wet, peq, prf);
        let probe = player.nano.playback_probe();
        assert!(probe.tx && probe.stack_floors_intact, "{probe:?}");
        assert!(probe.dma_arms > arms, "{probe:?}");
        assert_eq!(probe.dma_starts, starts, "{probe:?}");
    }
}

fn run_screen_album(
    elf: &[u8],
    disk: EmmcImage,
    tracks: &[Track; 2],
    directory: Option<&[u8; opendac::playback_store::DIRECTORY]>,
) -> (EmmcImage, Vec<u32>) {
    let media = tracks
        .iter()
        .map(|track| (track.name.into(), track.bytes.clone()))
        .collect();
    let mut player = Player::boot(elf, disk, media);
    player.select_first_track();
    let idle = player.nano.playback_probe();
    let mut wire = Vec::new();
    // Capture from the first audible sample through retirement, including
    // time spent servicing USB reports and all navigation events.
    player.input(Event::Play);
    let mut wet = false;
    let mut status = [0; 14];
    for _ in 0..200 {
        player.nano.run(1_000_000).unwrap();
        status = player.status();
        assert_eq!((status[4], status[6], status[9]), (0, 0, 0), "{status:?}");
        if !wet && status[0] == 2 && status[3] == tracks[0].frames() {
            let peq = player.report::<14>(0x25, b"PEQ1", 0);
            if peq[3] != 0
                && peq[1] == peq[3]
                && peq[2] == peq[3]
                && peq[4] & 0x000f_ffff == EqMode::Wet.retired_flags()
            {
                wet = true;
                let prf = player.report::<4>(0x21, b"PRF1", 0);
                assert_peq(&tracks[0], EqMode::Wet, peq, prf);
                if let Some(directory) = directory {
                    replace_playback_screens(&mut player, &tracks[0], directory, status[2]);
                }
            }
        }
        wire.extend(player.nano.drain_wire());
        player.nano.drain_host();
        if status[0] == 4 && status[3] == tracks[1].frames() {
            break;
        }
    }
    assert!(
        wet,
        "96 kHz track never retired a wet PEQ block: {status:?}"
    );
    assert_eq!(
        &status[..5],
        &[4, RATE_96, tracks[1].frames(), tracks[1].frames(), 0],
        "{status:?}",
    );
    assert_eq!((status[6], status[9], status[12]), (0, 0, 0), "{status:?}");
    let peq = player.report::<14>(0x25, b"PEQ1", 0);
    let prf = player.report::<4>(0x21, b"PRF1", 0);
    assert_peq(&tracks[1], EqMode::Wet, peq, prf);

    let probe = player.nano.playback_probe();
    assert_eq!(probe.dma_starts - idle.dma_starts, 1, "{probe:?}");
    assert!(
        !probe.tx && probe.dma_channels == 0 && probe.fifo_empty && probe.cal_idle,
        "{probe:?}",
    );

    let start = wire.iter().position(|&word| word != 0).unwrap() & !1;
    let end = start
        + tracks
            .iter()
            .map(|track| track.dry.len() * 2)
            .sum::<usize>();
    assert!(wire.len() >= end, "short album wire capture");
    let mut offset = start;
    for track in tracks {
        let next = offset + track.dry.len() * 2;
        // Pass only this track's exact span so check_wire cannot skip an
        // inserted gap at the same-rate boundary.
        assert!(check_wire(&wire[offset..next], track, EqMode::Wet).is_empty());
        offset = next;
    }
    assert!(
        wire[end..].len() >= 960 && wire[end..].iter().all(|&word| word == 0),
        "missing clean EOF wire tail",
    );
    player.assert_stack();
    (player.nano.take_emmc().unwrap(), wire[start..end].to_vec())
}

#[test]
#[ignore = "requires the linked PLY1 and PEQ-enabled player ELF"]
fn linked_peq_96khz_playback_screen_replacement() {
    use opendac::playback_store;
    use opendac_xtask::nano::{PLAYER_PROFILE, elf_rx};

    let elf = firmware();
    // elf_rx validates the file-backed store against its resident directory.
    let rx = elf_rx(&elf, PLAYER_PROFILE).unwrap();
    let start = rx
        .windows(playback_store::MAGIC.len())
        .position(|bytes| bytes == playback_store::MAGIC)
        .expect("missing sealed playback screen directory");
    let directory = rx[start..start + playback_store::DIRECTORY]
        .try_into()
        .unwrap();

    let long = flac_with_block_size(RATE_96, 24, 2048);
    let mut next = streaming_flac_96();
    next.name = "02.FLAC";
    let tracks = [long, next];
    let (disk, control) = run_screen_album(&elf, seed(&elf), &tracks, None);
    let (_, swapped) = run_screen_album(&elf, disk, &tracks, Some(directory));
    assert_eq!(swapped.len(), control.len());
    for (slot, (actual, expected)) in swapped.into_iter().zip(control).enumerate() {
        assert_eq!(actual, expected, "96 kHz wet I²S slot {slot}");
    }
}

fn run_stress_matrix(elf: &[u8], disk: EmmcImage, mode: EqMode) {
    let disk = run_tracks(elf, disk, &[streaming_flac_96(), mp3(true)], true, mode);
    run_tracks(elf, disk, &[flac(RATE_96, 16)], false, mode);
}

fn run_format_matrix(elf: &[u8], mut disk: EmmcImage, mode: EqMode) {
    for rate in [44_100, 48_000, 88_200] {
        for bits in [16, 24] {
            disk = run_tracks(elf, disk, &[flac(rate, bits)], false, mode);
        }
    }
    disk = run_tracks(elf, disk, &[wav()], false, mode);
    run_tracks(elf, disk, &[mp3(false)], false, mode);
}

#[test]
#[ignore = "requires the linked PEQ-enabled release player ELF"]
fn linked_peq_96khz_endurance_and_rate_transition() {
    let elf = firmware();
    run_stress_matrix(&elf, seed(&elf), EqMode::Wet);
}

#[test]
#[ignore = "requires the linked PEQ-enabled release player ELF"]
fn linked_peq_other_flac_rates_and_pcm_formats() {
    let elf = firmware();
    run_format_matrix(&elf, seed(&elf), EqMode::Wet);
}

#[test]
#[ignore = "requires NANO_PEQ_OFF_MATRIX=1 and the linked release player ELF"]
fn linked_peq_off_baseline() {
    if std::env::var_os("NANO_PEQ_OFF_MATRIX").as_deref() != Some(std::ffi::OsStr::new("1")) {
        eprintln!("Set NANO_PEQ_OFF_MATRIX=1 to run the EQ-off baseline");
        return;
    }
    let elf = firmware();
    // Fresh preferences start with EQ disabled. The same media, stress
    // candidates, playback controls and capture paths are used in both modes.
    run_stress_matrix(&elf, EmmcImage::formatted(), EqMode::Off);
    run_format_matrix(&elf, EmmcImage::formatted(), EqMode::Off);
}
