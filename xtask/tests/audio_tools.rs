//! Command-line coverage for the offline audio and bench analyzers.

use opendac_xtask::json;
use opendac_xtask::util::unique_temp_dir;
use std::f64::consts::TAU;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        Self(unique_temp_dir(&std::env::temp_dir(), name).unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn xtask(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_opendac-xtask"))
        .args(args)
        .output()
        .unwrap()
}

fn init_csv(fields: &[&str], rows: &[Vec<String>]) -> String {
    let mut text = String::new();
    text.push_str(&fields.join(","));
    text.push('\n');
    for row in rows {
        text.push_str(&row.join(","));
        text.push('\n');
    }
    text
}

fn power_rows() -> Vec<Vec<String>> {
    let raw = [
        [
            "mock", "1", "1", "stock", "build-a", "nano", "cell", "loop", "bench", "battery",
            "complete", "100",
        ],
        [
            "mock", "1", "2", "echolab", "build-b", "nano", "cell", "loop", "bench", "battery",
            "complete", "110",
        ],
        [
            "mock", "2", "2", "stock", "build-a", "nano", "cell", "loop", "bench", "battery",
            "complete", "100",
        ],
        [
            "mock", "2", "1", "opendac", "build-b", "nano", "cell", "loop", "bench", "battery",
            "complete", "87",
        ],
    ];
    raw.iter()
        .map(|row| row.iter().map(|value| (*value).to_string()).collect())
        .collect()
}

#[test]
fn power_bench_cli_labels_recorded_data_and_emits_no_partial_summary() {
    let temp = TempDir::new("xtask-power-cli-");
    let path = temp.0.join("bench.csv");
    let fields = [
        "source",
        "pair",
        "position",
        "firmware",
        "build_id",
        "device_id",
        "battery_id",
        "workload_id",
        "conditions_id",
        "supply",
        "status",
        "seconds",
    ];
    let mut recorded = power_rows();
    for row in &mut recorded {
        row[0] = "recorded".into();
    }
    fs::write(&path, init_csv(&fields, &recorded)).unwrap();
    let output = xtask(&[
        "bench-power",
        path.to_str().unwrap(),
        "--timeout-s",
        "200",
        "--pairs",
        "2",
    ]);
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("RECORDED DATA"), "{stdout}");

    let truncated = init_csv(&fields, &recorded[..recorded.len() - 1]);
    fs::write(&path, truncated).unwrap();
    let output = xtask(&[
        "bench-power",
        path.to_str().unwrap(),
        "--timeout-s",
        "200",
        "--pairs",
        "2",
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("incomplete campaign")
    );

    fs::write(&path, format!("{}\n\"unclosed\n", fields.join(","))).unwrap();
    let output = xtask(&[
        "bench-power",
        path.to_str().unwrap(),
        "--timeout-s",
        "200",
        "--pairs",
        "2",
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
}

fn capture() -> String {
    let mut text = String::new();
    for index in -300..=1200 {
        let time = index as f64 / 100_000.0;
        let mut left = 0.02;
        let mut right = -0.01;
        if index == -100 {
            left -= 0.35;
            right += 0.22;
        }
        if (0..800).contains(&index) {
            let phase = TAU * 1000.0 * time;
            left += 0.005 + 0.3 * phase.sin();
            right += 0.15 * phase.cos();
        }
        if index == 810 {
            left += 0.45;
        }
        if index == 840 {
            right -= 0.18;
        }
        text.push_str(&format!("{time},{left},{right}\n"));
    }
    format!("\u{feff}time_s,left_v,right_v\n{text}")
}

#[test]
fn measure_tone_cli_outputs_json_and_rejects_invalid_hold() {
    let temp = TempDir::new("xtask-tone-cli-");
    let path = temp.0.join("synthetic.csv");
    fs::write(&path, capture()).unwrap();
    let mut args = vec![
        "measure-tone".to_string(),
        path.to_string_lossy().into_owned(),
        "--baseline".into(),
        "-0.003".into(),
        "-0.002".into(),
        "--steady".into(),
        "0".into(),
        "0.00799".into(),
        "--shutdown".into(),
        "0.008".into(),
        "0.012".into(),
        "--silence-v".into(),
        "0.002".into(),
        "--silence-hold-s".into(),
        "0.001".into(),
    ];
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let completed = xtask(&refs);
    assert!(completed.status.success());
    let stdout = String::from_utf8(completed.stdout).unwrap();
    let report = json::parse(&stdout).unwrap();
    assert_eq!(
        report
            .get("stereo_silence")
            .unwrap()
            .get("returned")
            .unwrap()
            .as_bool(),
        Some(true)
    );

    *args.last_mut().unwrap() = "0".into();
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let rejected = xtask(&refs);
    assert_eq!(rejected.status.code(), Some(2));
    assert!(rejected.stdout.is_empty());
    assert!(
        String::from_utf8(rejected.stderr)
            .unwrap()
            .contains("silence hold time")
    );
}

fn capture_rows(frames: &[(u32, u32)]) -> String {
    let channel_bits: Vec<String> = frames
        .iter()
        .flat_map(|pair| [pair.0, pair.1])
        .map(|word| format!("{word:032b}"))
        .collect();
    let serial = format!("0{}", channel_bits.concat());
    let rate = 96000u32;
    let period = 1.0 / (rate as f64 * 64.0);
    let offset = period;
    let mut out = String::from("0,1,1,0\n");
    for (cycle, data) in serial.chars().enumerate() {
        let ws = (cycle / 32) % 2;
        let falling = ((offset + cycle as f64 * period) * 1e9).round_ties_even() / 1e9;
        let rising = ((offset + (cycle as f64 + 0.5) * period) * 1e9).round_ties_even() / 1e9;
        out.push_str(&format!("{falling:.9},0,{ws},{data}\n"));
        out.push_str(&format!("{rising:.9},1,{ws},{data}\n"));
    }
    out
}

#[test]
fn check_i2s_capture_cli_raw_pcm() {
    let temp = TempDir::new("xtask-i2s-cli-");
    let csv = temp.0.join("edges.csv");
    let pcm = temp.0.join("expected.pcm");
    let source = [(0x8170_2345u32, 0xFE08_6511u32), (0x10D9_E001, 0xE000_223B)];
    let frames = [source[0], source[1], (0, 0), (0, 0)];
    fs::write(
        &csv,
        format!("time_s,bclk,lrck,data\n{}", capture_rows(&frames)),
    )
    .unwrap();
    let mut bytes = Vec::new();
    for (left, right) in source {
        bytes.extend_from_slice(&left.to_le_bytes());
        bytes.extend_from_slice(&right.to_le_bytes());
    }
    fs::write(&pcm, &bytes).unwrap();
    let output = xtask(&[
        "check-i2s-capture",
        csv.to_str().unwrap(),
        "--rate",
        "96000",
        "--pcm",
        pcm.to_str().unwrap(),
        "--silent-frames",
        "2",
    ]);
    assert!(output.status.success(), "{:?}", output);
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("PASS: 2 source + 2 silent"), "{stdout}");
    fs::write(&pcm, b"abc").unwrap();
    let output = xtask(&[
        "check-i2s-capture",
        csv.to_str().unwrap(),
        "--rate",
        "96000",
        "--pcm",
        pcm.to_str().unwrap(),
        "--silent-frames",
        "2",
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("whole 8-byte")
    );
}

#[test]
fn audio_baseline_reports_missing_input() {
    let temp = TempDir::new("xtask-baseline-cli-");
    let root: &Path = &temp.0;
    let output = xtask(&[
        "audio-baseline",
        "--root",
        root.to_str().unwrap(),
        "--release-dir",
        root.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("audio baseline: required input or tool missing (menu.elf)")
    );
}
