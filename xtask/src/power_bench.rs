//! Compare matched battery runtime trials from a local CSV file.

use crate::csv::Reader;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;

pub const CONDITIONS: [&str; 4] = ["device_id", "battery_id", "workload_id", "conditions_id"];
pub const COLUMNS: [&str; 12] = [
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

const SOURCE: usize = 0;
const PAIR: usize = 1;
const POSITION: usize = 2;
const FIRMWARE: usize = 3;
const BUILD_ID: usize = 4;
const DEVICE_ID: usize = 5;
const SUPPLY: usize = 9;
const STATUS: usize = 10;
const SECONDS: usize = 11;

pub fn positive_int(value: &str) -> Result<u64, String> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("expected a positive whole number".into());
    }
    let number: u64 = value
        .parse()
        .map_err(|_| "expected a positive whole number")?;
    if number < 1 {
        return Err("expected a positive whole number".into());
    }
    Ok(number)
}

pub fn read_trials(
    text: &str,
    expected_pairs: u64,
    timeout_s: u64,
) -> Result<(String, Vec<(u64, u64)>), String> {
    let mut reader = Reader::new(text);
    let header = match reader.next_record()? {
        Some(record) => record.fields,
        None => Vec::new(),
    };
    let expected: BTreeSet<&str> = COLUMNS.iter().copied().collect();
    let actual: BTreeSet<&str> = header.iter().map(String::as_str).collect();
    if header.len() != COLUMNS.len() || actual != expected {
        return Err("CSV header must contain each required column exactly once".into());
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

    let mut pairs: BTreeMap<u64, BTreeMap<&'static str, (u64, u64)>> = BTreeMap::new();
    let mut builds: BTreeMap<&'static str, String> = BTreeMap::new();
    let mut campaign: Option<Vec<String>> = None;

    while let Some(record) = reader.next_record()? {
        if record.fields.is_empty() {
            continue;
        }
        let location = format!("CSV line {}", record.line);
        if record.fields.len() != COLUMNS.len() {
            return Err(format!("{location}: missing, blank, or extra field"));
        }
        let values: Vec<&str> = order
            .iter()
            .map(|&index| record.fields[index].trim())
            .collect();
        if values.iter().any(|value| value.is_empty()) {
            return Err(format!("{location}: missing, blank, or extra field"));
        }
        let source = values[SOURCE];
        let firmware = values[FIRMWARE];
        if source != "mock" && source != "recorded" {
            return Err(format!("{location}: source must be mock or recorded"));
        }
        if firmware != "stock" && firmware != "echolab" {
            return Err(format!("{location}: firmware must be stock or echolab"));
        }
        if values[SUPPLY] != "battery" || values[STATUS] != "complete" {
            return Err(format!(
                "{location}: trial must be complete and battery-only"
            ));
        }
        let pair = positive_int(values[PAIR])
            .map_err(|_| format!("{location}: invalid pair, position, or seconds"))?;
        let position = positive_int(values[POSITION])
            .map_err(|_| format!("{location}: invalid pair, position, or seconds"))?;
        let seconds = positive_int(values[SECONDS])
            .map_err(|_| format!("{location}: invalid pair, position, or seconds"))?;
        if pair > expected_pairs || position > 2 {
            return Err(format!(
                "{location}: pair or position outside the declared schedule"
            ));
        }
        if seconds >= timeout_s {
            return Err(format!(
                "{location}: runtime must finish before the declared timeout"
            ));
        }

        let identity = vec![
            source.to_string(),
            values[DEVICE_ID].to_string(),
            values[6].to_string(),
            values[7].to_string(),
            values[8].to_string(),
        ];
        if campaign.is_none() {
            campaign = Some(identity.clone());
        }
        if campaign.as_ref() != Some(&identity) {
            return Err(format!(
                "{location}: mixed sources or unmatched campaign conditions"
            ));
        }

        let firmware_key: &'static str = if firmware == "stock" {
            "stock"
        } else {
            "echolab"
        };
        let build_id = values[BUILD_ID].to_string();
        match builds.get(firmware_key) {
            Some(existing) if existing != &build_id => {
                return Err(format!(
                    "{location}: build changed within the {firmware} arm"
                ));
            }
            Some(_) => {}
            None => {
                builds.insert(firmware_key, build_id);
            }
        }
        let trials = pairs.entry(pair).or_default();
        if trials.contains_key(firmware_key) {
            return Err(format!(
                "{location}: duplicate {firmware} trial in pair {pair}"
            ));
        }
        trials.insert(firmware_key, (position, seconds));
    }

    if pairs.len() as u64 != expected_pairs || pairs.values().any(|trials| trials.len() != 2) {
        return Err(
            "incomplete campaign: expected one stock and one EchoLab trial per pair".into(),
        );
    }
    let stock_build = builds.get("stock").expect("complete campaign has stock");
    let echo_build = builds
        .get("echolab")
        .expect("complete campaign has echolab");
    if stock_build == echo_build {
        return Err("stock and EchoLab must have distinct build IDs".into());
    }

    let mut runtimes = Vec::new();
    let mut previous_stock_position = None;
    for pair in 1..=expected_pairs {
        let trials = pairs.get(&pair).expect("pair completeness checked above");
        let (stock_position, stock_seconds) = trials["stock"];
        let (echo_position, echo_seconds) = trials["echolab"];
        if stock_position == echo_position {
            return Err(format!("pair {pair}: duplicate trial position"));
        }
        if pair % 2 == 0 && previous_stock_position == Some(stock_position) {
            return Err(format!(
                "pairs {} and {pair}: expected opposite run orders",
                pair - 1
            ));
        }
        previous_stock_position = Some(stock_position);
        runtimes.push((stock_seconds, echo_seconds));
    }
    let source = campaign.expect("complete campaign has rows").remove(0);
    Ok((source, runtimes))
}

pub fn summary(source: &str, runtimes: &[(u64, u64)]) -> String {
    let mut out = String::new();
    if source == "mock" {
        out.push_str("MOCK DATA — synthetic example, no device measurements\n");
    } else {
        out.push_str("RECORDED DATA — operator-supplied runtimes\n");
    }
    out.push_str("Pair  Stock (s)  EchoLab (s)  EchoLab minus stock (s)\n");
    let mut deltas: Vec<i128> = Vec::new();
    for (index, (stock, echolab)) in runtimes.iter().enumerate() {
        let delta = *echolab as i128 - *stock as i128;
        deltas.push(delta);
        let signed = format!("{delta:+}");
        out.push_str(&format!(
            "{:>4}  {:>9}  {:>11}  {:>23}\n",
            index + 1,
            stock,
            echolab,
            signed
        ));
    }
    let mut ordered = deltas.clone();
    ordered.sort_unstable();
    let median_low = ordered[(ordered.len() - 1) / 2];
    let median_high = ordered[ordered.len() / 2];
    let doubled_median = median_low + median_high;
    let whole = doubled_median.unsigned_abs() / 2;
    let half = !doubled_median.unsigned_abs().is_multiple_of(2);
    let sign = if doubled_median >= 0 { "+" } else { "-" };
    let median = format!("{sign}{whole}{}", if half { ".5" } else { "" });
    let min = deltas.iter().min().copied().unwrap_or(0);
    let max = deltas.iter().max().copied().unwrap_or(0);
    out.push_str(&format!(
        "{} pairs. Paired delta median {median} s, range {min:+} to {max:+} s.\n",
        deltas.len()
    ));
    out.push_str("Descriptive summary for this device, build pair, and workload.\n");
    out
}

const USAGE: &str = "usage: bench-power <csv_file> --pairs N --timeout-s SECONDS";

pub fn cli(args: &[String]) -> i32 {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        println!("{USAGE}");
        return 0;
    }
    let mut csv_file: Option<String> = None;
    let mut pairs: Option<u64> = None;
    let mut timeout_s: Option<u64> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        let mut take_value = |name: &str, inline: Option<&str>| -> Result<String, ()> {
            if let Some(value) = inline {
                return Ok(value.to_string());
            }
            index += 1;
            match args.get(index) {
                Some(value) => Ok(value.clone()),
                None => {
                    eprintln!("bench-power: argument {name}: expected one argument");
                    Err(())
                }
            }
        };
        if arg == "--pairs" || arg.starts_with("--pairs=") {
            let inline = arg.strip_prefix("--pairs=");
            let value = match take_value("--pairs", inline) {
                Ok(value) => value,
                Err(()) => return 2,
            };
            match positive_int(&value) {
                Ok(number) => pairs = Some(number),
                Err(message) => {
                    eprintln!("bench-power: argument --pairs: {message}");
                    return 2;
                }
            }
        } else if arg == "--timeout-s" || arg.starts_with("--timeout-s=") {
            let inline = arg.strip_prefix("--timeout-s=");
            let value = match take_value("--timeout-s", inline) {
                Ok(value) => value,
                Err(()) => return 2,
            };
            match positive_int(&value) {
                Ok(number) => timeout_s = Some(number),
                Err(message) => {
                    eprintln!("bench-power: argument --timeout-s: {message}");
                    return 2;
                }
            }
        } else if arg.starts_with('-') && arg != "-" {
            eprintln!("bench-power: unrecognized argument {arg}");
            return 2;
        } else if csv_file.is_none() {
            csv_file = Some(arg.clone());
        } else {
            eprintln!("bench-power: unexpected positional argument {arg}");
            return 2;
        }
        index += 1;
    }
    let Some(csv_file) = csv_file else {
        eprintln!("bench-power: error: the following arguments are required: csv_file");
        return 2;
    };
    let Some(pairs) = pairs else {
        eprintln!("bench-power: error: the following arguments are required: --pairs");
        return 2;
    };
    let Some(timeout_s) = timeout_s else {
        eprintln!("bench-power: error: the following arguments are required: --timeout-s");
        return 2;
    };
    if pairs < 2 || pairs % 2 != 0 {
        eprintln!("bench-power: error: --pairs must be even and at least 2");
        return 2;
    }
    if timeout_s < 2 {
        eprintln!("bench-power: error: --timeout-s must be at least 2");
        return 2;
    }
    let bytes = match fs::read(&csv_file) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("bench-power: error: {csv_file}: {error}");
            return 2;
        }
    };
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("bench-power: error: {error}");
            return 2;
        }
    };
    match read_trials(&text, pairs, timeout_s) {
        Ok((source, runtimes)) => {
            print!("{}", summary(&source, &runtimes));
            0
        }
        Err(message) => {
            eprintln!("bench-power: error: {message}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROWS: [[&str; 12]; 4] = [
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
            "mock", "2", "1", "echolab", "build-b", "nano", "cell", "loop", "bench", "battery",
            "complete", "87",
        ],
    ];

    fn csv_stream(rows: &[[String; 12]], header: &[&str]) -> String {
        let mut text = String::new();
        text.push_str(&header.join(","));
        text.push('\n');
        for row in rows {
            text.push_str(&row.join(","));
            text.push('\n');
        }
        text
    }

    fn string_rows(rows: &[[&str; 12]]) -> Vec<[String; 12]> {
        rows.iter().map(|row| row.map(str::to_string)).collect()
    }

    fn change(field: &str, value: &str, at: usize) -> Vec<[String; 12]> {
        let mut rows = string_rows(&ROWS);
        rows[at][COLUMNS.iter().position(|column| *column == field).unwrap()] = value.to_string();
        rows
    }

    fn check_rejected(rows: &[[String; 12]], message: &str, expected_pairs: u64) {
        let error = read_trials(&csv_stream(rows, &COLUMNS), expected_pairs, 200).unwrap_err();
        assert!(error.contains(message), "expected {message:?} in {error:?}");
    }

    #[test]
    fn mock_summary_sorts_pairs_and_uses_signed_paired_deltas() {
        let reversed: Vec<[String; 12]> = string_rows(&ROWS).into_iter().rev().collect();
        let (source, runtimes) = read_trials(&csv_stream(&reversed, &COLUMNS), 2, 200).unwrap();
        assert_eq!(runtimes, vec![(100, 110), (100, 87)]);
        let output = summary(&source, &runtimes);
        assert!(output.contains("MOCK DATA"));
        assert!(output.contains("2 pairs. Paired delta median -1.5 s, range -13 to +10 s."));
    }

    #[test]
    fn requires_all_declared_pairs() {
        check_rejected(&string_rows(&ROWS)[..3], "incomplete", 2);
        check_rejected(&string_rows(&ROWS), "incomplete", 4);
        check_rejected(&[], "incomplete", 2);
    }

    #[test]
    fn rejects_duplicate_and_unbalanced_orders() {
        let mut duplicate = string_rows(&ROWS);
        duplicate.push(duplicate[0].clone());
        check_rejected(&duplicate, "duplicate stock", 2);
        check_rejected(&change("position", "1", 1), "duplicate trial position", 2);
        let mut rows = change("position", "1", 2);
        rows[3][2] = "2".into();
        check_rejected(&rows, "opposite run orders", 2);
    }

    #[test]
    fn requires_matched_conditions_and_single_source() {
        for field in CONDITIONS {
            check_rejected(&change(field, "different", 1), "unmatched", 2);
        }
        check_rejected(&change("source", "recorded", 1), "mixed sources", 2);
        check_rejected(&change("source", "unknown", 1), "mock or recorded", 2);
    }

    #[test]
    fn requires_one_distinct_build_per_arm() {
        check_rejected(&change("build_id", "other", 1), "build changed", 2);
        let mut rows = change("build_id", "build-a", 1);
        rows[3][4] = "build-a".into();
        check_rejected(&rows, "distinct build IDs", 2);
    }

    #[test]
    fn rejects_invalid_status_supply_and_numeric_fields() {
        check_rejected(
            &change("status", "aborted", 1),
            "complete and battery-only",
            2,
        );
        check_rejected(&change("supply", "usb", 1), "complete and battery-only", 2);
        check_rejected(&change("firmware", "other", 1), "stock or echolab", 2);
        for value in ["0", "-1", "1.5", "NaN", "Inf", "1e2"] {
            check_rejected(&change("seconds", value, 1), "invalid pair", 2);
        }
        check_rejected(&change("seconds", "200", 1), "timeout", 2);
        check_rejected(&change("pair", "3", 1), "outside the declared schedule", 2);
        check_rejected(
            &change("position", "3", 1),
            "outside the declared schedule",
            2,
        );
    }

    #[test]
    fn rejects_invalid_csv() {
        let rows = string_rows(&ROWS);
        let empty: [&str; 0] = [];
        let duplicate: Vec<&str> = COLUMNS[..11].iter().copied().chain(["pair"]).collect();
        for header in [empty.as_slice(), duplicate.as_slice()] {
            let error = read_trials(&csv_stream(&rows, header), 2, 200).unwrap_err();
            assert!(error.contains("CSV header"), "{error}");
        }
        let mut short = rows.clone();
        short[0][11] = String::new();
        check_rejected(&short, "missing, blank, or extra", 2);
        let mut extra_row = csv_stream(&rows, &COLUMNS);
        extra_row = extra_row.replace(",100\n", ",100,extra\n");
        let error = read_trials(&extra_row, 2, 200).unwrap_err();
        assert!(error.contains("missing, blank, or extra"), "{error}");
        check_rejected(
            &change("conditions_id", " ", 1),
            "missing, blank, or extra",
            2,
        );
        let missing_field = COLUMNS.join(",") + "\n" + &ROWS[0][..11].join(",") + "\n";
        let error = read_trials(&missing_field, 2, 200).unwrap_err();
        assert!(error.contains("missing, blank, or extra"), "{error}");
    }
}
