//! Offline Echo Nano diagnostic slot tooling and CLI.

use crate::elf::{EM_ARM, ET_EXEC, Elf, SHF_ALLOC, SHF_WRITE, SHN_ABS, SHT_NOBITS, SHT_SYMTAB};
use crate::sha256::digest;
use crate::split::Stores;
use crate::util::{absolute_lexical, read_bounded, root_dir};

use opendac::nano_layout::{self as layout, compatibility};
use opendac::{playback_store, signal_store};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const SLOT: usize = layout::SLOT_BYTES;
pub const FACTORY: &str = "20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45";
pub const BASE: u32 = layout::RX_BASE;
pub const SP: u32 = layout::STACK_TOP;
pub const PLAYER_PROFILE: &str = layout::PROFILE;
pub const TABLE: usize = layout::SLOT_HEADER_BYTES;
pub const CODE: usize = layout::SLOT_CODE_OFFSET;
pub const VECTORS_SIZE: usize = layout::VECTORS_BYTES as usize;

pub const PROFILES: &[&str] = &[PLAYER_PROFILE];

pub fn player_rx_limit(profile: &str) -> Option<usize> {
    if profile == PLAYER_PROFILE {
        Some(layout::RX_BYTES as usize)
    } else {
        compatibility::player_rx_bytes(profile).map(|bytes| bytes as usize)
    }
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

/// First sector of the canonical standard split player slot.
pub fn signal_header() -> [u8; 512] {
    let rx_end = (CODE + layout::RX_BYTES as usize).next_multiple_of(4);
    let end = rx_end + (layout::COMPANION_BYTES as usize).next_multiple_of(SECTOR_BYTES);
    header(end, layout::SLOT_LABEL).0
}

pub fn pack(rx: &[u8], profile: &str) -> Result<Vec<u8>, String> {
    require(profile == PLAYER_PROFILE, "unknown writable profile")?;
    canonical_slot(rx, profile, layout::SLOT_LABEL, None)
}

/// Pack a player ELF, requiring its bound companion.
pub fn pack_elf(raw: &[u8], profile: &str) -> Result<Vec<u8>, String> {
    let (rx, stores) = elf_rx_with_stores(raw, profile)?;
    match crate::split::module(raw)? {
        Some(module) => pack_split(&rx, &module, stores, profile),
        None => Err("missing split decoder".into()),
    }
}

pub(crate) const SECTOR_BYTES: usize = TABLE;
pub(crate) const SPLIT_DESTINATION: u32 = layout::COMPANION_BASE;

const _: () = {
    let end = CODE + layout::RX_BYTES as usize + layout::COMPANION_BYTES as usize;
    assert!(end.next_multiple_of(0x4000) + TABLE <= signal_store::OFFSET);
    assert!(signal_store::OFFSET + signal_store::BYTES == playback_store::OFFSET);
    assert!(playback_store::OFFSET + playback_store::BYTES <= SLOT);
};

fn pack_split(
    rx: &[u8],
    companion: &[u8],
    stores: Stores<'_>,
    profile: &str,
) -> Result<Vec<u8>, String> {
    require(
        profile == PLAYER_PROFILE
            && !companion.is_empty()
            && companion.len() <= layout::COMPANION_BYTES as usize,
        "invalid split player profile or companion size",
    )?;
    require(
        stores.playback.is_none()
            || (stores.signal.is_some() && companion.len() == layout::COMPANION_BYTES as usize),
        "playback store requires SIG1 and a full split companion",
    )?;
    let mut slot = canonical_slot(rx, profile, layout::SLOT_LABEL, Some(companion))?;
    for (offset, store) in [
        (signal_store::OFFSET, stores.signal),
        (playback_store::OFFSET, stores.playback),
    ] {
        if let Some(store) = store {
            slot[offset..offset + store.len()].copy_from_slice(store);
        }
    }
    Ok(slot)
}

fn canonical_slot(
    rx: &[u8],
    profile: &str,
    label: &str,
    companion: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    vectors(rx, profile)?;
    if let Some(limit) = player_rx_limit(profile) {
        require(rx.len() == limit, "incorrect player RX size")?;
    }
    let mut slot = vec![0u8; SLOT];
    let rx_end = (CODE + rx.len() + 3) & !3;
    let companion_size = companion.map_or(0, |data| data.len().next_multiple_of(SECTOR_BYTES));
    let end = rx_end + companion_size;
    let (h, mirror) = header(end, label);
    slot[..TABLE].copy_from_slice(&h);
    slot[mirror as usize..mirror as usize + TABLE].copy_from_slice(&h);
    put_u32(&mut slot, TABLE, BASE);
    put_u32(&mut slot, TABLE + 4, 1 + u32::from(companion.is_some()));
    let module = [
        BASE + CODE as u32 - TABLE as u32,
        BASE,
        rx.len() as u32,
        BASE + rx_end as u32 - TABLE as u32,
        BASE,
        0,
        SP,
        0,
    ];
    for (index, value) in module.iter().enumerate() {
        put_u32(&mut slot, TABLE + 8 + index * 4, *value);
    }
    slot[CODE..CODE + rx.len()].copy_from_slice(rx);
    if let Some(companion) = companion {
        let entry = TABLE + 8 + 32;
        put_u32(&mut slot, entry, BASE + (rx_end - TABLE) as u32);
        put_u32(&mut slot, entry + 4, SPLIT_DESTINATION);
        put_u32(&mut slot, entry + 8, companion_size as u32);
        slot[rx_end..rx_end + companion.len()].copy_from_slice(companion);
    }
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
    slot_stores(slot, &rx)?;
    let historical_label;
    let expected_label = if profile == PLAYER_PROFILE {
        layout::SLOT_LABEL
    } else {
        historical_label = format!("EchoLab {profile}");
        &historical_label
    };
    require(
        canonical_slot(&rx, profile, expected_label, None)? == slot,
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
    elf_rx_with_stores(raw, profile).map(|(rx, _)| rx)
}

fn elf_rx_with_stores<'a>(raw: &'a [u8], profile: &str) -> Result<(Vec<u8>, Stores<'a>), String> {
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
    let extension = crate::split::extension(&elf)?;
    require(
        loads.len() == 1 + usize::from(extension.is_some()),
        "unexpected PT_LOAD count",
    )?;
    let segment = loads
        .into_iter()
        .find(|load| load.vaddr == BASE)
        .ok_or("missing resident RX segment")?;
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
                    && (segment.section_in_segment(section)
                        || extension.is_some_and(|(ext, _)| std::ptr::eq(ext, section))),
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
        if profile == PLAYER_PROFILE
            || compatibility::player_rx_bytes(profile).is_some()
            || elf.has_symbol(rx_kib)
            || elf.has_symbol(probe_page)
        {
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
    let stores = crate::split::stores(&elf, rx)?;
    require(
        stores.signal.is_none() || (profile == PLAYER_PROFILE && extension.is_some()),
        "signal store requires a standard split player ELF",
    )?;
    Ok((rx.to_vec(), stores))
}

impl<'a> Elf<'a> {
    fn label_high_page(&self) -> Option<&Section> {
        self.section_by_name(".high_page")
    }
}

use crate::elf::Section;

pub fn verify(slot: &[u8], raw: &[u8], profile: &str) -> Result<Vec<u8>, String> {
    if let Some(companion) = crate::split::module(raw)? {
        let (rx, stores) = elf_rx_with_stores(raw, profile)?;
        verify_split_slot(slot, &rx, &companion, stores, profile)?;
        return Ok(rx);
    }
    let rx = unpack(slot, profile)?;
    require(rx == elf_rx(raw, profile)?, "RX differs from ELF")?;
    Ok(rx)
}

fn slot_stores<'a>(slot: &'a [u8], rx: &[u8]) -> Result<Stores<'a>, String> {
    let signal = &slot[signal_store::OFFSET..signal_store::OFFSET + signal_store::BYTES];
    let playback = &slot[playback_store::OFFSET..playback_store::OFFSET + playback_store::BYTES];
    Ok(Stores {
        signal: signal_store::validate(rx, signal)?.then_some(signal),
        playback: playback_store::validate(rx, playback)?.then_some(playback),
    })
}

/// Verify the canonical release slot and its resident seals without an ELF.
pub fn verify_player_slot(slot: &[u8]) -> Result<(), String> {
    require(slot.len() == SLOT, "wrong slot size")?;
    let rx_end = CODE + layout::RX_BYTES as usize;
    let companion_start = rx_end.next_multiple_of(4);
    let rx = &slot[CODE..rx_end];
    let companion = &slot[companion_start..companion_start + layout::COMPANION_BYTES as usize];
    let stores = slot_stores(slot, rx)?;
    require(
        pack_split(rx, companion, stores, PLAYER_PROFILE)? == slot,
        "noncanonical split player slot",
    )?;
    opendac::player_image::verify_companion(rx, companion)?;
    Ok(())
}

fn verify_split_slot(
    slot: &[u8],
    rx: &[u8],
    companion: &[u8],
    stores: Stores<'_>,
    profile: &str,
) -> Result<(), String> {
    require(slot.len() == SLOT, "wrong slot size")?;
    // The canonical comparison covers even bytes the saved Loader ignores,
    // including unused descriptors, padding, and bytes beyond the mirror.
    require(
        pack_split(rx, companion, stores, profile)? == slot,
        "noncanonical split player slot or payload differs from ELF",
    )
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
  pack <elf> [--profile player] [-o PATH]
  unpack <slot> [--profile PROFILE] [-o PATH]
  verify <slot> <elf> [--profile PROFILE]
  reference

The default profile is player. Unpack and verify also accept historical profiles.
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
            let slot = pack_elf(&raw, &profile).map_err(CliError::rejected)?;
            require(
                verify(&slot, &raw, &profile).map_err(CliError::rejected)? == rx,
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

#[cfg(test)]
mod split_slot_tests {
    use super::*;

    fn resident() -> Vec<u8> {
        let mut rx = vec![0; layout::RX_BYTES as usize];
        put_u32(&mut rx, 0, SP);
        for index in (1..256).filter(|i| !matches!(i, 7 | 8 | 9 | 10 | 13)) {
            put_u32(&mut rx, index * 4, BASE + VECTORS_SIZE as u32 + 1);
        }

        rx
    }

    #[test]
    fn standard_slot_carries_only_bound_stores() {
        let mut rx = resident();
        let companion = vec![0xa5; layout::COMPANION_BYTES as usize];
        let companion_seal = companion.chunks_exact(4).fold(0x811c9dc5u32, |hash, word| {
            (hash ^ u32::from_le_bytes(word.try_into().unwrap())).wrapping_mul(0x01000193)
        });
        put_u32(
            &mut rx,
            layout::COMPANION_CHECKSUM_OFFSET as usize,
            companion_seal,
        );
        let legacy = pack_split(&rx, &companion, Stores::default(), PLAYER_PROFILE).unwrap();
        verify_player_slot(&legacy).unwrap();
        assert_eq!(&legacy[..TABLE], &signal_header());
        let playback = [0; playback_store::BYTES];
        let without_sig1 = Stores {
            signal: None,
            playback: Some(&playback),
        };
        assert_eq!(
            pack_split(&rx, &companion, without_sig1, PLAYER_PROFILE).unwrap_err(),
            "playback store requires SIG1 and a full split companion",
        );

        const MARKER: usize = VECTORS_SIZE + 16;
        const LEN: usize = 36;
        let mut store = [0; signal_store::BYTES];
        rx[MARKER..MARKER + 8].copy_from_slice(b"ODSIG120");
        for index in 0..2 {
            let start = index * 16384;
            let payload = &mut store[start..start + LEN];
            payload[..4].copy_from_slice(b"SIG1");
            for (i, value) in [1, index as u32 + 1, LEN as u32, 33, 35, 144, 8]
                .into_iter()
                .enumerate()
            {
                put_u32(payload, 4 + i * 4, value);
            }
            put_u32(&mut rx, MARKER + 8 + index * 8, LEN as u32);
            put_u32(&mut rx, MARKER + 12 + index * 8, crate::zip::crc32(payload));
        }
        assert_eq!(signal_store::validate(&rx, &store), Ok(true));
        assert!(
            verify_player_slot(
                &pack_split(&rx, &companion, Stores::default(), PLAYER_PROFILE).unwrap()
            )
            .is_err()
        );
        let stores = Stores {
            signal: Some(&store),
            playback: None,
        };
        let mut slot = pack_split(&rx, &companion, stores, PLAYER_PROFILE).unwrap();
        assert_eq!(
            slot_stores(&slot, &rx).unwrap().signal,
            Some(store.as_slice())
        );
        assert_eq!(&slot[..TABLE], &signal_header());
        let (_, mirror) = layout(&slot, 2).unwrap();
        assert_eq!(
            &slot[mirror as usize..mirror as usize + TABLE],
            &signal_header()
        );
        verify_player_slot(&slot).unwrap();
        verify_split_slot(&slot, &rx, &companion, stores, PLAYER_PROFILE).unwrap();

        for offset in [
            CODE + MARKER,
            CODE + MARKER + 12,
            signal_store::OFFSET - 1,
            signal_store::OFFSET + LEN - 1,
            signal_store::OFFSET + LEN,
            signal_store::OFFSET + 16384 + LEN - 1,
            playback_store::OFFSET,
            playback_store::OFFSET + playback_store::BYTES - 1,
            playback_store::OFFSET + playback_store::BYTES,
        ] {
            slot[offset] ^= 1;
            assert!(
                verify_player_slot(&slot).is_err(),
                "accepted mutation at {offset:#x}"
            );
            assert!(verify_split_slot(&slot, &rx, &companion, stores, PLAYER_PROFILE).is_err());
            slot[offset] ^= 1;
        }

        use playback_store as play;
        let mut screens = [0; play::BYTES];
        for screen in play::Screen::ALL {
            let payload = &mut screens[screen.offset()..][..520];
            payload[..4].copy_from_slice(b"PLY1");
            for (i, value) in [
                1,
                screen as u32,
                520,
                play::ENTRY,
                (play::OFFSET + screen.offset()) as u32,
                play::BASE,
                0,
            ]
            .into_iter()
            .enumerate()
            {
                put_u32(payload, 4 + i * 4, value);
            }
            payload[519] = screen as u8;
        }
        let start = MARKER + 24;
        rx[start..start + play::DIRECTORY].copy_from_slice(&play::directory(&screens).unwrap());
        let paired = Stores {
            signal: Some(&store),
            playback: Some(&screens),
        };
        let mut slot = pack_split(&rx, &companion, paired, PLAYER_PROFILE).unwrap();
        verify_player_slot(&slot).unwrap();
        verify_split_slot(&slot, &rx, &companion, paired, PLAYER_PROFILE).unwrap();
        for offset in [
            CODE + start,
            CODE + start + 8,
            play::OFFSET + 519,
            play::OFFSET + play::EXTENT + 519,
            play::OFFSET + 520,
            play::OFFSET + play::BYTES,
        ] {
            slot[offset] ^= 1;
            assert!(
                verify_player_slot(&slot).is_err(),
                "accepted mutation at {offset:#x}"
            );
            slot[offset] ^= 1;
        }
    }

    #[test]
    fn split_slot_uses_canonical_descriptors_and_rejects_mutations() {
        let rx = resident();
        // Test both a companion shorter than the old mirror span and one
        // whose payload overwrites the old mirror.
        for size in [4, 39_380, layout::COMPANION_BYTES as usize] {
            let companion = vec![0xa5; size];
            let unified = pack(&rx, PLAYER_PROFILE).unwrap();
            let mut slot = pack_split(&rx, &companion, Stores::default(), PLAYER_PROFILE).unwrap();
            let source = CODE + rx.len();
            let padded = size.next_multiple_of(SECTOR_BYTES);
            let end = source + padded;
            let mirror = end.next_multiple_of(0x4000);
            let module = TABLE + 8 + 32;
            assert_eq!(word(&slot, 0x70).unwrap() as usize, end - TABLE);
            assert_eq!(word(&slot, TABLE + 4).unwrap(), 2);
            assert_eq!(slot[TABLE + 8..module], unified[TABLE + 8..module]);
            assert_eq!(word(&slot, module).unwrap(), BASE + (source - TABLE) as u32);
            assert_eq!(word(&slot, module + 4).unwrap(), SPLIT_DESTINATION);
            assert_eq!(word(&slot, module + 8).unwrap() as usize, padded);
            assert_eq!(&slot[source..source + size], companion.as_slice());
            assert!(slot[source + size..mirror].iter().all(|&b| b == 0));
            assert_eq!(slot[..TABLE], slot[mirror..mirror + TABLE]);
            assert!(unpack(&slot, PLAYER_PROFILE).is_err());
            assert!(
                verify_split_slot(&unified, &rx, &companion, Stores::default(), PLAYER_PROFILE)
                    .is_err()
            );
            verify_split_slot(&slot, &rx, &companion, Stores::default(), PLAYER_PROFILE).unwrap();

            for offset in [
                0x70,
                0x1F4,
                TABLE,
                TABLE + 4,
                TABLE + 0x18,
                module,
                module + 4,
                module + 8,
                module + 12,
                module + 20,
                module + 24,
                module + 28,
                CODE - 1,
                CODE,
                source,
                source + size,
                end,
                mirror + TABLE - 1,
                SLOT - 1,
            ] {
                slot[offset] ^= 1;
                assert!(
                    verify_split_slot(&slot, &rx, &companion, Stores::default(), PLAYER_PROFILE)
                        .is_err(),
                    "accepted mutation at {offset:#x}",
                );
                slot[offset] ^= 1;
            }
        }
        assert!(pack_split(&rx, &[], Stores::default(), PLAYER_PROFILE).is_err());
        let too_large = vec![0; layout::COMPANION_BYTES as usize + 1];
        assert!(pack_split(&rx, &too_large, Stores::default(), PLAYER_PROFILE).is_err());
    }
}
