//! Offline Echo Nano diagnostic slot tooling and CLI.

use crate::elf::{EM_ARM, ET_EXEC, Elf, SHF_ALLOC, SHF_WRITE, SHN_ABS, SHT_NOBITS, SHT_SYMTAB};
use crate::sha256::digest;
use crate::util::{absolute_lexical, read_bounded, root_dir};

use opendac::nano_layout::{self as layout, Target, compatibility};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const SLOT: usize = layout::SLOT_BYTES;
pub const FACTORY: &str = "20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45";
pub const BASE: u32 = layout::RX_BASE;
pub const SP: u32 = layout::STACK_TOP;
pub const PLAYER_PROFILE: &str = Target::Virtual.profile();
pub const HARDWARE_PLAYER_PROFILE: &str = Target::Hardware.profile();
pub const TABLE: usize = layout::SLOT_HEADER_BYTES;
pub const CODE: usize = layout::SLOT_CODE_OFFSET;
pub const VECTORS_SIZE: usize = layout::VECTORS_BYTES as usize;

pub const PROFILES: &[&str] = &[PLAYER_PROFILE, HARDWARE_PLAYER_PROFILE];

pub fn native_rx_limit(profile: &str) -> Option<usize> {
    if matches!(profile, PLAYER_PROFILE | compatibility::VIRTUAL_PROFILE) {
        return None;
    }
    player_rx_limit(profile)
}

pub fn player_rx_limit(profile: &str) -> Option<usize> {
    Target::from_profile(profile)
        .map(Target::rx_bytes)
        .or_else(|| compatibility::player_rx_bytes(profile))
        .map(|bytes| bytes as usize)
}

pub fn is_native_profile(profile: &str) -> bool {
    native_rx_limit(profile).is_some()
}

pub fn is_player_profile(profile: &str) -> bool {
    player_rx_limit(profile).is_some()
}

pub fn image_limit(profile: &str) -> Result<usize, String> {
    player_rx_limit(profile)
        .or_else(|| compatibility::diagnostic_rx_limit(profile.as_bytes()))
        .ok_or_else(|| "unknown profile".to_string())
}

pub fn require(condition: bool, reason: &str) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(reason.to_string())
    }
}

fn word(data: &[u8], offset: usize) -> Result<u32, String> {
    let bytes = data
        .get(offset..offset + 4)
        .ok_or_else(|| "truncated image".to_string())?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn put_u16(data: &mut [u8], offset: usize, value: u16) {
    data[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(data: &mut [u8], offset: usize, value: u32) {
    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

pub fn vectors(rx: &[u8], profile: &str) -> Result<u32, String> {
    let limit = image_limit(profile)?;
    require(
        VECTORS_SIZE + 2 <= rx.len() && rx.len() <= limit && rx.len().is_multiple_of(2),
        "invalid diagnostic size",
    )?;
    let sp = word(rx, 0)?;
    let reset = word(rx, 4)?;
    require(sp == SP, "unexpected initial SP")?;
    let mut words = Vec::with_capacity(255);
    for index in 1..256 {
        words.push(word(rx, index * 4)?);
    }
    for (index, &pointer) in words.iter().enumerate() {
        let index = index + 1;
        if matches!(index, 7 | 8 | 9 | 10 | 13) {
            require(pointer == 0, &format!("nonzero reserved vector {index}"))?;
        } else {
            let valid = pointer & 1 != 0
                && (pointer as u64 - 1) >= BASE as u64 + VECTORS_SIZE as u64
                && (pointer as u64 - 1) <= BASE as u64 + rx.len() as u64 - 2;
            require(valid, &format!("invalid Thumb vector {index}"))?;
        }
    }
    Ok(reset)
}

fn header(end: usize, label: &str) -> ([u8; TABLE], u32) {
    let mut h = [0u8; TABLE];
    put_u16(&mut h, 0, 0x2000);
    put_u16(&mut h, 2, 0x0101);
    put_u32(&mut h, 0xC, 0x7654_3210);
    h[0x10..0x18].copy_from_slice(b"Rockchip");
    h[0x30..0x30 + label.len()].copy_from_slice(label.as_bytes());
    put_u32(&mut h, 0x50, 4);
    for offset in [0x54, 0x5C, 0x64] {
        put_u32(&mut h, offset, TABLE as u32);
        put_u32(&mut h, offset + 4, 0);
    }
    put_u32(&mut h, 0x6C, TABLE as u32);
    put_u32(&mut h, 0x70, (end - TABLE) as u32);
    put_u32(&mut h, 0x19C, 1);
    let mirror = ((end + 0x3FFF) & !0x3FFF) as u32;
    put_u32(&mut h, 0x1F4, mirror);
    h[0x1F8..0x200].copy_from_slice(b"RKnanoFW");
    (h, mirror)
}

pub fn pack(rx: &[u8], profile: &str) -> Result<Vec<u8>, String> {
    let target = Target::from_profile(profile).ok_or("unknown writable profile")?;
    canonical_slot(rx, profile, target.slot_label())
}

fn canonical_slot(rx: &[u8], profile: &str, label: &str) -> Result<Vec<u8>, String> {
    vectors(rx, profile)?;
    if let Some(target) = Target::from_profile(profile) {
        require(
            rx.len() == target.rx_bytes() as usize,
            "incorrect player RX size",
        )?;
    }
    let mut slot = vec![0u8; SLOT];
    let end = (CODE + rx.len() + 3) & !3;
    let (h, mirror) = header(end, label);
    slot[..TABLE].copy_from_slice(&h);
    slot[mirror as usize..mirror as usize + TABLE].copy_from_slice(&h);
    put_u32(&mut slot, TABLE, BASE);
    put_u32(&mut slot, TABLE + 4, 1);
    let module = [
        BASE + CODE as u32 - TABLE as u32,
        BASE,
        rx.len() as u32,
        BASE + end as u32 - TABLE as u32,
        BASE,
        0,
        SP,
        0,
    ];
    for (index, value) in module.iter().enumerate() {
        put_u32(&mut slot, TABLE + 8 + index * 4, *value);
    }
    slot[CODE..CODE + rx.len()].copy_from_slice(rx);
    Ok(slot)
}

/// Validate the shared slot structure and return the startup module and mirror.
pub fn layout(slot: &[u8], expected_count: u32) -> Result<(Vec<u8>, u32), String> {
    require(slot.len() == SLOT, "wrong slot size")?;
    require(
        slot.get(16..24) == Some(b"Rockchip") && slot.get(504..512) == Some(b"RKnanoFW"),
        "bad magic",
    )?;
    let mirror = word(slot, 500)?;
    let start = word(slot, 0x6C)? as usize;
    let length = word(slot, 0x70)? as usize;
    let end = start + length;
    require(
        start == TABLE
            && end <= mirror as usize
            && mirror as usize <= SLOT - TABLE
            && (mirror as usize).is_multiple_of(TABLE),
        "invalid section or mirror bounds",
    )?;
    require(
        slot[..TABLE] == slot[mirror as usize..mirror as usize + TABLE],
        "mirror mismatch",
    )?;
    let base = word(slot, start)?;
    let count = word(slot, start + 4)?;
    require(
        base == BASE && count == expected_count && count > 0,
        "unexpected module table",
    )?;
    let table_end = start + 8 + 32 * count as usize;
    require(table_end <= end, "short module table")?;
    let mut startup = Vec::new();
    for index in 0..count as usize {
        let entry_start = start + 8 + 32 * index;
        let mut entry = [0u32; 8];
        for (slot_index, value) in entry.iter_mut().enumerate() {
            *value = word(slot, entry_start + slot_index * 4)?;
        }
        for (source, _, size) in [
            (entry[0], entry[1], entry[2]),
            (entry[3], entry[4], entry[5]),
        ] {
            if size != 0 {
                let source_offset = start as i64 + source as i64 - base as i64;
                let end_offset = end as i64 - size as i64;
                require(
                    table_end as i64 <= source_offset && source_offset <= end_offset,
                    &format!("module {index} source outside section"),
                )?;
            }
        }
        if index == 0 {
            let source = entry[0];
            let address = entry[1];
            let size = entry[2];
            require(address == BASE && size >= 10, "unexpected startup module")?;
            let offset = start + (source as usize) - (base as usize);
            let startup_slice = slot
                .get(offset..offset + size as usize)
                .ok_or_else(|| "module 0 source outside section".to_string())?;
            startup = startup_slice.to_vec();
        }
    }
    Ok((startup, mirror))
}

pub fn unpack(slot: &[u8], profile: &str) -> Result<Vec<u8>, String> {
    let (rx, _) = layout(slot, 1)?;
    let label = slot[0x30..0x50]
        .split(|&byte| byte == 0)
        .next()
        .unwrap_or_default();
    let historical_label;
    let expected_label = if let Some(target) = Target::from_profile(profile) {
        let previous_label = compatibility::previous_slot_label(target);
        historical_label = format!("EchoLab {}", compatibility::previous_profile(target));
        if label == previous_label.as_bytes() {
            previous_label
        } else if label == historical_label.as_bytes() {
            &historical_label
        } else {
            target.slot_label()
        }
    } else {
        historical_label = format!("EchoLab {profile}");
        &historical_label
    };
    require(
        canonical_slot(&rx, profile, expected_label)? == slot,
        &format!("noncanonical {profile} slot"),
    )?;
    Ok(rx)
}

pub(crate) const PLAYER_MARKERS: [&str; 3] =
    ["PLAYER_PROFILE", "PLAYER_RX_KIB", "PLAYER_PROBE_PAGE"];

const LEGACY_PLAYER_MARKERS: [&str; 3] = [
    "LIVE_PLAYER",            // cleanup-guard: allow legacy reader
    "LIVE_NATIVE_RX_KIB",     // cleanup-guard: allow legacy reader
    "LIVE_NATIVE_PROBE_PAGE", // cleanup-guard: allow legacy reader
];

pub(crate) fn player_markers(elf: &Elf<'_>) -> Result<[&'static str; 3], String> {
    let current = PLAYER_MARKERS.iter().any(|name| elf.has_symbol(name));
    let legacy = LEGACY_PLAYER_MARKERS
        .iter()
        .any(|name| elf.has_symbol(name));
    require(!(current && legacy), "mixed player linker marker families")?;
    Ok(if legacy {
        LEGACY_PLAYER_MARKERS
    } else {
        PLAYER_MARKERS
    })
}

pub fn elf_rx(raw: &[u8], profile: &str) -> Result<Vec<u8>, String> {
    let limit = image_limit(profile)?;
    let elf = Elf::parse(raw)?;
    require(
        elf.e_machine == EM_ARM && elf.e_type == ET_EXEC,
        "expected ARM ELF32 little-endian executable",
    )?;
    let loads: Vec<_> = elf
        .segments
        .iter()
        .filter(|segment| segment.kind == crate::elf::PT_LOAD)
        .collect();
    require(loads.len() == 1, "expected one PT_LOAD")?;
    let segment = loads[0];
    require(
        segment.flags == 5 && segment.paddr == BASE && segment.vaddr == BASE,
        "expected RX at 0x03050000",
    )?;
    let size = segment.filesz as usize;
    require(
        segment.filesz == segment.memsz && size <= limit,
        "unexpected RX size or BSS",
    )?;
    let rx = elf.segment_data(segment)?;
    require(rx.len() == size, "truncated RX")?;
    require(
        vectors(rx, profile)? == elf.e_entry,
        "ELF entry disagrees with reset",
    )?;
    for section in &elf.sections {
        if section.flags & SHF_ALLOC != 0 && section.size != 0 {
            require(
                section.flags & SHF_WRITE == 0
                    && section.kind != SHT_NOBITS
                    && segment.section_in_segment(section),
                "unexpected allocated section",
            )?;
        }
    }
    let text = elf
        .section_by_name(".text")
        .ok_or("expected executable .text in RX")?;
    require(
        text.flags == 6 && segment.section_in_segment(text),
        "expected executable .text in RX",
    )?;
    let start = text.addr as u64;
    let end = start + text.size as u64;
    let _ = vectors(rx, profile)?;
    let mut in_text = start >= BASE as u64 + VECTORS_SIZE as u64;
    if in_text {
        for index in 1..256 {
            let pointer = word(rx, index * 4)?;
            if pointer != 0 {
                let target = (pointer as u64) - 1;
                if !(target >= start && target + 2 <= end) {
                    in_text = false;
                    break;
                }
            }
        }
    }
    require(in_text, "vector outside .text")?;
    if let Some(limit) = player_rx_limit(profile) {
        let high = elf.label_high_page();
        let page = layout::proof_page(limit as u32);
        let valid = size == limit
            && high.is_some_and(|high| {
                high.addr == page
                    && high.size == layout::PAGE
                    && high.flags == 6
                    && segment.section_in_segment(high)
            });
        require(valid, &format!("expected player high page at {page:#010x}"))?;
        let [_, rx_kib, probe_page] = player_markers(&elf)?;
        if is_native_profile(profile) || elf.has_symbol(rx_kib) || elf.has_symbol(probe_page) {
            let symtab = elf.section_by_name(".symtab");
            require(
                symtab.is_some_and(|section| section.kind == SHT_SYMTAB),
                "expected native RX linker symbols",
            )?;
            for (name, value) in [(rx_kib, size as u32 / layout::KIB), (probe_page, page)] {
                let matches = elf.symbols_named(name);
                require(
                    matches.len() == 1 && matches[0].shndx == SHN_ABS && matches[0].value == value,
                    &format!("expected matching {name}"),
                )?;
            }
        }
    }
    let attrs = elf
        .section_by_name(".ARM.attributes")
        .ok_or("missing ARM attributes")?;
    let data = elf.section_slice(attrs)?;
    let tags = crate::elf::arm_attribute_tags(data)?;
    require(
        tags.get(&6) == Some(&10) && tags.get(&7) == Some(&77) && tags.get(&9) == Some(&2),
        "expected Armv7-M Thumb-2",
    )?;
    Ok(rx.to_vec())
}

impl<'a> Elf<'a> {
    fn label_high_page(&self) -> Option<&Section> {
        self.section_by_name(".high_page")
    }
}

use crate::elf::Section;

pub fn verify(slot: &[u8], raw: &[u8], profile: &str) -> Result<Vec<u8>, String> {
    let rx = unpack(slot, profile)?;
    require(rx == elf_rx(raw, profile)?, "RX differs from ELF")?;
    Ok(rx)
}

pub fn reference(slot: &[u8]) -> Result<String, String> {
    require(digest(slot) == FACTORY, "unknown slot SHA-256")?;
    let (rx, mirror) = layout(slot, 91)?;
    let sp = word(&rx, 0)?;
    let reset = word(&rx, 4)?;
    require(
        rx.len() == 157412 && mirror == 0xA58000 && sp == SP && reset == 0x0306_61A7,
        "unexpected installed profile",
    )?;
    Ok(format!(
        "installed 1.6.0 sha256={FACTORY} modules=91 RX={} mirror={mirror:#x}",
        rx.len()
    ))
}

pub fn target_dir() -> PathBuf {
    root_dir().join("target")
}

pub fn emit(path: &Path, content: &[u8], target: &Path) -> Result<String, String> {
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let absolute = absolute_lexical(path, &cwd);
    require(
        absolute.parent() == Some(target)
            && path.extension().and_then(|ext| ext.to_str()) == Some("candidate"),
        "output must be directly under target/ with suffix .candidate",
    )?;
    let target_meta = fs::symlink_metadata(target).map_err(|error| error.to_string())?;
    require(
        target_meta.file_type().is_dir() && !target_meta.file_type().is_symlink(),
        "output must be directly under target/ with suffix .candidate",
    )?;
    let file_name = path.file_name().ok_or_else(|| {
        "output must be directly under target/ with suffix .candidate".to_string()
    })?;
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(target.join(file_name))
        .map_err(|error| error.to_string())?;
    file.write_all(content).map_err(|error| error.to_string())?;
    Ok(format!(
        "{} bytes={} sha256={}",
        path.display(),
        content.len(),
        digest(content)
    ))
}

pub fn cli(args: &[String]) -> i32 {
    match run_cli(args) {
        Ok(()) => 0,
        Err(CliError { code, message }) => {
            eprint!("{message}");
            code
        }
    }
}

struct CliError {
    code: i32,
    message: String,
}

impl CliError {
    fn rejected(error: impl std::fmt::Display) -> Self {
        Self {
            code: 1,
            message: format!("Rejected: {error}\n"),
        }
    }
}

const USAGE: &str = "usage: nano <pack|unpack|verify|reference> ...
  pack <elf> [--profile virtual|hardware] [-o PATH]
  unpack <slot> [--profile PROFILE] [-o PATH]
  verify <slot> <elf> [--profile PROFILE]
  reference

The default profile is virtual. Unpack and verify also accept historical profiles.
";

fn run_cli(args: &[String]) -> Result<(), CliError> {
    let Some(action) = args.first().map(String::as_str) else {
        return Err(CliError {
            code: 2,
            message: USAGE.into(),
        });
    };
    if matches!(action, "-h" | "--help")
        || (action == "reference"
            && args
                .get(1)
                .is_some_and(|arg| matches!(arg.as_str(), "-h" | "--help")))
    {
        print!("{USAGE}");
        return Ok(());
    }
    let target = target_dir();
    if action == "reference" {
        let backup_text = read_bounded(&target.join("usb/backup-path"), 4096)
            .map_err(CliError::rejected)
            .and_then(|bytes| String::from_utf8(bytes).map_err(CliError::rejected))?;
        let backup = PathBuf::from(backup_text.trim());
        require(backup.is_absolute(), "expected absolute backup directory")
            .map_err(CliError::rejected)?;
        let slot = read_bounded(&backup.join("slot-0.bin"), SLOT).map_err(CliError::rejected)?;
        println!("{}", reference(&slot).map_err(CliError::rejected)?);
        return Ok(());
    }
    let mut profile = PLAYER_PROFILE.to_string();
    let mut output: Option<PathBuf> = None;
    let mut positionals = Vec::new();
    let mut index = 1;
    let mut options_done = false;
    while index < args.len() {
        let arg = &args[index];
        if !options_done && arg == "--" {
            options_done = true;
        } else if !options_done && (arg == "--profile" || arg.starts_with("--profile=")) {
            let value = if let Some(value) = arg.strip_prefix("--profile=") {
                value.to_string()
            } else {
                index += 1;
                args.get(index).cloned().ok_or_else(|| CliError {
                    code: 2,
                    message: "nano: --profile requires a value\n".into(),
                })?
            };
            let valid_profile = PROFILES.contains(&value.as_str())
                || (matches!(action, "unpack" | "verify") && image_limit(&value).is_ok());
            if !valid_profile {
                return Err(CliError {
                    code: 2,
                    message: format!("nano: invalid profile {value:?}\n"),
                });
            }
            profile = value;
        } else if !options_done
            && (arg == "-o" || arg == "--output" || arg.starts_with("--output="))
        {
            let value = if let Some(value) = arg.strip_prefix("--output=") {
                value.to_string()
            } else {
                index += 1;
                args.get(index).cloned().ok_or_else(|| CliError {
                    code: 2,
                    message: "nano: --output requires a value\n".into(),
                })?
            };
            output = Some(PathBuf::from(value));
        } else if !options_done && (arg == "-h" || arg == "--help") {
            print!("{USAGE}");
            return Ok(());
        } else {
            positionals.push(arg.clone());
        }
        index += 1;
    }
    match action {
        "pack" => {
            let elf_path = positionals.first().ok_or_else(|| CliError {
                code: 2,
                message: "nano pack: missing elf\n".into(),
            })?;
            if positionals.len() != 1 {
                return Err(CliError {
                    code: 2,
                    message: "nano pack: unexpected argument\n".into(),
                });
            }
            let raw = read_bounded(Path::new(elf_path), 32 << 20).map_err(CliError::rejected)?;
            let rx = elf_rx(&raw, &profile).map_err(CliError::rejected)?;
            let slot = pack(&rx, &profile).map_err(CliError::rejected)?;
            require(
                unpack(&slot, &profile).map_err(CliError::rejected)? == rx,
                "round trip failed",
            )
            .map_err(CliError::rejected)?;
            let output = output.unwrap_or_else(|| target.join(format!("{profile}.candidate")));
            let line = emit(&output, &slot, &target).map_err(CliError::rejected)?;
            println!("{line}");
            print_summary(&profile, &rx);
        }
        "unpack" => {
            let slot_path = positionals.first().ok_or_else(|| CliError {
                code: 2,
                message: "nano unpack: missing slot\n".into(),
            })?;
            if positionals.len() != 1 {
                return Err(CliError {
                    code: 2,
                    message: "nano unpack: unexpected argument\n".into(),
                });
            }
            let slot = read_bounded(Path::new(slot_path), SLOT).map_err(CliError::rejected)?;
            let rx = unpack(&slot, &profile).map_err(CliError::rejected)?;
            let output = output.unwrap_or_else(|| target.join(format!("{profile}.rx.candidate")));
            let line = emit(&output, &rx, &target).map_err(CliError::rejected)?;
            println!("{line}");
            print_summary(&profile, &rx);
        }
        "verify" => {
            if positionals.len() != 2 {
                return Err(CliError {
                    code: 2,
                    message: "nano verify: expected slot and elf\n".into(),
                });
            }
            let slot =
                read_bounded(Path::new(&positionals[0]), SLOT).map_err(CliError::rejected)?;
            let raw =
                read_bounded(Path::new(&positionals[1]), 32 << 20).map_err(CliError::rejected)?;
            let rx = verify(&slot, &raw, &profile).map_err(CliError::rejected)?;
            print_summary(&profile, &rx);
        }
        other => {
            return Err(CliError {
                code: 2,
                message: format!("nano: unknown action {other:?}\n"),
            });
        }
    }
    Ok(())
}

fn print_summary(profile: &str, rx: &[u8]) {
    let reset = vectors(rx, profile).unwrap_or(0);
    println!(
        "{profile} RX={} base={BASE:#010x} SP={SP:#010x} reset={reset:#010x} rx_sha256={}",
        rx.len(),
        digest(rx)
    );
}
