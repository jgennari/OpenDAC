//! Verify a TXL2/TXR2 or reference PCM burst in an offline logic capture.

use crate::csv::Reader;
use std::fs;
use std::path::{Path, PathBuf};

pub const BLOCK_COUNTS: [usize; 3] = [480, 401, 463];
pub const SILENT_FRAMES: usize = 480;
pub const SLOT_BITS: usize = 32;
pub const FRAME_BITS: usize = 2 * SLOT_BITS;
pub const COLUMNS: [&str; 4] = ["time_s", "bclk", "lrck", "data"];

pub type Samples = Vec<(f64, u8)>;
pub type Boundaries = Vec<Boundary>;
pub type Decoded = (Vec<(u32, u32)>, Vec<Boundary>, usize);

pub fn bench_frames() -> Vec<(u32, u32)> {
    let mut frames = Vec::new();
    for (slot, count) in BLOCK_COUNTS.iter().copied().enumerate() {
        let slot = slot as u32 + 1;
        for position in 1..=count as u32 {
            let tag = (slot << 20) | (position << 8);
            frames.push((tag, tag | 0x8000_0000));
        }
    }
    frames
}

pub fn reference_frames(path: &Path) -> Result<Vec<(u32, u32)>, String> {
    let raw = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if raw.is_empty() || raw.len() % 8 != 0 {
        return Err("reference must contain whole 8-byte stereo frames".into());
    }
    let mut frames = Vec::with_capacity(raw.len() / 8);
    for chunk in raw.chunks_exact(8) {
        let left = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        let right = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
        frames.push((left, right));
    }
    Ok(frames)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Boundary {
    pub index: isize,
    pub channel: u8,
    pub time: Option<f64>,
}

fn format_g(value: f64, precision: usize) -> String {
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0".into()
        } else {
            "0".into()
        };
    }
    let sign = if value.is_sign_negative() { "-" } else { "" };
    let abs = value.abs();
    let scientific = format!("{:.*e}", precision.saturating_sub(1), abs);
    let (mantissa, exponent_text) = scientific
        .split_once('e')
        .expect("scientific formatting includes exponent");
    let exponent: i32 = exponent_text.parse().expect("exponent parses");
    let digits: String = mantissa.chars().filter(|ch| *ch != '.').collect();
    if exponent < -4 || exponent >= precision as i32 {
        let trimmed = digits.trim_end_matches('0');
        let mut out = String::from(sign);
        out.push(trimmed.chars().next().unwrap_or('0'));
        let fraction = &trimmed[trimmed.len().min(1)..];
        if !fraction.is_empty() {
            out.push('.');
            out.push_str(fraction);
        }
        out.push('e');
        out.push(if exponent < 0 { '-' } else { '+' });
        out.push_str(&format!("{:02}", exponent.unsigned_abs()));
        out
    } else if exponent >= 0 {
        let point = exponent as usize + 1;
        let mut integer = digits[..digits.len().min(point)].to_string();
        if integer.len() < point {
            integer.push_str(&"0".repeat(point - integer.len()));
        }
        let fraction = if digits.len() > point {
            digits[point..].trim_end_matches('0')
        } else {
            ""
        };
        if fraction.is_empty() {
            format!("{sign}{integer}")
        } else {
            format!("{sign}{integer}.{fraction}")
        }
    } else {
        let zeros = (-exponent - 1) as usize;
        let fraction = format!("{}{}", "0".repeat(zeros), digits);
        let fraction = fraction.trim_end_matches('0');
        if fraction.is_empty() {
            format!("{sign}0")
        } else {
            format!("{sign}0.{fraction}")
        }
    }
}

pub fn read_edges(path: &Path) -> Result<(Samples, Boundaries), String> {
    let bytes = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let text = String::from_utf8(bytes).map_err(|error| format!("{error}"))?;
    let mut reader = Reader::new(&text);
    let header_record = reader.next_record()?;
    let header: Vec<String> = match header_record {
        Some(record) => record
            .fields
            .into_iter()
            .map(|name| name.trim().to_string())
            .collect(),
        None => Vec::new(),
    };
    let expected: std::collections::BTreeSet<&str> = COLUMNS.iter().copied().collect();
    let actual: std::collections::BTreeSet<&str> = header.iter().map(String::as_str).collect();
    if header.len() != COLUMNS.len() || actual != expected {
        return Err("CSV header must contain time_s,bclk,lrck,data".into());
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

    let mut samples: Vec<(f64, u8)> = Vec::new();
    let mut boundaries: Vec<Boundary> = Vec::new();
    let mut previous: Option<(f64, u8, u8, u8)> = None;
    let mut ws_edge: Option<f64> = None;
    while let Some(record) = reader.next_record()? {
        if record.fields.is_empty() {
            continue;
        }
        let parsed = (|| -> Result<(f64, u8, u8, u8), ()> {
            if record.fields.len() != COLUMNS.len() {
                return Err(());
            }
            let values: Vec<&str> = order
                .iter()
                .map(|&index| record.fields[index].trim())
                .collect();
            let time: f64 = values[0].parse().map_err(|_| ())?;
            if !time.is_finite()
                || !matches!(values[1], "0" | "1")
                || !matches!(values[2], "0" | "1")
                || !matches!(values[3], "0" | "1")
            {
                return Err(());
            }
            Ok((
                time,
                values[1].parse().map_err(|_| ())?,
                values[2].parse().map_err(|_| ())?,
                values[3].parse().map_err(|_| ())?,
            ))
        })();
        let (time, bclk, lrck, data) = match parsed {
            Ok(values) => values,
            Err(()) => {
                return Err(format!(
                    "CSV line {}: invalid time or logic levels",
                    record.line
                ));
            }
        };
        if let Some((prev_time, prev_bclk, prev_lrck, prev_data)) = previous {
            if time <= prev_time {
                return Err(format!(
                    "CSV line {}: timestamps must increase",
                    record.line
                ));
            }
            if lrck != prev_lrck {
                if ws_edge.is_some() {
                    return Err(format!(
                        "{} s: multiple LRCK edges between BCLK samples",
                        format_g(time, 9)
                    ));
                }
                ws_edge = Some(time);
            }
            if bclk > prev_bclk {
                if lrck != prev_lrck || data != prev_data {
                    return Err(format!(
                        "{} s: LRCK/data changes at BCLK sample edge",
                        format_g(time, 9)
                    ));
                }
                if let Some(edge) = ws_edge {
                    boundaries.push(Boundary {
                        index: samples.len() as isize,
                        channel: lrck,
                        time: Some(edge),
                    });
                    ws_edge = None;
                }
                samples.push((time, data));
            }
        }
        previous = Some((time, bclk, lrck, data));
    }
    Ok((samples, boundaries))
}

pub fn clock_rate(
    times: &[f64],
    nominal: f64,
    name: &str,
    rate_tolerance: f64,
    period_tolerance: f64,
) -> Result<f64, String> {
    if times.len() < 2 {
        return Err(format!("too few {name} edges to measure rate"));
    }
    let period = 1.0 / nominal;
    for window in times.windows(2) {
        let start = window[0];
        let end = window[1];
        let width = end - start;
        if (width / period - 1.0).abs() > period_tolerance {
            return Err(format!(
                "{name} gap or short period at {} s: {:.1} ns, expected {:.1} ns",
                format_g(end, 9),
                width * 1e9,
                period * 1e9
            ));
        }
    }
    let measured = (times.len() - 1) as f64 / (times[times.len() - 1] - times[0]);
    if (measured / nominal - 1.0).abs() > rate_tolerance {
        return Err(format!(
            "{name} rate {measured:.3} Hz, expected {nominal} Hz"
        ));
    }
    Ok(measured)
}

pub fn decode(samples: &[(f64, u8)], boundaries: &[Boundary]) -> Result<Decoded, String> {
    if boundaries.is_empty() {
        return Err("no sampled LRCK transitions".into());
    }
    let mut bounds = boundaries.to_vec();
    let first = bounds[0].index;
    let first_channel = bounds[0].channel;
    if first > SLOT_BITS as isize {
        return Err("missing LRCK transition at start of burst".into());
    }
    if first >= SLOT_BITS as isize - 1 && first_channel == 1 {
        bounds.insert(
            0,
            Boundary {
                index: first - SLOT_BITS as isize,
                channel: 0,
                time: None,
            },
        );
    }

    let mut words: Vec<u32> = Vec::new();
    for pair in bounds.windows(2) {
        let start = pair[0].index;
        let end = pair[1].index;
        let channel = pair[0].channel;
        if end - start != SLOT_BITS as isize {
            let time = samples
                .get(end as usize)
                .map(|sample| sample.0)
                .unwrap_or(f64::NAN);
            return Err(format!(
                "{} s: LRCK slot has {} BCLK cycles, expected 32",
                format_g(time, 9),
                end - start
            ));
        }
        if channel != (words.len() % 2) as u8 {
            return Err("first complete slot must be left (LRCK low)".into());
        }
        let mut word = 0u32;
        let first_bit = start + 1;
        if first_bit < 0 {
            return Err("missing LRCK transition at start of burst".into());
        }
        for index in first_bit..=end {
            let bit = samples[index as usize].1 as u32;
            word = (word << 1) | bit;
        }
        words.push(word);
    }

    let last = bounds[bounds.len() - 1].index;
    let trailing = samples.len() as isize - 1 - last;
    if trailing >= SLOT_BITS as isize {
        return Err("missing LRCK transition at end of burst".into());
    }
    if !words.len().is_multiple_of(2) {
        return Err("incomplete stereo frame at end of burst".into());
    }
    let frames: Vec<(u32, u32)> = words
        .chunks_exact(2)
        .map(|pair| (pair[0], pair[1]))
        .collect();
    let trailing = usize::try_from(trailing).unwrap_or(0);
    Ok((frames, bounds, trailing))
}

pub fn verify(
    path: &Path,
    rate: u32,
    source: &[(u32, u32)],
    silent_frames: usize,
    rate_tolerance: f64,
    period_tolerance: f64,
) -> Result<(f64, f64, usize), String> {
    let (samples, boundaries) = read_edges(path)?;
    let (frames, boundaries, trailing) = decode(&samples, &boundaries)?;
    let mut expected = source.to_vec();
    expected.extend(std::iter::repeat_n((0, 0), silent_frames));
    for (index, (actual, wanted)) in frames.iter().zip(expected.iter()).enumerate() {
        if actual != wanted {
            let sample_index = boundaries[index * 2].index + 1;
            let time = samples[sample_index as usize].0;
            let region = if index < source.len() {
                "source"
            } else {
                "silent tail"
            };
            return Err(format!(
                "{region} frame {} at {} s: got L/R {:08x}/{:08x}, expected {:08x}/{:08x}",
                index + 1,
                format_g(time, 9),
                actual.0,
                actual.1,
                wanted.0,
                wanted.1
            ));
        }
    }
    if frames.len() != expected.len() {
        return Err(format!(
            "decoded {} stereo frames, expected {} ({} source + {} silent)",
            frames.len(),
            expected.len(),
            source.len(),
            silent_frames
        ));
    }

    let bclk_times: Vec<f64> = samples.iter().map(|sample| sample.0).collect();
    let bclk = clock_rate(
        &bclk_times,
        (rate * FRAME_BITS as u32) as f64,
        "BCLK",
        rate_tolerance,
        period_tolerance,
    )?;
    let lrck_times: Vec<f64> = boundaries
        .iter()
        .filter_map(|boundary| boundary.time)
        .collect();
    let lrck = clock_rate(
        &lrck_times,
        (rate * 2) as f64,
        "LRCK half-cycle",
        rate_tolerance,
        period_tolerance,
    )? / 2.0;
    Ok((bclk, lrck, trailing))
}

const USAGE: &str = "usage: check-i2s-capture <capture> --rate 88200|96000 \
[--pcm FILE] [--silent-frames N] [--rate-tolerance-pct PCT] [--period-tolerance-pct PCT]";

pub fn cli(args: &[String]) -> i32 {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        println!("{USAGE}");
        return 0;
    }
    let mut capture: Option<PathBuf> = None;
    let mut rate: Option<u32> = None;
    let mut pcm: Option<PathBuf> = None;
    let mut silent_frames: i64 = SILENT_FRAMES as i64;
    let mut rate_tolerance_pct: f64 = 1.0;
    let mut period_tolerance_pct: f64 = 20.0;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value)),
            _ => (arg.as_str(), None),
        };
        let mut value = || -> Result<String, ()> {
            if let Some(value) = inline {
                return Ok(value.to_string());
            }
            index += 1;
            match args.get(index) {
                Some(value) => Ok(value.clone()),
                None => {
                    eprintln!("check-i2s-capture: argument {name}: expected one argument");
                    Err(())
                }
            }
        };
        match name {
            "--rate" => {
                let raw = match value() {
                    Ok(value) => value,
                    Err(()) => return 2,
                };
                match raw.parse::<u32>() {
                    Ok(number) if number == 88200 || number == 96000 => rate = Some(number),
                    _ => {
                        eprintln!(
                            "check-i2s-capture: argument --rate: invalid choice: {raw:?} (choose from 88200, 96000)"
                        );
                        return 2;
                    }
                }
            }
            "--pcm" => {
                let raw = match value() {
                    Ok(value) => value,
                    Err(()) => return 2,
                };
                pcm = Some(PathBuf::from(raw));
            }
            "--silent-frames" => {
                let raw = match value() {
                    Ok(value) => value,
                    Err(()) => return 2,
                };
                match raw.parse::<i64>() {
                    Ok(number) => silent_frames = number,
                    Err(_) => {
                        eprintln!(
                            "check-i2s-capture: argument --silent-frames: invalid int value: {raw:?}"
                        );
                        return 2;
                    }
                }
            }
            "--rate-tolerance-pct" => {
                let raw = match value() {
                    Ok(value) => value,
                    Err(()) => return 2,
                };
                match raw.parse::<f64>() {
                    Ok(number) => rate_tolerance_pct = number,
                    Err(_) => {
                        eprintln!(
                            "check-i2s-capture: argument --rate-tolerance-pct: invalid float value: {raw:?}"
                        );
                        return 2;
                    }
                }
            }
            "--period-tolerance-pct" => {
                let raw = match value() {
                    Ok(value) => value,
                    Err(()) => return 2,
                };
                match raw.parse::<f64>() {
                    Ok(number) => period_tolerance_pct = number,
                    Err(_) => {
                        eprintln!(
                            "check-i2s-capture: argument --period-tolerance-pct: invalid float value: {raw:?}"
                        );
                        return 2;
                    }
                }
            }
            _ if arg.starts_with('-') && arg != "-" => {
                eprintln!("check-i2s-capture: unrecognized argument {arg}");
                return 2;
            }
            _ => {
                if capture.is_none() {
                    capture = Some(PathBuf::from(arg));
                } else {
                    eprintln!("check-i2s-capture: unexpected positional argument {arg}");
                    return 2;
                }
            }
        }
        index += 1;
    }
    let Some(capture) = capture else {
        eprintln!("check-i2s-capture: error: the following arguments are required: capture");
        return 2;
    };
    let Some(rate) = rate else {
        eprintln!("check-i2s-capture: error: the following arguments are required: --rate");
        return 2;
    };
    if silent_frames < 0 || (pcm.is_none() && silent_frames != SILENT_FRAMES as i64) {
        eprintln!(
            "check-i2s-capture: error: --silent-frames must be nonnegative and requires --pcm for nondefault values"
        );
        return 2;
    }
    if !(0.0 < rate_tolerance_pct
        && rate_tolerance_pct < 50.0
        && 0.0 < period_tolerance_pct
        && period_tolerance_pct < 50.0)
    {
        eprintln!(
            "check-i2s-capture: error: timing tolerances must be greater than 0 and less than 50 percent"
        );
        return 2;
    }
    let source = match &pcm {
        Some(path) => reference_frames(path),
        None => Ok(bench_frames()),
    };
    let source = match source {
        Ok(source) => source,
        Err(error) => {
            eprintln!("FAIL: {error}");
            return 1;
        }
    };
    match verify(
        &capture,
        rate,
        &source,
        silent_frames as usize,
        rate_tolerance_pct / 100.0,
        period_tolerance_pct / 100.0,
    ) {
        Ok((bclk, lrck, trailing)) => {
            println!(
                "PASS: {} source + {} silent stereo frames, BCLK {bclk:.3} Hz, LRCK {lrck:.3} Hz, {} trailing BCLK samples beyond final LSB",
                source.len(),
                silent_frames,
                trailing
            );
            0
        }
        Err(error) => {
            eprintln!("FAIL: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::unique_temp_dir;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = unique_temp_dir(&std::env::temp_dir(), name).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn capture_rows(
        frames: &[(u32, u32)],
        rate: u32,
        initial_left: bool,
        delay: bool,
        gap_at: Option<usize>,
    ) -> String {
        let channel_bits: Vec<String> = frames
            .iter()
            .flat_map(|pair| [pair.0, pair.1])
            .map(|word| format!("{word:032b}"))
            .collect();
        let joined = channel_bits.concat();
        let serial = if delay {
            format!("0{joined}")
        } else {
            format!("{joined}0")
        };
        let period = 1.0 / (rate as f64 * 64.0);
        let mut offset = period;
        let mut out = format!("0,1,{},0\n", if initial_left { 0 } else { 1 });
        for (cycle, data) in serial.chars().enumerate() {
            if Some(cycle) == gap_at {
                offset += period;
            }
            let ws = (cycle / 32) % 2;
            let falling = ((offset + cycle as f64 * period) * 1e9).round_ties_even() / 1e9;
            let rising = ((offset + (cycle as f64 + 0.5) * period) * 1e9).round_ties_even() / 1e9;
            out.push_str(&format!("{falling:.9},0,{ws},{data}\n"));
            out.push_str(&format!("{rising:.9},1,{ws},{data}\n"));
        }
        out
    }

    fn write_capture(
        path: &Path,
        frames: &[(u32, u32)],
        rate: u32,
        initial_left: bool,
        delay: bool,
        gap_at: Option<usize>,
    ) {
        let text = format!(
            "time_s,bclk,lrck,data\n{}",
            capture_rows(frames, rate, initial_left, delay, gap_at)
        );
        fs::write(path, text).unwrap();
    }

    #[test]
    fn firmware_markers_both_rates() {
        let source = bench_frames();
        assert_eq!(source.len(), 1344);
        for (frame, tag) in [
            (0, 0x0010_0100u32),
            (479, 0x0011_E000),
            (480, 0x0020_0100),
            (880, 0x0021_9100),
            (881, 0x0030_0100),
            (1343, 0x0031_CF00),
        ] {
            assert_eq!(source[frame], (tag, tag + 0x8000_0000));
        }
        let temp = TempDir::new("i2s-markers-");
        let csv = temp.0.join("edges.csv");
        let mut frames = source.clone();
        frames.extend(std::iter::repeat_n((0, 0), 480));
        for rate in [88200, 96000] {
            write_capture(&csv, &frames, rate, false, true, None);
            let (bclk, lrck, trailing) = verify(&csv, rate, &source, 480, 0.01, 0.20).unwrap();
            assert!((bclk - rate as f64 * 64.0).abs() <= 2.0);
            assert!((lrck - rate as f64).abs() <= 0.03);
            assert_eq!(trailing, 0);
        }
    }

    #[test]
    fn initial_lrck_already_left_and_last_lsb() {
        let temp = TempDir::new("i2s-initial-");
        let csv = temp.0.join("edges.csv");
        let source = vec![(0x8170_2345, 0xFE08_6511), (0x10D9_E001, 0xE000_223B)];
        write_capture(&csv, &source, 96000, true, true, None);
        verify(&csv, 96000, &source, 0, 0.01, 0.20).unwrap();
        let text = fs::read_to_string(&csv).unwrap();
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        fs::write(&csv, lines[..lines.len() - 1].concat()).unwrap();
        let error = verify(&csv, 96000, &source, 0, 0.01, 0.20).unwrap_err();
        assert!(error.contains("incomplete stereo frame"), "{error}");
        let mut trimmed = Vec::new();
        trimmed.extend_from_slice(&lines[..2]);
        trimmed.extend_from_slice(&lines[4..]);
        fs::write(&csv, trimmed.concat()).unwrap();
        verify(&csv, 96000, &source, 0, 0.01, 0.20).unwrap();
    }

    #[test]
    fn sequence_channels_and_silent_tail() {
        let source = vec![(0x8170_2345, 0xFE08_6511), (0x10D9_E001, 0xE000_223B)];
        let frames = [source[0], source[1], (0, 0), (0, 0)];
        let cases: Vec<(Vec<(u32, u32)>, &str)> = vec![
            (
                vec![(source[0].1, source[0].0), frames[1], frames[2], frames[3]],
                "source frame 1",
            ),
            (
                vec![source[0], source[0], frames[2], frames[3]],
                "source frame 2",
            ),
            (frames[1..].to_vec(), "source frame 1"),
            (
                vec![frames[0], frames[1], frames[2], (0, 1)],
                "silent tail frame 4",
            ),
            (frames[..3].to_vec(), "decoded 3 stereo frames"),
            (
                vec![frames[0], frames[1], frames[2], frames[3], (0, 0)],
                "decoded 5 stereo frames",
            ),
        ];
        let temp = TempDir::new("i2s-sequence-");
        let csv = temp.0.join("edges.csv");
        for (case, message) in cases {
            write_capture(&csv, &case, 96000, false, true, None);
            let error = verify(&csv, 96000, &source, 2, 0.01, 0.20).unwrap_err();
            assert!(error.contains(message), "expected {message:?} in {error:?}");
        }
    }

    #[test]
    fn left_justified_is_rejected() {
        let temp = TempDir::new("i2s-left-");
        let csv = temp.0.join("edges.csv");
        let source = vec![(0x8170_2345, 0xFE08_6511), (0x10D9_E001, 0xE000_223B)];
        let frames = [source[0], source[1], (0, 0), (0, 0)];
        write_capture(&csv, &frames, 96000, false, false, None);
        let error = verify(&csv, 96000, &source, 2, 0.01, 0.20).unwrap_err();
        assert!(error.contains("source frame 1"), "{error}");
    }

    #[test]
    fn gap_and_wrong_rate() {
        let temp = TempDir::new("i2s-gap-");
        let csv = temp.0.join("edges.csv");
        let source = vec![(0x8170_2345, 0xFE08_6511), (0x10D9_E001, 0xE000_223B)];
        let frames = vec![source[0], source[1], (0, 0), (0, 0)];
        write_capture(&csv, &frames, 96000, false, true, Some(128));
        let error = verify(&csv, 96000, &source, 2, 0.01, 0.20).unwrap_err();
        assert!(error.contains("BCLK gap"), "{error}");
        write_capture(&csv, &frames, 88200, false, true, None);
        let error = verify(&csv, 96000, &source, 2, 0.01, 0.20).unwrap_err();
        assert!(error.contains("BCLK rate"), "{error}");
    }

    #[test]
    fn missing_capture_clock_and_ambiguous_sample() {
        let temp = TempDir::new("i2s-clock-");
        let csv = temp.0.join("edges.csv");
        let source = vec![(0x8170_2345, 0xFE08_6511), (0x10D9_E001, 0xE000_223B)];
        let frames = vec![source[0], source[1], (0, 0), (0, 0)];
        write_capture(&csv, &frames, 96000, false, true, None);
        let text = fs::read_to_string(&csv).unwrap();
        let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
        let trimmed: String = lines[..20]
            .iter()
            .chain(lines[22..].iter())
            .cloned()
            .collect();
        fs::write(&csv, trimmed).unwrap();
        let error = verify(&csv, 96000, &source, 2, 0.01, 0.20).unwrap_err();
        assert!(error.contains("LRCK slot has 31"), "{error}");
        lines[4] = format!("{},0\n", lines[4].rsplit_once(',').unwrap().0);
        fs::write(&csv, lines.concat()).unwrap();
        let error = verify(&csv, 96000, &source, 2, 0.01, 0.20).unwrap_err();
        assert!(error.contains("changes at BCLK sample edge"), "{error}");
    }

    #[test]
    fn malformed_csv() {
        let temp = TempDir::new("i2s-malformed-");
        let csv = temp.0.join("edges.csv");
        let source = vec![(0x8170_2345, 0xFE08_6511), (0x10D9_E001, 0xE000_223B)];
        for (rows, message) in [
            ("1,0,0,0\n1,1,0,0\n", "timestamps must increase"),
            ("NaN,0,0,0\n", "invalid time"),
            ("1,0,X,0\n", "invalid time or logic levels"),
        ] {
            fs::write(&csv, format!("time_s,bclk,lrck,data\n{rows}")).unwrap();
            let error = verify(&csv, 96000, &source, 2, 0.01, 0.20).unwrap_err();
            assert!(error.contains(message), "expected {message:?} in {error:?}");
        }
    }

    #[test]
    fn reference_pcm_requires_whole_frames() {
        let temp = TempDir::new("i2s-pcm-");
        let pcm = temp.0.join("test.pcm");
        fs::write(&pcm, b"abc").unwrap();
        let error = reference_frames(&pcm).unwrap_err();
        assert!(error.contains("whole 8-byte"), "{error}");
        let bytes: Vec<u8> = [(0x8170_2345u32, 0xFE08_6511u32), (0x10D9_E001, 0xE000_223B)]
            .into_iter()
            .flat_map(|(left, right)| [left.to_le_bytes(), right.to_le_bytes()].concat())
            .collect();
        fs::write(&pcm, bytes).unwrap();
        assert_eq!(
            reference_frames(&pcm).unwrap(),
            vec![(0x8170_2345, 0xFE08_6511), (0x10D9_E001, 0xE000_223B)]
        );
    }

    #[test]
    fn general_format_matches_python_examples() {
        assert_eq!(format_g(0.008, 9), "0.008");
        assert_eq!(format_g(0.008110000000000001, 9), "0.00811");
        assert_eq!(format_g(1e-5, 9), "1e-05");
        assert_eq!(format_g(6144000.0, 9), "6144000");
        assert_eq!(format_g(-0.000001, 9), "-1e-06");
    }
}
