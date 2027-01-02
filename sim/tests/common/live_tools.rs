//! Linked player signal checks driven through the same USB reports as lifecycle.
use super::{await_silence, boot, codec_shutdown_events, device_input, player_elf};
use opendac::{SAMPLE_RATE, ui::Event};
use opendac_sim::nano::Nano;

const CYCLES_PER_FRAME: u64 = 48_000_000 / SAMPLE_RATE as u64;
const SETTLE: u32 = 2_400_000; // 100 ms at two cycles per Nano budget unit.
const POWER: u32 = 0x020000;
const VOLUME_A: u32 = 0x090002;

struct Player {
    nano: Nano,
    seq: u16,
}

impl Player {
    fn new() -> Self {
        Self {
            nano: boot(&player_elf()),
            seq: 1,
        }
    }

    fn input(&mut self, event: Event) {
        device_input(&mut self.nano, self.seq, event);
        self.seq += 1;
    }

    fn advance(&mut self, budget: u32) -> Vec<i16> {
        self.nano.run(budget).unwrap();
        self.nano.drain_host();
        self.nano.drain()
    }

    fn navigate(&mut self, events: &[Event]) {
        for &event in events {
            self.input(event);
            assert!(
                !audible(&self.advance(5_000_000)),
                "{event:?} started audio"
            );
        }
    }

    fn tools(&mut self, item: i32) {
        self.navigate(&[Event::Rotate(1), Event::Select, Event::Rotate(item)]);
    }

    fn start(&mut self) {
        self.nano.clear_codec_events();
        self.input(Event::Play);
        for _ in 0..120 {
            let pcm = self.advance(250_000);
            if audible(&pcm) && self.nano.codec_unmuted() {
                return;
            }
        }
        panic!("Play did not reach active PCM");
    }

    fn stop(&mut self) {
        self.input(Event::Back);
        await_silence(&mut self.nano, "Back");
        codec_shutdown_events(&self.nano);
        assert!(
            self.advance(SETTLE).is_empty(),
            "TX still active after Back"
        );
    }

    #[track_caller]
    fn edit(&mut self, event: Event) -> Vec<i16> {
        let before = self.nano.cycles();
        self.input(event);
        self.window_since(before);
        self.window()
    }

    #[track_caller]
    fn window(&mut self) -> Vec<i16> {
        self.window_since(self.nano.cycles())
    }

    #[track_caller]
    fn window_since(&mut self, before: u64) -> Vec<i16> {
        let pcm = self.advance(SETTLE);
        let elapsed = self.nano.cycles() - before;
        assert!(pcm.len().is_multiple_of(2));
        let frames = pcm.len() as u64 / 2;
        assert!(
            (elapsed / CYCLES_PER_FRAME..=elapsed.div_ceil(CYCLES_PER_FRAME)).contains(&frames),
            "I²S cadence: {frames} frames in {elapsed} cycles (codec unmuted: {})",
            self.nano.codec_unmuted()
        );
        pcm
    }

    fn return_to_list(&mut self, list: [u8; 512]) {
        for _ in 0..2 {
            if self.nano.frame()[..40] == list[..40] {
                return;
            }
            self.navigate(&[Event::Back]);
        }
        assert_eq!(
            self.nano.frame()[..40],
            list[..40],
            "could not return to the Tools list"
        );
    }

    fn assert_no_power_cycle_since(&self, edit_start: usize) {
        for event in &self.nano.codec_events()[edit_start..] {
            assert_ne!(event.register, POWER, "edit or pause changed codec power");
        }
    }

    fn volume_code(&self) -> u8 {
        self.nano
            .codec_events()
            .iter()
            .rfind(|event| event.register == VOLUME_A)
            .expect("missing volume write")
            .value
    }
}

fn audible(pcm: &[i16]) -> bool {
    pcm.iter().any(|sample| sample.unsigned_abs() > 2)
}

fn frequency(pcm: &[i16], channel: usize) -> f64 {
    let mut previous = 0;
    let mut rising = 0;
    for pair in pcm.chunks_exact(2) {
        let sample = pair[channel];
        rising += usize::from(previous < 0 && sample >= 0);
        previous = sample;
    }
    rising as f64 * f64::from(SAMPLE_RATE) / (pcm.len() / 2) as f64
}

#[track_caller]
fn assert_frequency(pcm: &[i16], hz: f64) {
    assert!(audible(pcm));
    let actual = frequency(pcm, 0);
    let bin = f64::from(SAMPLE_RATE) / (pcm.len() / 2) as f64;
    assert!(
        (actual - hz).abs() <= 2.0 * bin,
        "{actual} Hz, expected {hz}"
    );
}

fn assert_stereo(pcm: &[i16], mode: usize) {
    assert!(audible(pcm), "silent stereo mode {mode}");
    for pair in pcm.chunks_exact(2) {
        let [left, right] = [i32::from(pair[0]), i32::from(pair[1])];
        match mode {
            0 => assert_eq!(right, 0),
            1 => assert_eq!(left, 0),
            2 => assert_eq!(left, right),
            3 => assert!((left + right).abs() <= 1, "{pair:?} not inverted"),
            _ => unreachable!(),
        }
    }
    let actual = frequency(pcm, usize::from(mode == 1));
    assert!((actual - 1000.0).abs() < 30.0, "{actual} Hz stereo check");
}

fn largest_step(pcm: &[i16]) -> u16 {
    pcm.windows(4)
        .step_by(2)
        .map(|pairs| pairs[0].abs_diff(pairs[2]))
        .max()
        .unwrap()
}

fn assert_square(pcm: &[i16]) {
    let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap();
    let flat = pcm.iter().filter(|s| s.unsigned_abs() >= peak - 1).count();
    assert!(flat > pcm.len() * 3 / 4, "missing square-wave plateaus");
}

fn lag_one(pcm: &[i16]) -> f64 {
    let mut product = 0.0;
    let mut energy = 0.0;
    for samples in pcm.windows(4).step_by(2) {
        let left = f64::from(samples[0]);
        product += left * f64::from(samples[2]);
        energy += left * left;
    }
    assert!(energy > 0.0);
    product / energy
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_gpio_detents_in_menu_and_live_sine() {
    for offset in [
        0, 12_000, 24_000, 36_000, 48_000, 60_000, 84_000, 120_000, 180_000,
    ] {
        gpio_detents_at_offset(offset);
    }
}

fn gpio_detents_at_offset(offset: u32) {
    let mut p = Player::new();
    p.tools(0);
    p.navigate(&[Event::Select, Event::Select]); // Open the tone editor and choose 100 Hz steps.
    p.nano.set_power_inputs(false, false);
    p.advance(SETTLE);
    let initial = *p.nano.frame();

    // Drive the same two-edge turn in both loops. The 800 us intermediate
    // phase expires with elapsed time, even when the guest never reads it.
    let detent = |p: &mut Player, phases: [usize; 2]| {
        p.nano.set_wheel_phase(phases[0]);
        p.nano.run(19_200).unwrap(); // 800 us at 48 MHz, two cycles per budget unit.
        p.nano.set_wheel_phase(phases[1]);
    };
    // Wheel-right exposes the opposite edge of the encoder.
    detent(&mut p, [3, 2]);
    assert!(p.advance(SETTLE).is_empty());
    assert_ne!(
        *p.nano.frame(),
        initial,
        "idle editor lost the forward detent"
    );
    detent(&mut p, [3, 0]);
    assert!(p.advance(SETTLE).is_empty());
    assert_eq!(
        *p.nano.frame(),
        initial,
        "idle editor lost the reverse detent"
    );

    p.start();
    assert_frequency(&p.window(), 440.0);

    // Sweep the first turn across the live audio block.
    if offset != 0 {
        assert!(audible(&p.advance(offset)));
    }

    // Check each step so a missed forward and reverse turn cannot cancel.
    for (phases, expected) in [
        ([3, 2], 540.0),
        ([1, 0], 640.0),
        ([1, 2], 540.0),
        ([3, 0], 440.0),
    ] {
        let before = p.nano.cycles();
        detent(&mut p, phases);
        let transition = p.window_since(before);
        assert!(transition.chunks_exact(480).all(audible));
        eprintln!("checking offset {offset}, phases {phases:?}");
        assert_frequency(&p.window(), expected);
    }

    p.nano.input(Event::Back);
    assert!(audible(&p.advance(SETTLE)));
    await_silence(&mut p.nano, "physical Back");
    codec_shutdown_events(&p.nano);
    assert!(p.advance(SETTLE).is_empty());
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_live_tone_controls_and_volume_limit() {
    let mut p = Player::new();
    p.navigate(&[
        Event::Rotate(3),
        Event::Select, // Settings
        Event::Rotate(3),
        Event::Select, // Volume limit
        Event::Rotate(-3),
        Event::Select, // 25%
        Event::Back,
        Event::Rotate(-3), // back to Player
    ]);
    p.tools(0);
    let list = *p.nano.frame();
    // Starting directly from the list must focus the live editor.
    p.start();
    p.window();
    assert_ne!(*p.nano.frame(), list, "Play did not focus the editor");
    assert_frequency(&p.window(), 440.0);

    // Play remains active for longer than the finite WAV export duration.
    for _ in 0..21 {
        assert_frequency(&p.window(), 440.0);
    }

    let edit_start = p.nano.codec_events().len();
    p.edit(Event::Select);
    let before = p.nano.cycles();
    p.input(Event::Rotate(4));
    let transition = p.window_since(before);
    assert!(
        transition.chunks_exact(480).all(audible),
        "retuning introduced a silent gap"
    );
    let peak = transition.iter().map(|s| s.unsigned_abs()).max().unwrap();
    assert!(
        largest_step(&transition) < peak / 3,
        "retuning broke phase continuity"
    );
    assert_frequency(&p.window(), 840.0);

    // Verify gain writes in both directions, with no frequency changes.
    p.edit(Event::Next);
    let louder = p.volume_code();
    let quieter_pcm = p.edit(Event::Previous);
    let quieter = p.volume_code();
    assert!(quieter > louder, "Previous did not increase attenuation");
    assert_frequency(&quieter_pcm, 840.0);
    for _ in 0..15 {
        p.input(Event::Next);
        p.advance(600_000);
    }
    p.window();
    let capped = p.volume_code();
    p.edit(Event::Next);
    assert!(capped < quieter, "Next did not increase volume");
    // IRQ volume maps 1–100% onto 145–0 half-dB steps.
    assert_eq!(capped, 110, "did not reach the configured 25% limit");
    assert_eq!(p.volume_code(), capped, "Next bypassed the volume limit");

    let paused = p.edit(Event::Play);
    assert!(
        paused.iter().all(|&sample| sample == 0),
        "paused I²S carried signal"
    );
    let paused_edit = p.edit(Event::Rotate(1));
    assert!(
        paused_edit.iter().all(|&sample| sample == 0),
        "editing a paused tone resumed output"
    );
    assert_frequency(&p.edit(Event::Play), 940.0);
    p.assert_no_power_cycle_since(edit_start);
    p.stop();
    p.start();
    assert_frequency(&p.window(), 940.0);
    p.stop();
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_live_notes_waves_and_stereo_edits() {
    let mut p = Player::new();
    p.tools(1);
    let list = *p.nano.frame();
    p.start();
    assert_frequency(&p.window(), 440.0);
    assert_frequency(&p.edit(Event::Rotate(3)), 523.0);
    for _ in 0..21 {
        assert_frequency(&p.window(), 523.0);
    }
    p.stop();
    p.return_to_list(list);
    p.navigate(&[Event::Rotate(1)]);
    let list = *p.nano.frame();
    p.start();
    let square = p.window();
    let pitch = 440.0;
    assert_frequency(&square, pitch);
    assert_square(&square);
    let triangle = p.edit(Event::Rotate(1));
    assert_frequency(&triangle, pitch);
    let saw = p.edit(Event::Rotate(1));
    assert_frequency(&saw, pitch);
    assert!(largest_step(&saw) > 4 * largest_step(&triangle));
    let sine = p.edit(Event::Rotate(1));
    assert_frequency(&sine, pitch);
    assert!(largest_step(&sine) < largest_step(&saw) / 4);
    p.edit(Event::Select);
    // Select switches from shape choice to fine frequency tuning.
    assert_frequency(&p.edit(Event::Rotate(60)), pitch + 60.0);
    for _ in 0..21 {
        assert_frequency(&p.window(), pitch + 60.0);
    }
    p.stop();

    p.return_to_list(list);
    p.navigate(&[Event::Rotate(3)]);
    p.start();
    assert_stereo(&p.window(), 0);
    for mode in 1..=3 {
        assert_stereo(&p.edit(Event::Rotate(1)), mode);
    }
    for _ in 0..21 {
        assert_stereo(&p.window(), 3);
    }
    p.stop();
}

/// Keep the whole finite take so a gap, return to silence or restarted segment
/// cannot be hidden by the polling interval at either end.
fn finite_take(p: &mut Player, seconds: u64) -> Vec<i16> {
    let start = p.nano.cycles();
    p.nano.clear_codec_events();
    p.input(Event::Play);
    let mut pcm = Vec::new();
    let mut started = false;
    let mut tail = false;
    loop {
        let before = p.nano.cycles();
        let chunk = p.advance(SETTLE);
        let end = p.nano.cycles();
        let active = audible(&chunk);
        if active {
            assert!(!tail, "finite take resumed after a silent interval");
            if started {
                let elapsed = end - before;
                let frames = chunk.len() as u64 / 2;
                assert!(
                    (elapsed / CYCLES_PER_FRAME..=elapsed.div_ceil(CYCLES_PER_FRAME))
                        .contains(&frames),
                    "gap in finite take at cycle {before}"
                );
            }
            started = true;
        } else if started {
            tail = true;
        }
        pcm.extend(chunk);
        if tail && !p.nano.codec_unmuted() {
            break;
        }
        assert!(
            end - start < 48_000_000 * (seconds + 2),
            "finite take did not finish"
        );
    }
    await_silence(&mut p.nano, "finite end");
    codec_shutdown_events(&p.nano);
    let first = pcm
        .chunks_exact(2)
        .position(audible)
        .expect("no signal in finite take");
    let last = pcm.chunks_exact(2).rposition(audible).unwrap();
    let target = seconds * u64::from(SAMPLE_RATE);
    let frames = (last - first + 1) as u64;
    assert!(
        frames.abs_diff(target) <= u64::from(SAMPLE_RATE / 50),
        "finite take lasted {frames} frames, expected {target}"
    );
    pcm[first * 2..(last + 1) * 2].to_vec()
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_live_noise_edits_and_expiry() {
    let mut p = Player::new();
    p.tools(3);
    p.start();
    let white = lag_one(&p.window());
    let pink = lag_one(&p.edit(Event::Rotate(1)));
    let brown = lag_one(&p.edit(Event::Rotate(1)));
    assert!(white.abs() < 0.08, "white lag-one correlation {white}");
    assert!(pink > white + 0.2, "pink lag-one correlation {pink}");
    assert!(
        brown > pink + 0.03 && brown > 0.95,
        "brown lag-one correlation {brown}"
    );
    p.stop();
    assert!(lag_one(&finite_take(&mut p, 2)) > 0.9);
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_live_sweep_edits_and_expiry() {
    let mut p = Player::new();
    p.tools(4);
    p.navigate(&[Event::Select, Event::Rotate(1)]);
    let log_take = finite_take(&mut p, 10);
    let at = |ms| frequency(around(&log_take, ms), 0);
    assert!(at(8000) > 4.0 * at(5000));
    assert!(at(5000) > 4.0 * at(2000));
    p.navigate(&[Event::Rotate(-1)]);
    p.start();
    // Let the startup gain ramp settle before comparing edit readbacks.
    for _ in 0..10 {
        p.window();
    }
    let initial = p.volume_code();
    assert!(audible(&p.edit(Event::Previous)));
    assert!(
        p.volume_code() > initial,
        "linear sweep attenuation did not increase"
    );
    let linear = frequency(&p.edit(Event::Next), 0);
    assert_eq!(p.volume_code(), initial);
    assert!(p.nano.codec_unmuted());
    let log = frequency(&p.edit(Event::Rotate(1)), 0);
    assert!(
        linear > log * 2.0,
        "switch to logarithmic sweep: {linear} -> {log} Hz"
    );
    p.stop();
}

fn around(pcm: &[i16], millis: usize) -> &[i16] {
    let first = millis * (SAMPLE_RATE as usize / 1000) * 2;
    &pcm[first..first + SAMPLE_RATE as usize / 5]
}

#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_live_bench_full_schedule() {
    let mut p = Player::new();
    p.tools(6);
    let pcm = finite_take(&mut p, 30);
    for mode in 0..4 {
        assert_stereo(around(&pcm, 250 + 1000 * mode), mode);
    }
    assert_frequency(around(&pcm, 4200), 1000.0);
    let square = around(&pcm, 4900);
    assert_frequency(square, 440.0);
    assert_square(square);
    let triangle = around(&pcm, 5650);
    let saw = around(&pcm, 6400);
    assert_frequency(triangle, 440.0);
    assert_frequency(saw, 440.0);
    assert!(largest_step(saw) > 4 * largest_step(triangle));
    let white = lag_one(around(&pcm, 7200));
    let pink = lag_one(around(&pcm, 7950));
    let brown = lag_one(around(&pcm, 8700));
    assert!(white.abs() < 0.08);
    assert!(pink > white + 0.2);
    assert!(brown > pink + 0.03 && brown > 0.95);
    assert_frequency(around(&pcm, 9450), 440.0);
    let hz = |ms| frequency(around(&pcm, ms), 0);
    assert!((hz(12_000)..hz(18_000)).contains(&hz(15_000)));
    assert!(hz(25_000) > 4.0 * hz(22_000));
    assert!(hz(28_000) > 4.0 * hz(25_000));
}
