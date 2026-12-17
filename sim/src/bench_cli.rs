use echolab::{
    SAMPLE_RATE,
    bench::{
        Plan,
        render::Renderer,
        wire::{Request, State, Status},
    },
};
use echolab_sim::bench::{describe, parse, presets};
use std::{
    fmt::Write as _,
    fs::File,
    io::{self, BufWriter, Write},
    path::Path,
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Metrics {
    frames: u32,
    peak: [u32; 2],
    sum: [f64; 2],
    sum_squares: [f64; 2],
}

impl Metrics {
    fn observe(&mut self, frame: [i32; 2]) {
        self.frames += 1;
        for (channel, sample) in frame.into_iter().enumerate() {
            self.peak[channel] = self.peak[channel].max(sample.unsigned_abs());
            let sample = f64::from(sample);
            self.sum[channel] += sample;
            self.sum_squares[channel] += sample * sample;
        }
    }

    fn json(&self) -> String {
        let count = f64::from(self.frames);
        let [left_dc, right_dc] = self.sum.map(|sum| sum / count);
        let [left_rms, right_rms] = self.sum_squares.map(|sum| (sum / count).sqrt());
        let [left_peak, right_peak] = self.peak;
        format!(
            r#"{{"frames":{},"peak":[{left_peak},{right_peak}],"rms":[{left_rms:.6},{right_rms:.6}],"mean":[{left_dc:.6},{right_dc:.6}]}}"#,
            self.frames
        )
    }
}

fn json_string(value: &str) -> String {
    let mut output = String::from("\"");
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            '\0'..='\u{1f}' => {
                let _ = write!(output, "\\u{:04x}", u32::from(character));
            }
            _ => output.push(character),
        }
    }
    output.push('"');
    output
}

fn write_wav_header(output: &mut impl Write, frames: u64) -> io::Result<()> {
    const ALIGN: u16 = 8;
    let bytes = frames
        .checked_mul(u64::from(ALIGN))
        .filter(|&bytes| bytes <= u64::from(u32::MAX - 36))
        .ok_or_else(|| io::Error::other("bench WAV exceeds RIFF size limit"))?
        as u32;
    output.write_all(b"RIFF")?;
    output.write_all(&(36 + bytes).to_le_bytes())?;
    output.write_all(b"WAVEfmt ")?;
    output.write_all(&16_u32.to_le_bytes())?;
    output.write_all(&1_u16.to_le_bytes())?;
    output.write_all(&2_u16.to_le_bytes())?;
    output.write_all(&SAMPLE_RATE.to_le_bytes())?;
    output.write_all(&(SAMPLE_RATE * u32::from(ALIGN)).to_le_bytes())?;
    output.write_all(&ALIGN.to_le_bytes())?;
    output.write_all(&32_u16.to_le_bytes())?;
    output.write_all(b"data")?;
    output.write_all(&bytes.to_le_bytes())
}

fn render_preview(plans: &[Plan], mut wav: Option<&mut dyn Write>) -> Result<Vec<Metrics>, String> {
    let mut metrics = Vec::with_capacity(plans.len());
    for &plan in plans {
        let mut renderer = Renderer::new(plan);
        let mut measurement = Metrics::default();
        while let Some(frame) = renderer.next_frame() {
            measurement.observe(frame);
            if let Some(output) = wav.as_deref_mut() {
                output
                    .write_all(&frame[0].to_le_bytes())
                    .and_then(|()| output.write_all(&frame[1].to_le_bytes()))
                    .map_err(|error| error.to_string())?;
            }
        }
        if measurement.frames != plan.frames() {
            return Err(format!(
                "renderer produced {} frames, expected {}",
                measurement.frames,
                plan.frames()
            ));
        }
        metrics.push(measurement);
    }
    Ok(metrics)
}

/// Draw peak envelopes for the entire suite, including inter-case gaps.
/// Keep the reference scale fixed so attenuation is visible across plans.
fn waveform(plans: &[Plan]) -> tiny_skia::Pixmap {
    use tiny_skia::{Pixmap, PremultipliedColorU8};
    const WIDTH: usize = 1120;
    const HEIGHT: usize = 460;
    let mut image = Pixmap::new(WIDTH as u32, HEIGHT as u32).unwrap();
    image.fill(tiny_skia::Color::from_rgba8(20, 25, 30, 255));
    let pixels = image.pixels_mut();
    let total: u64 = plans.iter().map(|p| u64::from(p.frames())).sum();
    let colors = [
        PremultipliedColorU8::from_rgba(112, 223, 202, 255).unwrap(),
        PremultipliedColorU8::from_rgba(156, 185, 250, 255).unwrap(),
    ];
    let mut position = 0_u64;
    let mut range = [(0, 0); 2];
    for &plan in plans {
        let mut renderer = Renderer::new(plan);
        while let Some(frame) = renderer.next_frame() {
            let x = position / total;
            position += WIDTH as u64;
            for (bounds, sample) in range.iter_mut().zip(frame) {
                bounds.0 = bounds.0.min(sample);
                bounds.1 = bounds.1.max(sample);
            }
            if position / total == x {
                continue;
            }
            for (channel, (low, high)) in range.into_iter().enumerate() {
                let center = (1 + channel * 2) * HEIGHT / 4;
                let row =
                    |value: i32| (center as i64 - i64::from(value) * 100 / (1 << 29)) as usize;
                for y in row(high)..=row(low) {
                    pixels[y * WIDTH + x as usize] = colors[channel];
                }
            }
            range = [(0, 0); 2];
        }
    }
    image
}

fn export(plans: &[Plan], path: &Path) -> Result<Vec<Metrics>, String> {
    let file = File::create_new(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let result = (|| {
        let mut writer = BufWriter::new(file);
        let frames = plans.iter().map(|plan| u64::from(plan.frames())).sum();
        write_wav_header(&mut writer, frames).map_err(|error| error.to_string())?;
        let metrics = render_preview(plans, Some(&mut writer))?;
        writer.flush().map_err(|error| error.to_string())?;
        Ok(metrics)
    })();
    result.map_err(|error: String| {
        let _ = std::fs::remove_file(path);
        format!("{}: {error}", path.display())
    })
}

fn read_plans(spec: &str) -> Result<Vec<Plan>, String> {
    match spec.strip_prefix('@') {
        Some(name) => echolab_sim::bench::load_file(Path::new(name)),
        None => parse(spec),
    }
}

fn preview(spec: &str, wav: Option<&Path>) -> Result<String, String> {
    let plans = read_plans(spec)?;
    let metrics = match wav {
        Some(path) => export(&plans, path)?,
        None => render_preview(&plans, None)?,
    };
    let measurements = plans
        .iter()
        .zip(&metrics)
        .map(|(plan, metrics)| {
            format!(
                r#"{{"plan":{},"metrics":{}}}"#,
                json_string(&describe(plan)),
                metrics.json()
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let wav = wav.map_or_else(
        || "null".into(),
        |path| json_string(&path.to_string_lossy()),
    );
    Ok(format!(
        r#"{{"ok":true,"mode":"preview","sample_rate":{SAMPLE_RATE},"wav":{wav},"plans":[{measurements}]}}"#
    ))
}

fn status_json(status: Status) -> String {
    let state = match status.state {
        State::Idle => "idle",
        State::Playing => "playing",
        State::Complete => "complete",
        State::Timed => "timed_shutdown",
        State::Fault => "fault",
        State::Rejected => "rejected",
        State::Muted => "muted",
    };
    format!(
        r#"{{"state":"{state}","frames":{},"fault":{},"cleanup":{},"underruns":{},"run_id":{}}}"#,
        status.frames, status.fault, status.cleanup, status.underruns, status.run_id,
    )
}

const POLL_INTERVAL: Duration = Duration::from_millis(50);
const RUN_TIMEOUT: Duration = Duration::from_secs(5);
const USAGE: &str = "usage: echolab-sim --bench list | snapshot SPEC PATH | simulate SPEC [--shutdown-timeout] | preview SPEC [--wav PATH] | status | stop | run --scope-only SPEC | session --scope-only SPEC | back-to-back --scope-only SPEC";

#[derive(Default)]
struct Observations {
    completed: Vec<Status>,
    last: Option<Status>,
}

impl Observations {
    fn exchange(
        &mut self,
        send: &mut impl FnMut(Request) -> Result<Status, String>,
        request: Request,
    ) -> Result<Status, String> {
        let status = send(request)?;
        self.last = Some(status);
        Ok(status)
    }

    fn json(&self) -> String {
        let completed = self
            .completed
            .iter()
            .copied()
            .map(status_json)
            .collect::<Vec<_>>()
            .join(",");
        let last = self.last.map_or_else(|| "null".into(), status_json);
        format!(r#""completed":[{completed}],"status":{last}"#)
    }
}

fn require_clean(status: Status) -> Result<(), String> {
    if matches!(status.state, State::Fault | State::Rejected)
        || status.fault != 0
        || status.cleanup != 0
        || status.underruns != 0
    {
        return Err(format!(
            "bench device reported {:?} (fault {}, cleanup {}, underruns {})",
            status.state, status.fault, status.cleanup, status.underruns
        ));
    }
    Ok(())
}

fn wait_for_terminal(
    mut status: Status,
    expected_frames: Option<(u32, &[State])>,
    mut poll: impl FnMut() -> Result<Status, String>,
) -> Result<Status, String> {
    let run_id = status.run_id;
    let mut previous_frames = status.frames;
    loop {
        require_clean(status)?;
        if status.run_id != run_id || status.frames < previous_frames {
            return Err("bench status changed run ID or went backward in frame count".into());
        }
        if let Some((expected, terminals)) = expected_frames {
            if status.frames > expected {
                return Err(format!("bench run exceeded its expected {expected} frames"));
            }
            if terminals.contains(&status.state) && status.frames == expected {
                return Ok(status);
            }
        } else if matches!(status.state, State::Idle | State::Complete | State::Timed) {
            return Ok(status);
        }
        if status.state != State::Playing {
            return Err(format!(
                "bench run ended in {:?} after {} frames",
                status.state, status.frames
            ));
        }
        previous_frames = status.frames;
        status = poll()?;
    }
}

fn poll_status(
    deadline: Instant,
    observe: &mut Observations,
    send: &mut impl FnMut(Request) -> Result<Status, String>,
    wait: &mut impl FnMut(Instant),
) -> Result<Status, String> {
    wait(deadline);
    if Instant::now() >= deadline {
        return Err("timed out waiting for bench cleanup".into());
    }
    let status = observe.exchange(send, Request::Status)?;
    if Instant::now() >= deadline {
        return Err("timed out waiting for bench cleanup".into());
    }
    Ok(status)
}

fn wait_to_poll(deadline: Instant) {
    thread::sleep(POLL_INTERVAL.min(deadline.saturating_duration_since(Instant::now())));
}

fn run_sequence(
    plans: &[Plan],
    powered: bool,
    observe: &mut Observations,
    mut send: impl FnMut(Request) -> Result<Status, String>,
    mut wait: impl FnMut(Instant),
) -> Result<(), String> {
    for (i, &plan) in plans.iter().enumerate() {
        let result = (|| {
            let before = observe.exchange(&mut send, Request::Status)?;
            require_clean(before)?;
            if !(matches!(before.state, State::Idle | State::Complete | State::Timed)
                || powered && before.state == State::Muted)
                || observe.completed.last().is_some_and(|last| *last != before)
            {
                return Err("bench device is busy or its status changed between runs".into());
            }

            let deadline = Instant::now() + RUN_TIMEOUT;
            let upload = if before.state == State::Muted {
                Request::Resume(plan, before.run_id)
            } else {
                Request::Session(plan)
            };
            let (request, terminals): (_, &[State]) = if !powered {
                (Request::Run(plan), &[State::Complete, State::Timed])
            } else {
                (upload, &[State::Muted, State::Complete, State::Timed])
            };
            let ack = observe.exchange(&mut send, request)?;
            if Instant::now() >= deadline {
                return Err("timed out waiting for bench acknowledgement".into());
            }
            require_clean(ack)?;
            if ack.state != State::Playing || ack.run_id != before.run_id.wrapping_add(1) {
                return Err("bench device did not acknowledge a new playing run".into());
            }
            let status = wait_for_terminal(ack, Some((plan.frames(), terminals)), || {
                poll_status(deadline, observe, &mut send, &mut wait)
            })?;
            observe.completed.push(status);
            Ok(())
        })();
        result.map_err(|error: String| format!("bench run {}: {error}", i + 1))?;
        if powered
            && i + 1 < plans.len()
            && observe
                .last
                .is_some_and(|s| matches!(s.state, State::Complete | State::Timed))
        {
            return Err(format!(
                "powered session ended after plan {} of {}",
                i + 1,
                plans.len()
            ));
        }
    }
    Ok(())
}

fn stop_session(
    observe: &mut Observations,
    mut send: impl FnMut(Request) -> Result<Status, String>,
    mut wait: impl FnMut(Instant),
) -> Result<(), String> {
    let deadline = Instant::now() + RUN_TIMEOUT;
    let expected_id = observe.completed.last().map(|status| status.run_id);
    let ack = observe.exchange(&mut send, Request::Stop)?;
    require_clean(ack)?;
    if Instant::now() >= deadline {
        return Err("timed out waiting for bench stop acknowledgement".into());
    }
    if expected_id.is_some_and(|id| id != ack.run_id) {
        return Err("bench run ID changed before cleanup".into());
    }
    wait_for_terminal(ack, None, || {
        poll_status(deadline, observe, &mut send, &mut wait)
    })?;
    Ok(())
}

fn scope_spec(args: &[String]) -> Result<&str, String> {
    if let [first, second] = args {
        match (first.as_str(), second.as_str()) {
            ("--scope-only", spec) | (spec, "--scope-only") if !spec.starts_with("--") => {
                return Ok(spec);
            }
            _ => {}
        }
    }
    Err(format!(
        "bench runs require --scope-only and a spec. Connect only an oscilloscope and disconnect headphones. {USAGE}"
    ))
}

fn command(
    mode: &str,
    args: &[String],
    observe: &mut Observations,
    mut send: impl FnMut(Request) -> Result<Status, String>,
) -> Result<String, String> {
    match (mode, args) {
        ("list", []) => {
            let presets = presets()
                .into_iter()
                .map(|(name, plan)| {
                    format!(
                        r#"{{"name":{},"plan":{}}}"#,
                        json_string(name),
                        json_string(&describe(&plan))
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            Ok(format!(
                r#"{{"ok":true,"mode":"list","presets":[{presets}]}}"#
            ))
        }
        ("snapshot", [spec, path]) => {
            let image = waveform(&read_plans(spec)?);
            let png = image.encode_png().map_err(|e| e.to_string())?;
            File::create_new(path)
                .and_then(|mut f| f.write_all(&png))
                .map_err(|e| e.to_string())?;
            Ok(format!(
                r#"{{"ok":true,"mode":"snapshot","path":{}}}"#,
                json_string(path)
            ))
        }
        ("simulate", [spec, flags @ ..]) if flags.is_empty() || flags == ["--shutdown-timeout"] => {
            let plans = read_plans(spec)?;
            let mut device = crate::bench_loopback::Loopback::new(!flags.is_empty());
            // Only the silent loopback may span multiple power cycles.
            for group in plans.chunks(echolab::bench::device::SESSION_LIMIT) {
                run_sequence(group, true, observe, |req| device.exchange(req), |_| {})?;
            }
            stop_session(observe, |req| device.exchange(req), |_| {})?;
            Ok(live_result(mode, observe))
        }
        ("preview", [spec]) => preview(spec, None),
        ("preview", [spec, flag, path]) if flag == "--wav" => preview(spec, Some(Path::new(path))),
        ("status", []) => {
            observe.exchange(&mut send, Request::Status)?;
            Ok(live_result(mode, observe))
        }
        ("stop", []) => {
            stop_session(observe, send, wait_to_poll)?;
            Ok(live_result(mode, observe))
        }
        ("run" | "session" | "back-to-back", _) => {
            let plans = read_plans(scope_spec(args)?)?;
            if plans.len() > echolab::bench::device::SESSION_LIMIT {
                return Err("Live sessions accept at most eight plans. Split the suite or simulate it offline.".into());
            }
            if mode == "back-to-back" && plans.len() < 2 {
                return Err("back-to-back requires a spec with at least two runs".into());
            }
            if mode == "run" && plans.len() != 1 {
                return Err(
                    "run requires exactly one plan. Use session for a powered suite.".into(),
                );
            }
            run_sequence(&plans, mode != "run", observe, &mut send, wait_to_poll)?;
            if mode == "back-to-back" && observe.last.is_some_and(|s| s.state == State::Muted) {
                stop_session(observe, send, wait_to_poll)?;
            }
            Ok(live_result(mode, observe))
        }
        _ => Err(USAGE.into()),
    }
}

fn live_result(mode: &str, observe: &Observations) -> String {
    format!(r#"{{"ok":true,"mode":"{mode}",{}}}"#, observe.json())
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let (mode, args) = args
        .split_first()
        .map_or(("", &[][..]), |(mode, args)| (mode.as_str(), args));
    let mut observe = Observations::default();
    let result = command(mode, args, &mut observe, crate::live::bench_session());
    let mut output = io::stdout().lock();
    match result {
        Ok(json) => writeln!(output, "{json}").map_err(|error| error.to_string()),
        Err(error) => {
            writeln!(
                output,
                r#"{{"ok":false,"mode":{},"error":{},{}}}"#,
                json_string(mode),
                json_string(&error),
                observe.json()
            )
            .map_err(|error| error.to_string())?;
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(args: &[&str]) -> Vec<String> {
        args.iter().map(ToString::to_string).collect()
    }

    fn status(state: State, run_id: u16, frames: u32) -> Status {
        Status {
            state,
            run_id,
            frames,
            fault: 0,
            cleanup: 0,
            underruns: 0,
        }
    }

    fn script<const N: usize>(
        steps: [(Request, Result<Status, String>); N],
    ) -> impl FnMut(Request) -> Result<Status, String> {
        let mut steps = steps.into_iter();
        move |request| {
            let (expected, response) = steps.next().expect("unexpected bench request");
            assert_eq!(request, expected);
            response
        }
    }

    #[test]
    fn preview_reports_stereo_metrics_without_usb() {
        let result = command(
            "preview",
            &arguments(&["wave=silence ms=25;route=left ms=25"]),
            &mut Observations::default(),
            |_| panic!("preview attempted USB"),
        )
        .unwrap();
        assert!(result.contains(r#""sample_rate":48000"#));
        assert!(result.contains(r#""frames":1200,"peak":[0,0],"rms":[0.000000,0.000000]"#));

        let plans = parse("route=left ms=25;route=anti ms=25").unwrap();
        let metrics = render_preview(&plans, None).unwrap();
        assert_eq!(metrics[0].frames, 1_200);
        assert_ne!(metrics[0].peak[0], 0);
        assert_eq!(metrics[0].peak[1], 0);
        assert_eq!(metrics[1].peak[0], metrics[1].peak[1]);
        assert_eq!(metrics[1].sum[0], -metrics[1].sum[1]);
        assert_eq!(metrics[1].sum_squares[0], metrics[1].sum_squares[1]);
    }

    #[test]
    fn wav_has_exact_stereo_samples_and_plan_boundaries() {
        let plans = parse("wave=silence ms=25;gap=25:route=left ms=25+route=right ms=25").unwrap();
        let frames = plans.iter().map(|plan| u64::from(plan.frames())).sum();
        let mut wav = Vec::new();
        write_wav_header(&mut wav, frames).unwrap();
        render_preview(&plans, Some(&mut wav)).unwrap();
        let pcm = &wav[44..];
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[4..8], &((wav.len() - 8) as u32).to_le_bytes());
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        assert_eq!(&wav[20..24], &[1, 0, 2, 0]);
        assert_eq!(&wav[24..28], &48_000_u32.to_le_bytes());
        assert_eq!(&wav[32..36], &[8, 0, 32, 0]);
        assert_eq!(&wav[40..44], &(pcm.len() as u32).to_le_bytes());
        let mut samples = pcm.chunks_exact(8);
        for plan in plans {
            let mut renderer = Renderer::new(plan);
            while let Some([left, right]) = renderer.next_frame() {
                let sample = samples.next().unwrap();
                assert_eq!(&sample[..4], &left.to_le_bytes());
                assert_eq!(&sample[4..], &right.to_le_bytes());
            }
        }
        assert!(samples.next().is_none());
    }

    #[test]
    fn invalid_or_unconfirmed_run_never_opens_usb() {
        for (mode, args) in [
            ("run", arguments(&["reference"])),
            ("session", arguments(&["reference"])),
            (
                "session",
                arguments(&["--scope-only", &["ms=25"; 9].join(";")]),
            ),
            ("run", arguments(&["--scope-only", "reference;reference"])),
            ("run", arguments(&["--scope-only", "--scope-only"])),
            ("back-to-back", arguments(&["reference;reference"])),
            ("back-to-back", arguments(&["--scope-only", "reference"])),
            ("run", arguments(&["--scope-only", "reference;ms=1"])),
            ("stop", arguments(&["reference"])),
        ] {
            assert!(
                command(mode, &args, &mut Observations::default(), |_| {
                    panic!("invalid command accessed USB")
                })
                .is_err()
            );
        }
    }

    #[test]
    fn sequences_preflight_every_plan_and_wait_for_exact_completion() {
        let plans = parse("ms=25;ms=50").unwrap();
        let first = status(State::Muted, 0, plans[0].frames());
        let second = status(State::Muted, 1, plans[1].frames());
        let mut observe = Observations::default();
        let mut poll_count = 0;
        run_sequence(
            &plans,
            true,
            &mut observe,
            script([
                (Request::Status, Ok(status(State::Idle, u16::MAX, 0))),
                (Request::Session(plans[0]), Ok(status(State::Playing, 0, 0))),
                (Request::Status, Ok(status(State::Playing, 0, 1))),
                (Request::Status, Ok(first)),
                (Request::Status, Ok(first)),
                (
                    Request::Resume(plans[1], 0),
                    Ok(status(State::Playing, 1, 0)),
                ),
                (Request::Status, Ok(second)),
            ]),
            |_| poll_count += 1,
        )
        .unwrap();
        assert_eq!(poll_count, 3);
        assert_eq!(observe.completed, [first, second]);
        assert_eq!(observe.last, Some(second));
    }

    #[test]
    fn sequence_aborts_on_any_uncertain_completion() {
        let plans = parse("ms=25;ms=50").unwrap();
        let complete = status(State::Muted, 8, plans[0].frames());
        for response in [
            Ok(Status {
                state: State::Fault,
                fault: 1,
                ..complete
            }),
            Ok(Status {
                cleanup: 1,
                ..complete
            }),
            Ok(Status {
                underruns: 1,
                ..complete
            }),
            Ok(Status {
                run_id: 9,
                ..complete
            }),
            Ok(Status {
                frames: complete.frames - 1,
                ..complete
            }),
            Ok(Status {
                frames: complete.frames + 1,
                ..complete
            }),
            Err("disconnected".into()),
        ] {
            let mut observe = Observations::default();
            let result = run_sequence(
                &plans,
                true,
                &mut observe,
                script([
                    (Request::Status, Ok(status(State::Idle, 7, 0))),
                    (Request::Session(plans[0]), Ok(status(State::Playing, 8, 0))),
                    (Request::Status, response),
                ]),
                |_| {},
            );
            assert!(result.is_err());
            assert!(observe.completed.is_empty());
        }
    }

    #[test]
    fn busy_or_faulty_preflight_never_sends_a_run() {
        let plans = parse("ms=25;ms=50").unwrap();
        let idle = status(State::Idle, 0, 0);
        for response in [
            Ok(status(State::Playing, 1, 0)),
            Ok(status(State::Rejected, 1, 0)),
            Ok(Status { cleanup: 1, ..idle }),
            Err("no bench protocol reply".into()),
        ] {
            assert!(
                run_sequence(
                    &plans,
                    true,
                    &mut Observations::default(),
                    script([(Request::Status, response)]),
                    |_| panic!("run must not have started"),
                )
                .is_err()
            );
        }
    }

    #[test]
    fn expired_deadline_prevents_a_poll() {
        let mut observe = Observations::default();
        let result = poll_status(
            Instant::now(),
            &mut observe,
            &mut |_| panic!("polled after the deadline"),
            &mut |_| {},
        );
        assert!(result.unwrap_err().contains("timed out"));
        assert!(observe.last.is_none());
    }

    #[test]
    fn sequence_never_retries_an_ambiguous_run_or_advances_after_status_changes() {
        let plans = parse("ms=25;ms=50").unwrap();
        let first = status(State::Muted, 8, plans[0].frames());
        let idle = status(State::Idle, 7, 0);
        let ack = status(State::Playing, 8, 0);
        for response in [Err("no reply".into()), Ok(Status { run_id: 7, ..ack })] {
            assert!(
                run_sequence(
                    &plans,
                    true,
                    &mut Observations::default(),
                    script([
                        (Request::Status, Ok(idle)),
                        (Request::Session(plans[0]), response)
                    ]),
                    |_| {},
                )
                .is_err()
            );
        }
        let mut observe = Observations::default();
        assert!(
            run_sequence(
                &plans,
                true,
                &mut observe,
                script([
                    (Request::Status, Ok(idle)),
                    (Request::Session(plans[0]), Ok(ack)),
                    (Request::Status, Ok(first)),
                    (Request::Status, Ok(Status { run_id: 9, ..first })),
                ]),
                |_| {},
            )
            .is_err()
        );
        assert_eq!(observe.completed, [first]);
    }

    #[test]
    fn status_and_stop_report_the_device_state() {
        let mut observe = Observations::default();
        let stopped = status(State::Complete, 1, 300);
        let replies = script([
            (Request::Stop, Ok(status(State::Playing, 1, 300))),
            (Request::Status, Ok(stopped)),
        ]);
        let result = command("stop", &[], &mut observe, replies).unwrap();
        assert!(result.contains(&status_json(stopped)));

        let fault = Status {
            fault: 13,
            ..status(State::Fault, 1, 300)
        };
        let result = command(
            "status",
            &[],
            &mut observe,
            script([(Request::Status, Ok(fault))]),
        )
        .unwrap();
        assert!(result.contains(&status_json(fault)));
    }

    #[test]
    fn session_commands_continue_from_muted_and_legacy_run_uses_run() {
        let plan = parse("ms=25").unwrap()[0];
        let muted = status(State::Muted, 7, 42);
        let idle = status(State::Idle, 7, 0);
        let ack = status(State::Playing, 8, 0);
        for (mode, before, request, terminal) in [
            ("session", muted, Request::Resume(plan, 7), State::Muted),
            ("run", idle, Request::Run(plan), State::Complete),
            (
                "run",
                status(State::Timed, 7, 42),
                Request::Run(plan),
                State::Timed,
            ),
        ] {
            let result = command(
                mode,
                &arguments(&["--scope-only", "ms=25"]),
                &mut Observations::default(),
                script([
                    (Request::Status, Ok(before)),
                    (request, Ok(ack)),
                    (Request::Status, Ok(status(terminal, 8, plan.frames()))),
                ]),
            )
            .unwrap();
            assert!(result.contains(&status_json(status(terminal, 8, plan.frames()))));
        }
    }

    #[test]
    fn back_to_back_reports_shutdown_fault_after_both_plans() {
        let spec = "ms=25;ms=50";
        let plans = parse(spec).unwrap();
        let muted = status(State::Muted, 1, plans[0].frames());
        let last = status(State::Muted, 2, plans[1].frames());
        let fault = Status {
            state: State::Fault,
            fault: 51,
            cleanup: 26,
            ..last
        };
        let mut observe = Observations::default();
        let error = command(
            "back-to-back",
            &arguments(&["--scope-only", spec]),
            &mut observe,
            script([
                (Request::Status, Ok(status(State::Idle, 0, 0))),
                (Request::Session(plans[0]), Ok(status(State::Playing, 1, 0))),
                (Request::Status, Ok(muted)),
                (Request::Status, Ok(muted)),
                (
                    Request::Resume(plans[1], 1),
                    Ok(status(State::Playing, 2, 0)),
                ),
                (Request::Status, Ok(last)),
                (Request::Stop, Ok(status(State::Playing, 2, last.frames))),
                (Request::Status, Ok(fault)),
            ]),
        )
        .unwrap_err();
        assert!(error.contains("fault 51, cleanup 26"));
        assert_eq!(observe.completed, [muted, last]);
        assert_eq!(observe.last, Some(fault));
    }

    #[test]
    fn json_escapes_control_characters_and_paths() {
        assert_eq!(
            json_string("quote\" slash\\\r\n\t\0"),
            r#""quote\" slash\\\r\n\t\u0000""#
        );
    }

    #[test]
    fn snapshot_keeps_silent_channels_flat() {
        let image = waveform(&parse("wave=sine route=left").unwrap());
        let rows = image.pixels().chunks_exact(image.width() as usize);
        let active: Vec<_> = rows
            .enumerate()
            .filter_map(|(y, row)| row.iter().any(|p| p.red() != 20).then_some(y))
            .collect();
        assert!(active.iter().filter(|&&y| y < 230).count() > 150);
        assert_eq!(
            active.into_iter().filter(|&y| y >= 230).collect::<Vec<_>>(),
            [345]
        );
    }
}
