//! Measure a stereo scope capture from a local CSV file.

use crate::csv::Reader;
use crate::json::{self, Node};
use std::fs;

pub const COLUMNS: [&str; 3] = ["time_s", "left_v", "right_v"];

pub type Sample = (f64, f64, f64);

pub fn read_capture(text: &str) -> Result<Vec<Sample>, String> {
    let mut reader = Reader::new(text);
    let header = match reader.next_record()? {
        Some(record) => record.fields,
        None => Vec::new(),
    };
    let expected: std::collections::BTreeSet<&str> = COLUMNS.iter().copied().collect();
    let actual: std::collections::BTreeSet<&str> = header.iter().map(String::as_str).collect();
    if header.len() != COLUMNS.len() || actual != expected {
        return Err("CSV header must contain time_s, left_v and right_v exactly once".into());
    }
    let order: Vec<usize> = COLUMNS
        .iter()
        .map(|column| {
            header
                .iter()
                .position(|name| name == column)
                .expect("header checked above")
        })
        .collect();
    let mut samples: Vec<Sample> = Vec::new();
    while let Some(record) = reader.next_record()? {
        let values: Result<Vec<f64>, ()> = (|| {
            if record.fields.len() != COLUMNS.len() {
                return Err(());
            }
            let mut parsed = Vec::with_capacity(COLUMNS.len());
            for &index in &order {
                let value: f64 = record.fields[index].trim().parse().map_err(|_| ())?;
                if !value.is_finite() {
                    return Err(());
                }
                parsed.push(value);
            }
            Ok(parsed)
        })();
        let values = match values {
            Ok(values) => values,
            Err(()) => {
                return Err(format!(
                    "CSV line {} must have three finite numbers",
                    record.line
                ));
            }
        };
        let sample = (values[0], values[1], values[2]);
        if let Some(last) = samples.last()
            && sample.0 <= last.0
        {
            return Err(format!(
                "CSV line {} time must be strictly increasing",
                record.line
            ));
        }
        samples.push(sample);
    }
    if samples.len() < 2 {
        return Err("CSV must contain at least two samples".into());
    }
    Ok(samples)
}

pub struct Windows {
    pub baseline: Vec<Sample>,
    pub startup: Vec<Sample>,
    pub steady: Vec<Sample>,
    pub shutdown: Vec<Sample>,
}

pub fn window_samples(
    samples: &[Sample],
    baseline: (f64, f64),
    steady: (f64, f64),
    shutdown: (f64, f64),
) -> Result<Windows, String> {
    let start = samples[0].0;
    let end = samples[samples.len() - 1].0;
    for (name, (begin, finish)) in [
        ("baseline", baseline),
        ("steady", steady),
        ("shutdown", shutdown),
    ] {
        if !(start <= begin && begin < finish && finish <= end) {
            return Err(format!(
                "{name} start and end must increase within the capture"
            ));
        }
    }
    if baseline.1.partial_cmp(&steady.0) != Some(std::cmp::Ordering::Less)
        || steady.1.partial_cmp(&shutdown.0) != Some(std::cmp::Ordering::Less)
    {
        return Err("windows must be disjoint and ordered baseline, steady, shutdown".into());
    }
    let windows = Windows {
        baseline: samples
            .iter()
            .copied()
            .filter(|sample| baseline.0 <= sample.0 && sample.0 <= baseline.1)
            .collect(),
        startup: samples
            .iter()
            .copied()
            .filter(|sample| baseline.1 < sample.0 && sample.0 < steady.0)
            .collect(),
        steady: samples
            .iter()
            .copied()
            .filter(|sample| steady.0 <= sample.0 && sample.0 <= steady.1)
            .collect(),
        shutdown: samples
            .iter()
            .copied()
            .filter(|sample| shutdown.0 <= sample.0 && sample.0 <= shutdown.1)
            .collect(),
    };
    for (name, rows) in [
        ("baseline", &windows.baseline),
        ("startup", &windows.startup),
        ("steady", &windows.steady),
        ("shutdown", &windows.shutdown),
    ] {
        if rows.len() < 2 {
            return Err(format!("{name} window must contain at least two samples"));
        }
    }
    Ok(windows)
}

fn channel_value(sample: &Sample, channel: usize) -> f64 {
    match channel {
        1 => sample.1,
        2 => sample.2,
        _ => unreachable!("stereo channel index"),
    }
}

fn fsum(values: impl IntoIterator<Item = f64>) -> f64 {
    let mut sum = 0.0;
    let mut compensation = 0.0;
    for value in values {
        let next = sum + value;
        if sum.abs() >= value.abs() {
            compensation += (sum - next) + value;
        } else {
            compensation += (value - next) + sum;
        }
        sum = next;
    }
    sum + compensation
}

struct Level {
    dc_v: f64,
    dc_from_baseline_v: f64,
    min_from_baseline_v: f64,
    max_from_baseline_v: f64,
    peak_abs_from_baseline_v: f64,
    peak_time_s: f64,
    peak_to_peak_v: f64,
    ac_rms_v: f64,
}

impl Level {
    fn node(&self, extra: Option<(&str, Node)>) -> Node {
        let mut entries = vec![
            ("dc_v".to_string(), Node::Float(self.dc_v)),
            (
                "dc_from_baseline_v".to_string(),
                Node::Float(self.dc_from_baseline_v),
            ),
            (
                "min_from_baseline_v".to_string(),
                Node::Float(self.min_from_baseline_v),
            ),
            (
                "max_from_baseline_v".to_string(),
                Node::Float(self.max_from_baseline_v),
            ),
            (
                "peak_abs_from_baseline_v".to_string(),
                Node::Float(self.peak_abs_from_baseline_v),
            ),
            ("peak_time_s".to_string(), Node::Float(self.peak_time_s)),
            (
                "peak_to_peak_v".to_string(),
                Node::Float(self.peak_to_peak_v),
            ),
            ("ac_rms_v".to_string(), Node::Float(self.ac_rms_v)),
        ];
        if let Some((key, value)) = extra {
            entries.push((key.to_string(), value));
        }
        Node::Object(entries)
    }
}

fn level(rows: &[Sample], channel: usize, reference: f64) -> Level {
    let count = rows.len();
    let dc = fsum(rows.iter().map(|row| channel_value(row, channel))) / count as f64;
    let low = rows
        .iter()
        .map(|row| channel_value(row, channel))
        .fold(f64::INFINITY, f64::min);
    let high = rows
        .iter()
        .map(|row| channel_value(row, channel))
        .fold(f64::NEG_INFINITY, f64::max);
    let mut peak_time = rows[0].0;
    let mut peak_abs = (channel_value(&rows[0], channel) - reference).abs();
    for row in &rows[1..] {
        let deviation = (channel_value(row, channel) - reference).abs();
        if deviation > peak_abs {
            peak_abs = deviation;
            peak_time = row.0;
        }
    }
    let ac_rms = (fsum(
        rows.iter()
            .map(|row| (channel_value(row, channel) - dc).powi(2)),
    ) / count as f64)
        .sqrt();
    Level {
        dc_v: dc,
        dc_from_baseline_v: dc - reference,
        min_from_baseline_v: low - reference,
        max_from_baseline_v: high - reference,
        peak_abs_from_baseline_v: peak_abs,
        peak_time_s: peak_time,
        peak_to_peak_v: high - low,
        ac_rms_v: ac_rms,
    }
}

fn estimate_frequency(rows: &[Sample], channel: usize, dc: f64, hysteresis: f64) -> Option<f64> {
    let mut crossings = Vec::new();
    let mut previous_time = rows[0].0;
    let mut previous = channel_value(&rows[0], channel) - dc;
    let mut armed = previous <= -hysteresis;
    let mut crossing: Option<f64> = None;
    for row in &rows[1..] {
        let time = row.0;
        let value = channel_value(row, channel) - dc;
        if value <= -hysteresis {
            armed = true;
            crossing = None;
        }
        if armed && previous < 0.0 && value >= 0.0 {
            crossing =
                Some(previous_time + (time - previous_time) * (-previous / (value - previous)));
        }
        if armed
            && let Some(crossed) = crossing
            && value >= hysteresis
        {
            crossings.push(crossed);
            armed = false;
        }
        previous_time = time;
        previous = value;
    }
    if crossings.len() >= 3 && crossings[crossings.len() - 1] > crossings[0] {
        let count = crossings.len();
        Some((count - 1) as f64 / (crossings[count - 1] - crossings[0]))
    } else {
        None
    }
}

struct Silence {
    quiet_tail_s: f64,
    returned: bool,
    settled_at_s: Option<f64>,
    settle_delay_s: Option<f64>,
}

impl Silence {
    fn node(&self) -> Node {
        Node::object([
            ("quiet_tail_s", Node::Float(self.quiet_tail_s)),
            ("returned", Node::Bool(self.returned)),
            (
                "settled_at_s",
                self.settled_at_s.map_or(Node::Null, Node::Float),
            ),
            (
                "settle_delay_s",
                self.settle_delay_s.map_or(Node::Null, Node::Float),
            ),
        ])
    }
}

fn silence(
    rows: &[Sample],
    channels: &[usize],
    references: &[f64; 3],
    threshold: f64,
    hold: f64,
    shutdown_start: f64,
) -> Silence {
    let mut quiet_start: Option<f64> = None;
    for row in rows {
        let exceeded = channels
            .iter()
            .any(|&channel| (channel_value(row, channel) - references[channel]).abs() > threshold);
        if exceeded {
            quiet_start = None;
        } else if quiet_start.is_none() {
            quiet_start = Some(row.0);
        }
    }
    let quiet_duration = match quiet_start {
        Some(start) => rows[rows.len() - 1].0 - start,
        None => 0.0,
    };
    let settled_at = quiet_start.filter(|_| quiet_duration >= hold);
    Silence {
        quiet_tail_s: quiet_duration,
        returned: settled_at.is_some(),
        settled_at_s: settled_at,
        settle_delay_s: settled_at.map(|at| at - shutdown_start),
    }
}

pub fn analyze(
    samples: &[Sample],
    baseline: (f64, f64),
    steady: (f64, f64),
    shutdown: (f64, f64),
    silence_v: f64,
    silence_hold_s: f64,
) -> Result<Node, String> {
    if !silence_v.is_finite() || silence_v <= 0.0 {
        return Err("silence threshold must be finite and positive".into());
    }
    if !silence_hold_s.is_finite() || silence_hold_s <= 0.0 {
        return Err("silence hold time must be finite and positive".into());
    }
    let windows = window_samples(samples, baseline, steady, shutdown)?;
    let mut references = [0.0f64; 3];
    let mut channel_nodes = Vec::new();
    let mut steady_rms = [0.0f64; 3];
    let mut frequencies: [Option<f64>; 3] = [None; 3];

    for (channel, name) in [(1, "left"), (2, "right")] {
        let base_rows = &windows.baseline;
        let reference =
            fsum(base_rows.iter().map(|row| channel_value(row, channel))) / base_rows.len() as f64;
        references[channel] = reference;
        let baseline_level = level(base_rows, channel, reference);
        let startup_level = level(&windows.startup, channel, reference);
        let steady_level = level(&windows.steady, channel, reference);
        let shutdown_level = level(&windows.shutdown, channel, reference);

        let hysteresis = silence_v.max(steady_level.peak_to_peak_v / 10.0);
        let frequency = if steady_level.peak_to_peak_v > 2.0 * hysteresis {
            estimate_frequency(&windows.steady, channel, steady_level.dc_v, hysteresis)
        } else {
            None
        };
        frequencies[channel] = frequency;
        steady_rms[channel] = steady_level.ac_rms_v;
        let silence_result = silence(
            &windows.shutdown,
            &[channel],
            &references,
            silence_v,
            silence_hold_s,
            shutdown.0,
        );
        let entries = vec![
            (
                "baseline".to_string(),
                baseline_level.node(Some((
                    "within_silence_threshold",
                    Node::Bool(baseline_level.peak_abs_from_baseline_v <= silence_v),
                ))),
            ),
            ("startup".to_string(), startup_level.node(None)),
            (
                "steady".to_string(),
                steady_level.node(Some((
                    "frequency_hz",
                    frequency.map_or(Node::Null, Node::Float),
                ))),
            ),
            ("shutdown".to_string(), shutdown_level.node(None)),
            ("silence".to_string(), silence_result.node()),
        ];
        channel_nodes.push((name.to_string(), Node::Object(entries)));
    }

    let gain_db = match (frequencies[1], frequencies[2]) {
        (Some(_), Some(_)) => {
            if steady_rms[1] <= 0.0 || steady_rms[2] <= 0.0 {
                return Err("math domain error".into());
            }
            Some(20.0 * (steady_rms[2].log10() - steady_rms[1].log10()))
        }
        _ => None,
    };

    let window_bounds = [
        ("baseline", "baseline", baseline),
        ("startup", "startup", (baseline.1, steady.0)),
        ("steady", "steady", steady),
        ("shutdown", "shutdown", shutdown),
    ];
    let mut window_nodes = Vec::new();
    for (name, _, bounds) in window_bounds {
        let rows = match name {
            "baseline" => &windows.baseline,
            "startup" => &windows.startup,
            "steady" => &windows.steady,
            _ => &windows.shutdown,
        };
        let max_gap = rows
            .windows(2)
            .map(|pair| pair[1].0 - pair[0].0)
            .fold(f64::NEG_INFINITY, f64::max);
        window_nodes.push((
            name.to_string(),
            Node::object([
                (
                    "bounds_s",
                    Node::Array(vec![Node::Float(bounds.0), Node::Float(bounds.1)]),
                ),
                ("samples", Node::UInt(rows.len() as u64)),
                ("first_sample_s", Node::Float(rows[0].0)),
                ("last_sample_s", Node::Float(rows[rows.len() - 1].0)),
                ("max_sample_gap_s", Node::Float(max_gap)),
            ]),
        ));
    }

    let stereo_silence = silence(
        &windows.shutdown,
        &[1, 2],
        &references,
        silence_v,
        silence_hold_s,
        shutdown.0,
    );
    Ok(Node::object([
        ("windows", Node::Object(window_nodes)),
        ("silence_threshold_v", Node::Float(silence_v)),
        ("silence_hold_s", Node::Float(silence_hold_s)),
        ("channels", Node::Object(channel_nodes)),
        (
            "right_minus_left_db",
            gain_db.map_or(Node::Null, Node::Float),
        ),
        ("stereo_silence", stereo_silence.node()),
    ]))
}

const USAGE: &str = "usage: measure-tone <capture> --baseline START END --steady START END \
--shutdown START END --silence-v V --silence-hold-s SECONDS";

fn parse_float_option(name: &str, value: &str) -> Result<f64, ()> {
    match value.parse::<f64>() {
        Ok(number) => Ok(number),
        Err(_) => {
            eprintln!("measure-tone: argument {name}: invalid float value: {value:?}");
            Err(())
        }
    }
}

pub fn cli(args: &[String]) -> i32 {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        println!("{USAGE}");
        return 0;
    }
    let mut capture: Option<String> = None;
    let mut baseline: Option<(f64, f64)> = None;
    let mut steady: Option<(f64, f64)> = None;
    let mut shutdown: Option<(f64, f64)> = None;
    let mut silence_v: Option<f64> = None;
    let mut silence_hold: Option<f64> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        let pair_option = match arg.as_str() {
            "--baseline" => Some("baseline"),
            "--steady" => Some("steady"),
            "--shutdown" => Some("shutdown"),
            _ => None,
        };
        if let Some(name) = pair_option {
            let Some(first) = args.get(index + 1) else {
                eprintln!("measure-tone: argument --{name}: expected 2 arguments");
                return 2;
            };
            let Some(second) = args.get(index + 2) else {
                eprintln!("measure-tone: argument --{name}: expected 2 arguments");
                return 2;
            };
            let begin = match parse_float_option(&format!("--{name}"), first) {
                Ok(value) => value,
                Err(()) => return 2,
            };
            let finish = match parse_float_option(&format!("--{name}"), second) {
                Ok(value) => value,
                Err(()) => return 2,
            };
            match name {
                "baseline" => baseline = Some((begin, finish)),
                "steady" => steady = Some((begin, finish)),
                _ => shutdown = Some((begin, finish)),
            }
            index += 3;
            continue;
        }
        let scalar_option = if arg == "--silence-v" || arg.starts_with("--silence-v=") {
            Some(("--silence-v", arg.strip_prefix("--silence-v=")))
        } else if arg == "--silence-hold-s" || arg.starts_with("--silence-hold-s=") {
            Some(("--silence-hold-s", arg.strip_prefix("--silence-hold-s=")))
        } else {
            None
        };
        if let Some((name, inline)) = scalar_option {
            let value = if let Some(value) = inline {
                value.to_string()
            } else {
                index += 1;
                match args.get(index) {
                    Some(value) => value.clone(),
                    None => {
                        eprintln!("measure-tone: argument {name}: expected one argument");
                        return 2;
                    }
                }
            };
            let number = match parse_float_option(name, &value) {
                Ok(value) => value,
                Err(()) => return 2,
            };
            if name == "--silence-v" {
                silence_v = Some(number);
            } else {
                silence_hold = Some(number);
            }
            index += 1;
            continue;
        }
        if arg.starts_with('-') && arg != "-" {
            eprintln!("measure-tone: unrecognized argument {arg}");
            return 2;
        }
        if capture.is_none() {
            capture = Some(arg.clone());
        } else {
            eprintln!("measure-tone: unexpected positional argument {arg}");
            return 2;
        }
        index += 1;
    }
    let Some(capture) = capture else {
        eprintln!("measure-tone: error: the following arguments are required: capture");
        return 2;
    };
    let Some(baseline) = baseline else {
        eprintln!("measure-tone: error: the following arguments are required: --baseline");
        return 2;
    };
    let Some(steady) = steady else {
        eprintln!("measure-tone: error: the following arguments are required: --steady");
        return 2;
    };
    let Some(shutdown) = shutdown else {
        eprintln!("measure-tone: error: the following arguments are required: --shutdown");
        return 2;
    };
    let Some(silence_v) = silence_v else {
        eprintln!("measure-tone: error: the following arguments are required: --silence-v");
        return 2;
    };
    let Some(silence_hold) = silence_hold else {
        eprintln!("measure-tone: error: the following arguments are required: --silence-hold-s");
        return 2;
    };
    let bytes = match fs::read(&capture) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("measure-tone: error: {capture}: {error}");
            return 2;
        }
    };
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("measure-tone: error: {error}");
            return 2;
        }
    };
    let samples = match read_capture(&text) {
        Ok(samples) => samples,
        Err(message) => {
            eprintln!("measure-tone: error: {message}");
            return 2;
        }
    };
    let report = match analyze(
        &samples,
        baseline,
        steady,
        shutdown,
        silence_v,
        silence_hold,
    ) {
        Ok(report) => report,
        Err(message) => {
            eprintln!("measure-tone: error: {message}");
            return 2;
        }
    };
    match json::pretty(&report, 0) {
        Ok(text) => {
            println!("{text}");
            0
        }
        Err(message) => {
            eprintln!("measure-tone: error: {message}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Value;

    const BASELINE: (f64, f64) = (-0.003, -0.002);
    const STEADY: (f64, f64) = (0.0, 0.00799);
    const SHUTDOWN: (f64, f64) = (0.008, 0.012);
    const THRESHOLD: f64 = 0.002;
    const HOLD: f64 = 0.001;

    fn capture(right_amplitude: f64, late_spike: bool, jitter: bool) -> Vec<Sample> {
        let mut rows = Vec::new();
        for index in -300..=1200 {
            let mut time = index as f64 / 100_000.0;
            if jitter && index > 0 && index < 799 {
                time += 0.000002 * (index as f64).sin();
            }
            let mut left = 0.02;
            let mut right = -0.01;
            if index == -100 {
                left -= 0.35;
                right += 0.22;
            }
            if (0..800).contains(&index) {
                let phase = std::f64::consts::TAU * 1000.0 * time;
                left += 0.005 + 0.3 * phase.sin();
                right += right_amplitude * phase.cos();
            }
            if index == 810 {
                left += 0.45;
            }
            if index == 840 {
                right -= 0.18;
            }
            if late_spike && index == 1150 {
                right += 0.01;
            }
            rows.push((time, left, right));
        }
        rows
    }

    fn report_with(
        rows: &[Sample],
        baseline: (f64, f64),
        steady: (f64, f64),
        shutdown: (f64, f64),
        threshold: f64,
        hold: f64,
    ) -> Result<Value, String> {
        let node = analyze(rows, baseline, steady, shutdown, threshold, hold)?;
        let text = json::pretty(&node, 0)?;
        json::parse(&text)
    }

    fn report(right_amplitude: f64, late_spike: bool, jitter: bool) -> Value {
        let rows = capture(right_amplitude, late_spike, jitter);
        report_with(&rows, BASELINE, STEADY, SHUTDOWN, THRESHOLD, HOLD).unwrap()
    }

    fn number(value: &Value) -> f64 {
        value.as_f64().expect("number")
    }

    fn assert_close(actual: f64, expected: f64, epsilon: f64) {
        assert!(
            (actual - expected).abs() <= epsilon,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn stereo_dc_frequency_amplitude_transients_and_settling() {
        let result = report(0.15, false, false);
        let left = &result.get("channels").unwrap().get("left").unwrap();
        let right = &result.get("channels").unwrap().get("right").unwrap();
        assert_eq!(
            number(
                result
                    .get("windows")
                    .unwrap()
                    .get("steady")
                    .unwrap()
                    .get("samples")
                    .unwrap()
            ),
            800.0
        );
        assert_close(
            number(left.get("baseline").unwrap().get("dc_v").unwrap()),
            0.02,
            1e-9,
        );
        assert_close(
            number(left.get("steady").unwrap().get("dc_v").unwrap()),
            0.025,
            1e-9,
        );
        assert_close(
            number(right.get("steady").unwrap().get("dc_v").unwrap()),
            -0.01,
            1e-9,
        );
        assert_close(
            number(left.get("steady").unwrap().get("frequency_hz").unwrap()),
            1000.0,
            1e-4,
        );
        assert_close(
            number(right.get("steady").unwrap().get("frequency_hz").unwrap()),
            1000.0,
            1e-4,
        );
        assert_close(
            number(left.get("steady").unwrap().get("peak_to_peak_v").unwrap()),
            0.6,
            1e-6,
        );
        assert_close(
            number(right.get("steady").unwrap().get("ac_rms_v").unwrap()),
            0.15 / 2.0f64.sqrt(),
            1e-6,
        );
        assert_close(
            number(result.get("right_minus_left_db").unwrap()),
            20.0 * 0.5f64.log10(),
            1e-6,
        );
        assert_close(
            number(
                left.get("startup")
                    .unwrap()
                    .get("min_from_baseline_v")
                    .unwrap(),
            ),
            -0.35,
            1e-9,
        );
        assert_eq!(
            number(left.get("startup").unwrap().get("peak_time_s").unwrap()),
            -0.001
        );
        assert_close(
            number(
                right
                    .get("startup")
                    .unwrap()
                    .get("max_from_baseline_v")
                    .unwrap(),
            ),
            0.22,
            1e-9,
        );
        assert_close(
            number(
                left.get("shutdown")
                    .unwrap()
                    .get("peak_abs_from_baseline_v")
                    .unwrap(),
            ),
            0.45,
            1e-9,
        );
        assert_eq!(
            number(left.get("silence").unwrap().get("settled_at_s").unwrap()),
            0.00811
        );
        assert_eq!(
            number(right.get("silence").unwrap().get("settled_at_s").unwrap()),
            0.00841
        );
        assert_eq!(
            result
                .get("stereo_silence")
                .unwrap()
                .get("returned")
                .unwrap()
                .as_bool(),
            Some(true)
        );
        assert_close(
            number(
                result
                    .get("stereo_silence")
                    .unwrap()
                    .get("settle_delay_s")
                    .unwrap(),
            ),
            0.00041,
            1e-9,
        );
    }

    #[test]
    fn jittered_timestamps_use_actual_time_for_frequency() {
        let result = report(0.15, false, true);
        for channel in result
            .get("channels")
            .unwrap()
            .as_object()
            .unwrap()
            .values()
        {
            assert_close(
                number(channel.get("steady").unwrap().get("frequency_hz").unwrap()),
                1000.0,
                0.05,
            );
        }
        assert!(
            number(
                result
                    .get("windows")
                    .unwrap()
                    .get("steady")
                    .unwrap()
                    .get("max_sample_gap_s")
                    .unwrap()
            ) > 1e-5
        );
    }

    #[test]
    fn late_excursion_restarts_hold() {
        let result = report(0.15, true, false);
        assert_eq!(
            result
                .get("channels")
                .unwrap()
                .get("left")
                .unwrap()
                .get("silence")
                .unwrap()
                .get("returned")
                .unwrap()
                .as_bool(),
            Some(true)
        );
        assert_eq!(
            result
                .get("channels")
                .unwrap()
                .get("right")
                .unwrap()
                .get("silence")
                .unwrap()
                .get("returned")
                .unwrap()
                .as_bool(),
            Some(false)
        );
        assert_eq!(
            result
                .get("stereo_silence")
                .unwrap()
                .get("returned")
                .unwrap()
                .as_bool(),
            Some(false)
        );
        assert_eq!(
            result
                .get("stereo_silence")
                .unwrap()
                .get("settle_delay_s")
                .unwrap(),
            &Value::Null
        );
        assert_close(
            number(
                result
                    .get("stereo_silence")
                    .unwrap()
                    .get("quiet_tail_s")
                    .unwrap(),
            ),
            0.00049,
            1e-9,
        );
    }

    #[test]
    fn persistent_dc_after_shutdown_and_flat_steady_channel() {
        let rows: Vec<Sample> = capture(0.0, false, false)
            .into_iter()
            .map(|(time, left, right)| {
                (time, left, right + if time >= 0.008 { 0.006 } else { 0.0 })
            })
            .collect();
        let result = report_with(&rows, BASELINE, STEADY, SHUTDOWN, THRESHOLD, HOLD).unwrap();
        assert_eq!(
            result
                .get("channels")
                .unwrap()
                .get("right")
                .unwrap()
                .get("steady")
                .unwrap()
                .get("frequency_hz")
                .unwrap(),
            &Value::Null
        );
        assert_eq!(result.get("right_minus_left_db").unwrap(), &Value::Null);
        assert_eq!(
            result
                .get("stereo_silence")
                .unwrap()
                .get("returned")
                .unwrap()
                .as_bool(),
            Some(false)
        );
        assert_eq!(
            number(
                result
                    .get("stereo_silence")
                    .unwrap()
                    .get("quiet_tail_s")
                    .unwrap()
            ),
            0.0
        );
    }

    #[test]
    fn invalid_csv() {
        for (body, message) in [
            ("time_s,left_v,left_v\n", "header"),
            ("time_s,left_v,right_v\n0,1\n", "three finite numbers"),
            ("time_s,left_v,right_v\n0,1,nan\n", "three finite numbers"),
            (
                "time_s,left_v,right_v\n0,1,2\n0,1,2\n",
                "strictly increasing",
            ),
            (
                "time_s,left_v,right_v\n0,1,2\n-1,1,2\n",
                "strictly increasing",
            ),
            ("time_s,left_v,right_v\n0,1,2\n", "at least two"),
        ] {
            let error = read_capture(body).unwrap_err();
            assert!(error.contains(message), "expected {message:?} in {error:?}");
        }
    }

    #[test]
    fn invalid_windows_and_thresholds() {
        let rows = capture(0.15, false, false);
        for (baseline, steady, shutdown, threshold, hold, message) in [
            (
                (-1.0, -0.002),
                STEADY,
                SHUTDOWN,
                THRESHOLD,
                HOLD,
                "within the capture",
            ),
            (
                BASELINE,
                STEADY,
                (0.007, 0.012),
                THRESHOLD,
                HOLD,
                "disjoint",
            ),
            (
                BASELINE,
                (0.0, 0.000001),
                SHUTDOWN,
                THRESHOLD,
                HOLD,
                "steady window",
            ),
            (
                (-0.003, -0.00001),
                STEADY,
                SHUTDOWN,
                THRESHOLD,
                HOLD,
                "startup window",
            ),
            (
                BASELINE,
                STEADY,
                SHUTDOWN,
                f64::INFINITY,
                HOLD,
                "silence threshold",
            ),
            (BASELINE, STEADY, SHUTDOWN, THRESHOLD, 0.0, "silence hold"),
        ] {
            let error = analyze(&rows, baseline, steady, shutdown, threshold, hold).unwrap_err();
            assert!(error.contains(message), "expected {message:?} in {error:?}");
        }
    }
}
