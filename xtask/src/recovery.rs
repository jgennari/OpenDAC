//! Offline recovery checks for Echo Nano retail images and backups.

use crate::sha256::digest;
use std::fs;
use std::path::Path;

pub const IMAGE_SIZE: usize = 0xB0_0004;
pub const HEADER: usize = 512;
pub const COUNT: usize = 91;
pub const ENTRY_SIZE: usize = 32;
pub const SLOT_SIZE: usize = IMAGE_SIZE - 4;
pub const FACTORY: &str = crate::nano::FACTORY;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Release {
    pub version: &'static str,
    pub header_copy: u32,
    pub code_size: u32,
    pub reset_word: u32,
}

// SHA-256 of whole IMG members, measured from the archives in docs/recovery.md.
pub const KNOWN: &[(&str, Release)] = &[
    (
        "a2e008ef3a471f8cb168b6c9c00e60654aa42ee1865faa1c64997126b9c3c730",
        Release {
            version: "1.6.0",
            header_copy: 0xA58000,
            code_size: 157412,
            reset_word: 0x0306_61A7,
        },
    ),
    (
        "5970e2653fc098c6e85601f1a5701140fe9c23c2e58a2d022af749c86e342780",
        Release {
            version: "3.0.0",
            header_copy: 0xA5C000,
            code_size: 162404,
            reset_word: 0x0306_795B,
        },
    ),
];

fn read_u32(data: &[u8], offset: usize) -> Result<u32, String> {
    let bytes = data
        .get(offset..offset + 4)
        .ok_or_else(|| "truncated image".to_string())?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

pub fn identify(image: &[u8]) -> Result<(Release, String), String> {
    identify_with(image, KNOWN)
}

pub fn identify_with(image: &[u8], known: &[(&str, Release)]) -> Result<(Release, String), String> {
    if image.len() != IMAGE_SIZE {
        return Err(format!(
            "expected {IMAGE_SIZE} IMG bytes, got {}",
            image.len()
        ));
    }
    if image.get(16..24) != Some(b"Rockchip") || image.get(504..512) != Some(b"RKnanoFW") {
        return Err("unexpected header magic".into());
    }
    let end = read_u32(image, 500)?;
    let table_end = HEADER + 8 + COUNT * ENTRY_SIZE;
    let end_limit = image.len() - 4 - HEADER;
    if !(table_end <= end as usize && end as usize <= end_limit) {
        return Err("header copy offset outside payload".into());
    }
    let end_offset = end as usize;
    if image[..HEADER] != image[end_offset..end_offset + HEADER] {
        return Err("header copy mismatch".into());
    }

    let base = read_u32(image, HEADER)?;
    let count = read_u32(image, HEADER + 4)?;
    if (base, count) != (0x0305_0000, COUNT as u32) {
        return Err("unexpected module table".into());
    }
    let mut profile = None;
    for index in 0..COUNT {
        let entry = HEADER + 8 + index * ENTRY_SIZE;
        let code = read_u32(image, entry)?;
        let address = read_u32(image, entry + 4)?;
        let size = read_u32(image, entry + 8)?;
        let data = read_u32(image, entry + 12)?;
        let length = read_u32(image, entry + 20)?;
        for (kind, load, n) in [("code", code, size), ("data", data, length)] {
            if n != 0 {
                let source = HEADER as i64 + load as i64 - base as i64;
                let last = end as i64 - n as i64;
                if !((table_end as i64) <= source && source <= last) {
                    return Err(format!("module {index} {kind} out of bounds"));
                }
            }
        }
        if index == 0 {
            if address != base || size < 8 {
                return Err("unexpected module 0 address or size".into());
            }
            let prefix = HEADER as i64 + code as i64 - base as i64;
            let prefix = usize::try_from(prefix).map_err(|_| "unexpected module 0 prefix")?;
            let sp = read_u32(image, prefix).map_err(|_| "unexpected module 0 prefix")?;
            let reset = read_u32(image, prefix + 4).map_err(|_| "unexpected module 0 prefix")?;
            let target = (reset as u64).wrapping_sub(1);
            if sp != 0x0300_4000
                || reset & 1 == 0
                || !((address as u64) <= target && target < (address as u64) + (size as u64))
            {
                return Err("unexpected module 0 prefix".into());
            }
            profile = Some((end, size, reset));
        }
    }

    let digest_hex = digest(image);
    let release = known
        .iter()
        .find(|(hash, _)| *hash == digest_hex.as_str())
        .map(|(_, release)| *release)
        .ok_or_else(|| format!("unrecognized IMG sha256={digest_hex}"))?;
    let (end, size, reset) = profile.ok_or_else(|| "unexpected module table".to_string())?;
    if (end, size, reset) != (release.header_copy, release.code_size, release.reset_word) {
        return Err("release metadata mismatch".into());
    }
    Ok((release, digest_hex))
}

pub fn check_slots(folder: &Path) -> Result<Vec<u8>, String> {
    check_slots_with(folder, SLOT_SIZE, FACTORY)
}

pub fn check_slots_with(
    folder: &Path,
    slot_size: usize,
    factory_hash: &str,
) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    for sector in [0usize, 26624] {
        let name = format!("slot-{sector}.bin");
        let path = folder.join(&name);
        let valid = fs::metadata(&path)
            .map(|info| info.is_file() && info.len() == slot_size as u64)
            .unwrap_or(false);
        if !valid {
            return Err(format!("{name} missing or incorrect length"));
        }
        data = fs::read(&path).map_err(|error| error.to_string())?;
        if digest(&data) != factory_hash {
            return Err(format!("{name} differs from the original bench capture"));
        }
    }
    Ok(data)
}

pub fn compare(factory: &[u8], retail: &[u8]) -> Result<usize, String> {
    compare_with(factory, retail, KNOWN)
}

pub fn compare_with(
    factory: &[u8],
    retail: &[u8],
    known: &[(&str, Release)],
) -> Result<usize, String> {
    let (release, _) = identify_with(retail, known)?;
    if release.version != "1.6.0" {
        return Err("expected retail 1.6.0".into());
    }
    let base = read_u32(retail, HEADER)?;
    let module = HEADER + 8 + 27 * ENTRY_SIZE;
    let load = read_u32(retail, module)?;
    let size = read_u32(retail, module + 8)?;
    let raw_start = HEADER as i64 + load as i64 - base as i64;
    let raw_end = raw_start + size as i64;
    let expected_len = retail.len() - 4;
    let (start, end) = slice_bounds(expected_len, raw_start, raw_end);
    let mut expected = retail[..expected_len].to_vec();
    for offset in [2usize, release.header_copy as usize + 2] {
        if offset >= expected.len() {
            return Err("unexpected differences outside module 27 and header dates".into());
        }
        expected[offset] = 3;
    }
    let (factory_start, factory_end) = slice_bounds(factory.len(), raw_start, raw_end);
    let replacement = &factory[factory_start..factory_end];
    if replacement.len() != end - start {
        return Err("unexpected differences outside module 27 and header dates".into());
    }
    expected[start..end].copy_from_slice(replacement);
    if factory != expected.as_slice() {
        return Err("unexpected differences outside module 27 and header dates".into());
    }
    let (retail_start, retail_end) = slice_bounds(retail.len(), raw_start, raw_end);
    let count = factory[factory_start..factory_end]
        .iter()
        .zip(&retail[retail_start..retail_end])
        .filter(|(left, right)| left != right)
        .count();
    Ok(count)
}

fn slice_bounds(len: usize, start: i64, end: i64) -> (usize, usize) {
    let clamp = |value: i64| -> usize {
        if value < 0 {
            let adjusted = len as i64 + value;
            adjusted.max(0) as usize
        } else {
            (value as usize).min(len)
        }
    };
    let start = clamp(start);
    let end = clamp(end).max(start);
    (start, end)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loader {
    Reached,
    Unavailable,
    Unknown,
}

impl Loader {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reached => "reached",
            Self::Unavailable => "unavailable",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceDecision {
    Selected,
    Declined,
    Unknown,
}

impl ServiceDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Selected => "selected",
            Self::Declined => "declined",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retry {
    SecondaryConfigured,
    NoSecondary,
    Unknown,
}

impl Retry {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SecondaryConfigured => "secondary configured",
            Self::NoSecondary => "no secondary",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Application {
    Rejected,
    EarlyCrash,
    Starts,
}

impl Application {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rejected => "rejected before handoff",
            Self::EarlyCrash => "crashed after handoff",
            Self::Starts => "started",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    BootStart,
    ServiceCheck,
    ServicePath,
    Load,
    Handoff,
    Application,
    LoaderSpin,
}

impl Stage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BootStart => "boot start",
            Self::ServiceCheck => "loader service decision",
            Self::ServicePath => "loader service branch",
            Self::Load => "application load",
            Self::Handoff => "application handoff",
            Self::Application => "application startup",
            Self::LoaderSpin => "loader loop after load rejection",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    LoaderUnavailable,
    LoaderUnknown,
    ServiceUnknown,
    ServiceSelected,
    RetryUnknown,
    LoadFailed,
    EarlyCrash,
    ApplicationStarted,
}

impl Stop {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LoaderUnavailable => "loader unavailable and earlier recovery unknown",
            Self::LoaderUnknown => "loader reachability unknown",
            Self::ServiceUnknown => "service decision unknown",
            Self::ServiceSelected => "service branch reached with transport and restore unverified",
            Self::RetryUnknown => "primary rejected with secondary configuration unknown",
            Self::LoadFailed => "load rejected with subsequent reset or recovery unknown",
            Self::EarlyCrash => "early crash with subsequent reset or retry unknown",
            Self::ApplicationStarted => "application started in the model",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scenario {
    pub loader: Loader,
    pub service: ServiceDecision,
    pub primary: Application,
    pub secondary: Application,
    pub retry: Retry,
}

impl Scenario {
    pub fn new(
        loader: Loader,
        service: ServiceDecision,
        primary: Application,
        secondary: Application,
    ) -> Self {
        Self {
            loader,
            service,
            primary,
            secondary,
            retry: Retry::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub stage: Stage,
    pub region: Option<&'static str>,
}

impl Step {
    pub fn new(stage: Stage) -> Self {
        Self {
            stage,
            region: None,
        }
    }

    pub fn with_region(stage: Stage, region: &'static str) -> Self {
        Self {
            stage,
            region: Some(region),
        }
    }
}

impl std::fmt::Display for Step {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.region {
            Some(region) => write!(formatter, "{} ({region})", self.stage.as_str()),
            None => formatter.write_str(self.stage.as_str()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trace {
    pub steps: Vec<Step>,
    pub stop: Stop,
}

impl Trace {
    pub fn last_stage(&self) -> Stage {
        self.steps
            .last()
            .map(|step| step.stage)
            .unwrap_or(Stage::BootStart)
    }
}

/// Trace one boot with synthetic inputs. End before any unknown reset.
pub fn trace_boot(scenario: &Scenario) -> Trace {
    let mut steps = vec![Step::new(Stage::BootStart)];
    match scenario.loader {
        Loader::Unavailable => {
            return Trace {
                steps,
                stop: Stop::LoaderUnavailable,
            };
        }
        Loader::Unknown => {
            return Trace {
                steps,
                stop: Stop::LoaderUnknown,
            };
        }
        Loader::Reached => {}
    }

    steps.push(Step::new(Stage::ServiceCheck));
    match scenario.service {
        ServiceDecision::Unknown => {
            return Trace {
                steps,
                stop: Stop::ServiceUnknown,
            };
        }
        ServiceDecision::Selected => {
            steps.push(Step::new(Stage::ServicePath));
            return Trace {
                steps,
                stop: Stop::ServiceSelected,
            };
        }
        ServiceDecision::Declined => {}
    }

    let regions = [
        ("primary", scenario.primary),
        ("secondary", scenario.secondary),
    ];
    for (region, outcome) in regions {
        steps.push(Step::with_region(Stage::Load, region));
        if outcome != Application::Rejected {
            steps.push(Step::with_region(Stage::Handoff, region));
            if outcome == Application::EarlyCrash {
                return Trace {
                    steps,
                    stop: Stop::EarlyCrash,
                };
            }
            steps.push(Step::with_region(Stage::Application, region));
            return Trace {
                steps,
                stop: Stop::ApplicationStarted,
            };
        }
        if region == "primary" {
            match scenario.retry {
                Retry::Unknown => {
                    return Trace {
                        steps,
                        stop: Stop::RetryUnknown,
                    };
                }
                Retry::NoSecondary => break,
                Retry::SecondaryConfigured => {}
            }
        }
    }
    steps.push(Step::new(Stage::LoaderSpin));
    Trace {
        steps,
        stop: Stop::LoadFailed,
    }
}

fn boot_model_text() -> String {
    let ready = Loader::Reached;
    let normal = ServiceDecision::Declined;
    let rejected = Application::Rejected;
    let crash = Application::EarlyCrash;
    let starts = Application::Starts;
    let secondary = Retry::SecondaryConfigured;
    let scenarios = [
        (
            "normal startup",
            Scenario::new(ready, normal, starts, starts),
        ),
        (
            "primary rejected, secondary starts",
            Scenario {
                retry: secondary,
                ..Scenario::new(ready, normal, rejected, starts)
            },
        ),
        (
            "primary rejected, retry unknown",
            Scenario::new(ready, normal, rejected, starts),
        ),
        (
            "both loads rejected",
            Scenario {
                retry: secondary,
                ..Scenario::new(ready, normal, rejected, rejected)
            },
        ),
        (
            "both copies contain the same crashing application",
            Scenario {
                retry: secondary,
                ..Scenario::new(ready, normal, crash, crash)
            },
        ),
        (
            "service selected with matching crashing copies",
            Scenario {
                retry: secondary,
                ..Scenario::new(ready, ServiceDecision::Selected, crash, crash)
            },
        ),
        (
            "loader unavailable",
            Scenario::new(Loader::Unavailable, ServiceDecision::Unknown, crash, crash),
        ),
    ];
    let mut output = String::from("Synthetic traces for one boot\n");
    for (name, scenario) in scenarios {
        let trace = trace_boot(&scenario);
        let steps = trace
            .steps
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" -> ");
        output.push_str(&format!(
            "{name}\n  {steps}\n  Stop \u{2014} {}\n",
            trace.stop.as_str()
        ));
    }
    output
}

pub fn cli(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        None | Some("-h") | Some("--help") => {
            println!(
                "usage: recovery <stock IMAGE | boot-model | factory FOLDER [--retail IMAGE]>"
            );
            0
        }
        Some("stock") => stock_cli(&args[1..]),
        Some("boot-model") => {
            if args.len() > 1 {
                eprintln!("recovery boot-model: unexpected argument");
                return 2;
            }
            print!("{}", boot_model_text());
            0
        }
        Some("factory") => factory_cli(&args[1..]),
        Some(other) => {
            eprintln!("recovery: unknown action {other:?}");
            2
        }
    }
}

fn rejected(error: impl std::fmt::Display) -> i32 {
    eprintln!("Rejected: {error}");
    1
}

fn stock_cli(args: &[String]) -> i32 {
    match args {
        [arg] if arg == "-h" || arg == "--help" => {
            println!("usage: recovery stock <image>");
            0
        }
        [path] => {
            let path = Path::new(path);
            let result = (|| -> Result<String, String> {
                let info = fs::metadata(path).map_err(|error| error.to_string())?;
                if !info.is_file() {
                    return Err("expected a regular file".into());
                }
                if info.len() != IMAGE_SIZE as u64 {
                    return Err(format!(
                        "expected {IMAGE_SIZE} IMG bytes, got {}",
                        info.len()
                    ));
                }
                let data = fs::read(path).map_err(|error| error.to_string())?;
                let (release, digest_hex) = identify(&data)?;
                Ok(format!(
                    "Echo Nano retail IMG {} sha256={digest_hex}\n\
module 0 code bytes={} first words=0x03004000 0x{:08x} header copy=0x{:x}",
                    release.version, release.code_size, release.reset_word, release.header_copy
                ))
            })();
            match result {
                Ok(text) => {
                    println!("{text}");
                    0
                }
                Err(error) => rejected(error),
            }
        }
        [] => {
            eprintln!("recovery stock: missing image");
            2
        }
        _ => {
            eprintln!("recovery stock: unexpected argument");
            2
        }
    }
}

fn factory_cli(args: &[String]) -> i32 {
    let mut folder: Option<String> = None;
    let mut retail: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "-h" || arg == "--help" {
            println!("usage: recovery factory <folder> [--retail <image>]");
            return 0;
        } else if arg == "--retail" || arg.starts_with("--retail=") {
            let value = if let Some(value) = arg.strip_prefix("--retail=") {
                value.to_string()
            } else {
                index += 1;
                match args.get(index) {
                    Some(value) => value.clone(),
                    None => {
                        eprintln!("recovery factory: --retail requires a value");
                        return 2;
                    }
                }
            };
            retail = Some(value);
        } else if arg.starts_with('-') {
            eprintln!("recovery factory: unknown option {arg}");
            return 2;
        } else if folder.is_none() {
            folder = Some(arg.clone());
        } else {
            eprintln!("recovery factory: unexpected argument {arg}");
            return 2;
        }
        index += 1;
    }
    let Some(folder) = folder else {
        eprintln!("recovery factory: missing folder");
        return 2;
    };
    let result = (|| -> Result<(), String> {
        let data = check_slots(Path::new(&folder))?;
        println!("Both 11 MiB application backups match {FACTORY}");
        if let Some(retail_path) = retail {
            let retail = fs::read(&retail_path).map_err(|error| error.to_string())?;
            let count = compare(&data, &retail)?;
            println!("Retail comparison: two date bytes and {count} bytes inside module 27 differ");
        }
        Ok(())
    })();
    match result {
        Ok(()) => 0,
        Err(error) => rejected(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::unique_temp_dir;

    fn put_u32(buf: &mut [u8], offset: usize, value: u32) {
        buf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn synthetic_stock() -> Vec<u8> {
        let mut buf = vec![0u8; IMAGE_SIZE];
        let end = 0xA58000usize;
        let base = 0x0305_0000u32;
        buf[16..24].copy_from_slice(b"Rockchip");
        put_u32(&mut buf, 500, end as u32);
        buf[504..512].copy_from_slice(b"RKnanoFW");
        put_u32(&mut buf, 512, base);
        put_u32(&mut buf, 516, COUNT as u32);
        let header = buf[..512].to_vec();
        buf[end..end + 512].copy_from_slice(&header);
        put_u32(&mut buf, 520, base + 0xE00);
        put_u32(&mut buf, 524, base);
        put_u32(&mut buf, 528, 157412);
        put_u32(&mut buf, 4096, 0x0300_4000);
        put_u32(&mut buf, 4100, 0x0306_61A7);
        buf
    }

    #[test]
    fn known_release_digests_are_pinned() {
        assert_eq!(
            KNOWN[0].0,
            "a2e008ef3a471f8cb168b6c9c00e60654aa42ee1865faa1c64997126b9c3c730"
        );
        assert_eq!(KNOWN[0].1.version, "1.6.0");
        assert_eq!(
            KNOWN[1].0,
            "5970e2653fc098c6e85601f1a5701140fe9c23c2e58a2d022af749c86e342780"
        );
        assert_eq!(KNOWN[1].1.version, "3.0.0");
    }

    #[test]
    fn unknown_image_is_rejected_even_with_plausible_structure() {
        let error = identify(&synthetic_stock()).unwrap_err();
        assert!(error.contains("unrecognized IMG sha256="), "{error}");
    }

    #[test]
    fn recognized_image_metadata_is_checked() {
        let buf = synthetic_stock();
        let digest_hex = digest(&buf);
        let release = Release {
            version: "1.6.0",
            header_copy: 0xA58000,
            code_size: 157412,
            reset_word: 0x0306_61A7,
        };
        let known = [(digest_hex.as_str(), release)];
        let (found, found_digest) = identify_with(&buf, &known).unwrap();
        assert_eq!(found, release);
        assert_eq!(found_digest, digest_hex);
        let wrong = [(
            digest_hex.as_str(),
            Release {
                code_size: 157411,
                ..release
            },
        )];
        assert_eq!(
            identify_with(&buf, &wrong).unwrap_err(),
            "release metadata mismatch"
        );
    }

    #[test]
    fn wrong_lengths_are_rejected() {
        for size in [0usize, 512, IMAGE_SIZE - 4, IMAGE_SIZE + 1] {
            let error = identify(&vec![0u8; size]).unwrap_err();
            assert!(error.contains("IMG bytes"), "{size}: {error}");
        }
    }

    #[test]
    fn factory_comparison_uses_validated_retail_module_bounds() {
        let mut buf = synthetic_stock();
        let module = HEADER + 8 + 27 * ENTRY_SIZE;
        let code = 0x30000usize;
        let base = 0x0305_0000u32;
        put_u32(&mut buf, module, base + code as u32 - HEADER as u32);
        put_u32(&mut buf, module + 4, base);
        put_u32(&mut buf, module + 8, 8);
        let retail = buf;
        let release = Release {
            version: "1.6.0",
            header_copy: 0xA58000,
            code_size: 157412,
            reset_word: 0x0306_61A7,
        };
        let mut backup = retail[..retail.len() - 4].to_vec();
        for offset in [2usize, 0xA58000 + 2] {
            backup[offset] = 3;
        }
        backup[code] = 0x42;
        let digest_hex = digest(&retail);
        let known = [(digest_hex.as_str(), release)];
        let count = compare_with(&backup, &retail, &known).unwrap();
        assert_eq!(count, 1);

        // A forged descriptor must not make itself and other edits exempt.
        let start = module as u32;
        put_u32(&mut backup, module, base + start - HEADER as u32);
        put_u32(&mut backup, module + 4, base);
        put_u32(&mut backup, module + 8, code as u32 + 8 - start);
        backup[code - 1] = 0x43;
        let error = compare_with(&backup, &retail, &known).unwrap_err();
        assert!(error.contains("unexpected differences"), "{error}");
    }

    #[test]
    fn corrupt_stock_fields_report_validation_messages() {
        let buf = synthetic_stock();
        let end = 0xA58000usize;
        let base = 0x0305_0000u32;
        let cases = [
            (504usize, 0u32, "magic"),
            (500, 0xFFFF_FFFF, "offset"),
            (end, 1, "copy mismatch"),
            (512, 0, "table"),
            (516, 0xFFFF_FFFF, "table"),
            (520, base, "code out of bounds"),
            (528, 0xFFFF_FFFF, "code out of bounds"),
            (520 + 90 * 32 + 20, 1, "module 90 data out of bounds"),
            (528, 4, "module 0 address or size"),
            (4096, 0, "prefix"),
            (4100, 0x0306_61A6, "prefix"),
            (4100, 0x0309_0001, "prefix"),
        ];
        for (offset, value, reason) in cases {
            let mut damaged = buf.clone();
            put_u32(&mut damaged, offset, value);
            let error = identify(&damaged).unwrap_err();
            assert!(
                error.contains(reason),
                "offset {offset}: expected {reason:?}, got {error:?}"
            );
        }
    }

    #[test]
    fn both_backup_slots_must_match_independent_fingerprint() {
        let good = b"mock factory";
        let folder = unique_temp_dir(&std::env::temp_dir(), "recovery-slots-").unwrap();
        let hash = digest(good);
        let first = folder.join("slot-0.bin");
        let second = folder.join("slot-26624.bin");
        fs::write(&first, good).unwrap();
        let error = check_slots_with(&folder, good.len(), &hash).unwrap_err();
        assert!(error.contains("missing or incorrect length"), "{error}");
        fs::write(&second, good).unwrap();
        assert_eq!(check_slots_with(&folder, good.len(), &hash).unwrap(), good);
        for slot in [&first, &second] {
            let reversed: Vec<u8> = good.iter().rev().copied().collect();
            fs::write(slot, &reversed).unwrap();
            let error = check_slots_with(&folder, good.len(), &hash).unwrap_err();
            assert!(
                error.contains("differs from the original bench capture"),
                "{error}"
            );
            fs::write(slot, good).unwrap();
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    fn normal_scenario() -> Scenario {
        Scenario::new(
            Loader::Reached,
            ServiceDecision::Declined,
            Application::Starts,
            Application::EarlyCrash,
        )
    }

    #[test]
    fn normal_start_with_unknown_secondary_configuration() {
        let trace = trace_boot(&normal_scenario());
        assert_eq!(trace.stop, Stop::ApplicationStarted);
        assert_eq!(
            trace.steps,
            vec![
                Step::new(Stage::BootStart),
                Step::new(Stage::ServiceCheck),
                Step::with_region(Stage::Load, "primary"),
                Step::with_region(Stage::Handoff, "primary"),
                Step::with_region(Stage::Application, "primary"),
            ]
        );
    }

    #[test]
    fn primary_rejection_can_lead_to_secondary_load() {
        let trace = trace_boot(&Scenario {
            retry: Retry::SecondaryConfigured,
            ..Scenario::new(
                Loader::Reached,
                ServiceDecision::Declined,
                Application::Rejected,
                Application::Starts,
            )
        });
        assert_eq!(trace.stop, Stop::ApplicationStarted);
        assert_eq!(
            trace.steps[2..],
            [
                Step::with_region(Stage::Load, "primary"),
                Step::with_region(Stage::Load, "secondary"),
                Step::with_region(Stage::Handoff, "secondary"),
                Step::with_region(Stage::Application, "secondary"),
            ]
        );
    }

    #[test]
    fn rejected_primary_with_unknown_or_absent_secondary() {
        let cases = [
            (
                Retry::Unknown,
                Stop::RetryUnknown,
                vec![Step::with_region(Stage::Load, "primary")],
            ),
            (
                Retry::NoSecondary,
                Stop::LoadFailed,
                vec![
                    Step::with_region(Stage::Load, "primary"),
                    Step::new(Stage::LoaderSpin),
                ],
            ),
        ];
        for (retry, stop, steps) in cases {
            let trace = trace_boot(&Scenario {
                retry,
                ..Scenario::new(
                    Loader::Reached,
                    ServiceDecision::Declined,
                    Application::Rejected,
                    Application::Starts,
                )
            });
            assert_eq!(trace.stop, stop);
            assert_eq!(trace.steps[2..], steps);
        }
    }

    #[test]
    fn two_rejections_end_before_handoff() {
        let trace = trace_boot(&Scenario {
            retry: Retry::SecondaryConfigured,
            ..Scenario::new(
                Loader::Reached,
                ServiceDecision::Declined,
                Application::Rejected,
                Application::Rejected,
            )
        });
        assert_eq!(trace.stop, Stop::LoadFailed);
        assert_eq!(trace.last_stage(), Stage::LoaderSpin);
        assert_eq!(
            trace.steps[2..],
            [
                Step::with_region(Stage::Load, "primary"),
                Step::with_region(Stage::Load, "secondary"),
                Step::new(Stage::LoaderSpin),
            ]
        );
    }

    #[test]
    fn handoff_then_crash_does_not_establish_retry() {
        for secondary in [Application::EarlyCrash, Application::Starts] {
            let trace = trace_boot(&Scenario {
                retry: Retry::SecondaryConfigured,
                ..Scenario::new(
                    Loader::Reached,
                    ServiceDecision::Declined,
                    Application::EarlyCrash,
                    secondary,
                )
            });
            assert_eq!(trace.stop, Stop::EarlyCrash);
            assert_eq!(trace.last_stage(), Stage::Handoff);
            assert_eq!(
                trace.steps[2..],
                [
                    Step::with_region(Stage::Load, "primary"),
                    Step::with_region(Stage::Handoff, "primary"),
                ]
            );
        }
    }

    #[test]
    fn secondary_handoff_can_also_crash() {
        let trace = trace_boot(&Scenario {
            retry: Retry::SecondaryConfigured,
            ..Scenario::new(
                Loader::Reached,
                ServiceDecision::Declined,
                Application::Rejected,
                Application::EarlyCrash,
            )
        });
        assert_eq!(trace.stop, Stop::EarlyCrash);
        assert_eq!(
            trace.steps.last(),
            Some(&Step::with_region(Stage::Handoff, "secondary"))
        );
    }

    #[test]
    fn service_path_precedes_either_application_load() {
        let trace = trace_boot(&Scenario {
            retry: Retry::SecondaryConfigured,
            ..Scenario::new(
                Loader::Reached,
                ServiceDecision::Selected,
                Application::EarlyCrash,
                Application::EarlyCrash,
            )
        });
        assert_eq!(trace.stop, Stop::ServiceSelected);
        assert_eq!(
            trace.steps,
            vec![
                Step::new(Stage::BootStart),
                Step::new(Stage::ServiceCheck),
                Step::new(Stage::ServicePath),
            ]
        );
    }

    #[test]
    fn unknown_service_decision_ends_at_the_check() {
        let trace = trace_boot(&Scenario::new(
            Loader::Reached,
            ServiceDecision::Unknown,
            Application::Starts,
            Application::Starts,
        ));
        assert_eq!(trace.stop, Stop::ServiceUnknown);
        assert_eq!(
            trace.steps,
            vec![Step::new(Stage::BootStart), Step::new(Stage::ServiceCheck)]
        );
    }

    #[test]
    fn service_requires_a_reachable_loader() {
        for (loader, stop) in [
            (Loader::Unavailable, Stop::LoaderUnavailable),
            (Loader::Unknown, Stop::LoaderUnknown),
        ] {
            let trace = trace_boot(&Scenario::new(
                loader,
                ServiceDecision::Selected,
                Application::Starts,
                Application::Starts,
            ));
            assert_eq!(trace.stop, stop);
            assert_eq!(trace.steps, vec![Step::new(Stage::BootStart)]);
        }
    }

    #[test]
    fn boot_model_output_lists_all_scenarios() {
        let output = boot_model_text();
        assert!(output.starts_with("Synthetic traces for one boot\n"));
        assert!(output.contains(
            "normal startup\n  boot start -> loader service decision -> \
application load (primary) -> application handoff (primary) -> \
application startup (primary)\n  Stop \u{2014} application started in the model\n"
        ));
        assert!(output.contains("loader unavailable\n  boot start\n  Stop \u{2014} loader unavailable and earlier recovery unknown\n"));
    }
}
