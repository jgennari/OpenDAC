//! Decode the Nano firmware image formats used by the emulator.

use opendac::nano_layout::{
    CAL_RETAINED_BYTES, CAL_RX_BASE, CATALOG_BYTES, CORE_A_EXTENSION_BASE as EXTENSION_BASE,
    CORE_A_EXTENSION_BYTES, FOREGROUND_BYTES, FOREGROUND_END, FOREGROUND_START,
    RX_BASE as BASE, RX_BYTES, SLOT_BYTES as SLOT, SLOT_CODE_OFFSET as CODE,
    SLOT_HEADER_BYTES as HEADER, SLOT_LABEL, STACK_TOP as STACK, VECTORS_BYTES, compatibility,
};
use opendac::playback_store::{self, BYTES as PLAYBACK_BYTES, OFFSET as PLAYBACK_OFFSET};
use opendac::signal_store::{self, BYTES as SIGNAL_BYTES, OFFSET as SIGNAL_OFFSET};

const VECTORS: usize = VECTORS_BYTES as usize;
const MAX_RX: usize = RX_BYTES as usize;
const ELF_MAGIC: &[u8] = b"\x7fELF";
const SHDR: usize = 40;

// Legacy images delivered CAL via the SYSRAM catalog and copied it at Reset.
pub(super) const LEGACY_CATALOG_BASE: u32 = 0x0302_4000;
pub(super) const LEGACY_RETENTION_BASE: u32 = LEGACY_CATALOG_BASE + CATALOG_BYTES;
pub(super) use opendac::nano_layout::{
    CATALOG_BASE as HIGH_CATALOG_BASE, COMPANION_BASE, COMPANION_END,
};
const CAL_SLOT_BYTES: usize = CAL_RETAINED_BYTES as usize;
const EXTENSION_BYTES: usize = CORE_A_EXTENSION_BYTES as usize;
const COMPANION_BYTES: usize = opendac::nano_layout::COMPANION_BYTES as usize;
const COMPANION_ENTRY: usize = HEADER + 8 + 32;

pub(super) struct Image<'a> {
    pub rx: &'a [u8],
    pub extension: Option<&'a [u8]>,
    pub cal: Option<CalModule<'a>>,
    pub signals: Option<SignalStore<'a>>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub foreground_used: Option<u32>,
}

pub(super) struct SignalStore<'a> {
    pub header: &'a [u8; HEADER],
    pub bytes: &'a [u8; SIGNAL_BYTES],
    pub playback: Option<&'a [u8; PLAYBACK_BYTES]>,
}

fn signals<'a>(
    rx: &[u8],
    header: Option<&'a [u8]>,
    bytes: Option<&'a [u8]>,
    playback: Option<&'a [u8]>,
) -> Result<Option<SignalStore<'a>>, String> {
    let playback = match playback {
        Some(bytes) => {
            let bytes: &[u8; PLAYBACK_BYTES] = bytes
                .try_into()
                .map_err(|_| "invalid playback store size")?;
            if !playback_store::validate(rx, bytes)? {
                return Err(".play_store requires a resident descriptor".into());
            }
            Some(bytes)
        }
        None => {
            playback_store::validate(rx, &[0; PLAYBACK_BYTES])?;
            None
        }
    };
    if playback.is_some() && (header.is_none() || bytes.is_none()) {
        return Err("playback store requires SIG1 and its header".into());
    }
    match (header, bytes) {
        (Some(header), Some(bytes)) => {
            let header: &[u8; HEADER] = header
                .try_into()
                .map_err(|_| "invalid signal header size")?;
            let bytes: &[u8; SIGNAL_BYTES] =
                bytes.try_into().map_err(|_| "invalid signal store size")?;
            if !signal_store::validate(rx, bytes)? {
                return Err("ELF signal sections have no resident descriptor".into());
            }
            Ok(Some(SignalStore {
                header,
                bytes,
                playback,
            }))
        }
        (None, None) => {
            signal_store::validate(rx, &[0; SIGNAL_BYTES])?;
            Ok(None)
        }
        _ => Err("incomplete ELF signal store sections".into()),
    }
}

pub(super) struct CalModule<'a> {
    pub size: usize,
    pub bytes: Option<&'a [u8]>,
}

/// Decode a Nano slot, ODP1 container, ARM ELF32 executable, or bare RX bytes.
pub(super) fn decode(data: &[u8]) -> Result<Image<'_>, String> {
    if data.starts_with(opendac::player_image::MAGIC) {
        let (rx, companion) = opendac::player_image::decode(data)?;
        vectors(rx, MAX_RX)?;
        signals(rx, None, None, None)?;
        return Ok(with_companion(rx, companion));
    }
    if data.starts_with(ELF_MAGIC) {
        return elf(data);
    }
    if data.len() == SLOT
        || data.get(0x10..0x18) == Some(b"Rockchip")
        || data.get(0x1f8..HEADER) == Some(b"RKnanoFW")
    {
        return candidate(data);
    }
    vectors(data, MAX_RX)?;
    Ok(Image {
        rx: data,
        signals: signals(data, None, None, None)?,
        extension: None,
        cal: None,
        foreground_used: None,
    })
}

fn checked_slice(data: &[u8], start: usize, len: usize) -> Result<&[u8], String> {
    start
        .checked_add(len)
        .and_then(|end| data.get(start..end))
        .ok_or_else(|| "image range outside file".into())
}

fn word(data: &[u8], offset: usize) -> Result<u32, String> {
    let bytes = checked_slice(data, offset, 4)?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn half(data: &[u8], offset: usize) -> Result<u16, String> {
    let bytes = checked_slice(data, offset, 2)?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn vectors(payload: &[u8], limit: usize) -> Result<u32, String> {
    if !(VECTORS + 2..=limit).contains(&payload.len()) || !payload.len().is_multiple_of(2) {
        return Err("invalid Nano RX size".into());
    }
    if word(payload, 0)? != STACK {
        return Err("invalid Nano initial stack pointer".into());
    }
    let code = BASE + VECTORS as u32..=BASE + payload.len() as u32 - 2;
    for index in 1..VECTORS / 4 {
        let pointer = word(payload, index * 4)?;
        let valid = if matches!(index, 7 | 8 | 9 | 10 | 13) {
            pointer == 0
        } else {
            pointer & 1 == 1 && code.contains(&(pointer & !1))
        };
        if !valid {
            return Err(format!("invalid Nano vector {index}"));
        }
    }
    word(payload, 4)
}

pub(super) fn validate_release_slot(data: &[u8]) -> Result<(), String> {
    if data.len() != SLOT {
        return Err("invalid Nano slot size".into());
    }
    if data[0x30..0x50].split(|&byte| byte == 0).next() != Some(SLOT_LABEL.as_bytes()) {
        return Err("expected an OpenDAC player slot".into());
    }
    if word(data, HEADER + 4)? != 2 || word(data, COMPANION_ENTRY + 8)? as usize != COMPANION_BYTES
    {
        return Err("expected a full split player companion".into());
    }
    let image = candidate(data)?;
    let companion = checked_slice(
        data,
        (CODE + image.rx.len()).next_multiple_of(4),
        COMPANION_BYTES,
    )?;
    opendac::player_image::verify_companion(image.rx, companion).map_err(Into::into)
}

fn slot_header(name: &[u8], end: usize) -> [u8; HEADER] {
    let mirror = end.next_multiple_of(0x4000);
    let mut prefix = [0; HEADER];
    prefix[..4].copy_from_slice(&[0, 0x20, 1, 1]);
    prefix[0x10..0x18].copy_from_slice(b"Rockchip");
    prefix[0x30..0x30 + name.len()].copy_from_slice(name);
    prefix[0x1f8..HEADER].copy_from_slice(b"RKnanoFW");
    for (offset, value) in [
        (0x0c, 0x7654_3210),
        (0x50, 4),
        (0x54, HEADER as u32),
        (0x5c, HEADER as u32),
        (0x64, HEADER as u32),
        (0x6c, HEADER as u32),
        (0x70, (end - HEADER) as u32),
        (0x19c, 1),
        (0x1f4, mirror as u32),
    ] {
        prefix[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    prefix
}

fn candidate(data: &[u8]) -> Result<Image<'_>, String> {
    if data.len() != SLOT {
        return Err("invalid Nano slot size".into());
    }
    let label = &data[0x30..0x50];
    let name = label.split(|&byte| byte == 0).next().unwrap_or_default();
    let player_slot = name == SLOT_LABEL.as_bytes();
    let historical_profile = name.strip_prefix(b"EchoLab ");
    let limit = if player_slot {
        MAX_RX
    } else {
        historical_profile
            .and_then(compatibility::diagnostic_rx_limit)
            .ok_or("unsupported Nano slot profile")?
    };
    let size = word(data, 0x210)? as usize;
    if player_slot && size != limit {
        return Err("invalid player RX size".into());
    }
    let payload = checked_slice(data, CODE, size)?;
    vectors(payload, limit)?;

    let rx_end = (CODE + size).next_multiple_of(4);
    let count = word(data, HEADER + 4)?;
    let companion_size = match count {
        1 => 0,
        2 if player_slot => {
            let size = word(data, COMPANION_ENTRY + 8)? as usize;
            if size != COMPANION_BYTES
                && (size == 0
                    || size > (BASE - LEGACY_RETENTION_BASE) as usize
                    || !size.is_multiple_of(HEADER))
            {
                return Err("invalid split Nano slot companion size".into());
            }
            size
        }
        _ => return Err("unsupported Nano slot module count".into()),
    };

    // Match the canonical slot encoding from xtask::nano, including its zero
    // padding and unused descriptors read by the Nano bootloader.
    let end = rx_end + companion_size;
    let mirror = end.next_multiple_of(0x4000);
    let mut prefix = [0; CODE];
    prefix[..HEADER].copy_from_slice(&slot_header(name, end));
    for (offset, value) in [
        (0x200, BASE),
        (0x204, count),
        (0x208, BASE + (CODE - HEADER) as u32),
        (0x20c, BASE),
        (0x210, size as u32),
        (0x214, BASE + (rx_end - HEADER) as u32),
        (0x218, BASE),
        (0x220, STACK),
    ] {
        prefix[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    if companion_size != 0 {
        for (index, value) in [
            BASE + (rx_end - HEADER) as u32,
            COMPANION_BASE,
            companion_size as u32,
        ]
        .into_iter()
        .enumerate()
        {
            let offset = COMPANION_ENTRY + index * 4;
            prefix[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    let signal = &data[SIGNAL_OFFSET..SIGNAL_OFFSET + SIGNAL_BYTES];
    let playback = &data[PLAYBACK_OFFSET..PLAYBACK_OFFSET + PLAYBACK_BYTES];
    if data[..CODE] != prefix
        || data[mirror..mirror + HEADER] != prefix[..HEADER]
        || data[CODE + size..rx_end].iter().any(|&byte| byte != 0)
        || data[end..mirror].iter().any(|&byte| byte != 0)
        || data[mirror + HEADER..SIGNAL_OFFSET]
            .iter()
            .chain(&data[SIGNAL_OFFSET + SIGNAL_BYTES..PLAYBACK_OFFSET])
            .chain(&data[PLAYBACK_OFFSET + PLAYBACK_BYTES..])
            .any(|&byte| byte != 0)
        || (!player_slot && signal.iter().any(|&byte| byte != 0))
    {
        return Err("noncanonical Nano slot layout".into());
    }
    let has_signal = signal_store::validate(payload, signal)?;
    let has_playback = playback_store::validate(payload, playback)?;
    if has_playback && (!has_signal || !player_slot || companion_size != COMPANION_BYTES) {
        return Err("playback store requires SIG1 and a full split companion".into());
    }
    let mut image = with_companion(payload, &data[rx_end..end]);
    if has_signal {
        image.signals = Some(SignalStore {
            header: data[..HEADER].try_into().unwrap(),
            bytes: signal.try_into().unwrap(),
            playback: has_playback.then(|| playback.try_into().unwrap()),
        });
    }
    Ok(image)
}

fn with_companion<'a>(rx: &'a [u8], companion: &'a [u8]) -> Image<'a> {
    // Slots and ODP1 describe a single contiguous load, without a CAL boundary.
    // Splitting at the current boundary still loads every v1.0.x byte at its
    // original address. The guest uses its own symbols for the actual CAL copy.
    let (cal, extension) = if companion.len() == COMPANION_BYTES {
        let (cal, extension) = companion.split_at(CAL_SLOT_BYTES);
        (cal, Some(extension))
    } else {
        (companion, None)
    };
    // Loader descriptors and ODP1 lengths describe the delivered bytes.
    // The linked ELF identifies the unpadded CAL length.
    Image {
        rx,
        signals: None,
        extension,
        cal: (!cal.is_empty()).then_some(CalModule {
            size: cal.len(),
            bytes: Some(cal),
        }),
        foreground_used: None,
    }
}

fn elf(data: &[u8]) -> Result<Image<'_>, String> {
    const ELF_HEADER: usize = 52;
    const PHDR: usize = 32;
    let header = checked_slice(data, 0, ELF_HEADER)?;
    if header[4..7] != [1, 1, 1] // ELF32, little-endian, current identifier
        || half(header, 16)? != 2 // ET_EXEC
        || half(header, 18)? != 40 // EM_ARM
        || word(header, 20)? != 1
        || half(header, 40)? as usize != ELF_HEADER
        || half(header, 42)? as usize != PHDR
    {
        return Err("expected a little-endian ARM ELF32 executable".into());
    }
    let phoff = word(header, 28)? as usize;
    let phnum = half(header, 44)? as usize;
    if phoff < ELF_HEADER || phnum == 0 || phnum == 0xffff {
        return Err("invalid ELF program table".into());
    }
    let programs = checked_slice(data, phoff, phnum * PHDR)?;
    let mut load = None;
    let mut extension = None;
    for ph in programs.chunks_exact(PHDR) {
        let kind = word(ph, 0)?;
        if kind == 0 {
            continue;
        }
        let offset = word(ph, 4)? as usize;
        let size = word(ph, 16)? as usize;
        let segment = checked_slice(data, offset, size)?;
        if matches!(kind, 2 | 3) {
            return Err("expected a static Nano executable".into());
        }
        if kind != 1 {
            continue;
        }
        let addr = word(ph, 8)?;
        let dest = match addr {
            BASE => &mut load,
            EXTENSION_BASE if size == EXTENSION_BYTES => &mut extension,
            compatibility::SPLIT_V1_0_EXTENSION_BASE
                if size == compatibility::SPLIT_V1_0_EXTENSION_BYTES as usize =>
            {
                &mut extension
            }
            _ => return Err("invalid ELF RX load address or size".into()),
        };
        let align = word(ph, 28)? as usize;
        if dest.is_some()
            || offset < phoff + programs.len()
            || word(ph, 12)? != addr
            || word(ph, 20)? as usize != size
            || word(ph, 24)? != 5
            || (align > 1 && (!align.is_power_of_two() || offset % align != addr as usize % align))
        {
            return Err("invalid file-backed ELF RX load".into());
        }
        *dest = Some((offset, segment));
    }
    let (offset, payload) = load.ok_or("missing ELF RX load")?;
    if let Some((ext_offset, ext)) = extension
        && (payload.len() != MAX_RX
            || (offset < ext_offset + ext.len() && ext_offset < offset + payload.len()))
    {
        return Err("invalid paired ELF RX loads".into());
    }
    let reset = vectors(payload, MAX_RX)?;
    if word(header, 24)? != reset {
        return Err("ELF entry disagrees with reset vector".into());
    }

    // Stripped images may omit the section table. If present, allocated
    // sections must agree with the single file-backed load mapping.
    let shoff = word(header, 32)? as usize;
    let shnum = half(header, 48)? as usize;
    let shstr = half(header, 50)? as usize;
    if shoff == 0 && shnum == 0 && shstr == 0 {
        if extension.is_some() {
            return Err("missing paired ELF section and binding metadata".into());
        }
        return Ok(Image {
            rx: payload,
            signals: signals(payload, None, None, None)?,
            extension: None,
            cal: None,
            foreground_used: None,
        });
    }
    if shoff < ELF_HEADER || shnum == 0 || shstr >= shnum || half(header, 46)? as usize != SHDR {
        return Err("invalid ELF section table".into());
    }
    let sections = checked_slice(data, shoff, shnum * SHDR)?;
    for sh in sections.chunks_exact(SHDR) {
        let kind = word(sh, 4)?;
        let flags = word(sh, 8)?;
        let size = word(sh, 20)? as usize;
        if kind == 0 || size == 0 {
            continue;
        }
        let file = word(sh, 16)? as usize;
        if kind != 8 {
            checked_slice(data, file, size)?;
        }
        if flags & 2 != 0 {
            let addr = word(sh, 12)?;
            let (base, offset, load) = match extension {
                Some((offset, load)) if (extension_base(load)..COMPANION_END).contains(&addr) => {
                    (extension_base(load), offset, load)
                }
                _ => (BASE, offset, payload),
            };
            let relative = file
                .checked_sub(offset)
                .ok_or("allocated ELF section starts before its RX load")?;
            if flags & 1 != 0
                || kind == 8
                || addr.checked_sub(base).map(|addr| addr as usize) != Some(relative)
            {
                return Err("allocated ELF section disagrees with RX mapping".into());
            }
            checked_slice(load, relative, size)?;
        }
    }
    elf_metadata(data, (offset, payload), extension, sections, shstr)
}

fn extension_base(extension: &[u8]) -> u32 {
    COMPANION_END - extension.len() as u32
}

fn section_data<'a>(data: &'a [u8], sh: &[u8]) -> Result<&'a [u8], String> {
    checked_slice(data, word(sh, 16)? as usize, word(sh, 20)? as usize)
}

fn string_at(table: &[u8], offset: u32) -> Result<&[u8], String> {
    let tail = table
        .get(offset as usize..)
        .ok_or("invalid ELF string offset")?;
    let end = tail
        .iter()
        .position(|&byte| byte == 0)
        .ok_or("unterminated ELF string")?;
    Ok(&tail[..end])
}

fn elf_metadata<'a>(
    data: &'a [u8],
    resident: (usize, &'a [u8]),
    extension: Option<(usize, &'a [u8])>,
    sections: &[u8],
    shstr: usize,
) -> Result<Image<'a>, String> {
    const SYMBOL: usize = 16;
    let headers = sections.chunks_exact(SHDR);
    let (rx_offset, rx) = resident;
    let mut bytes = None;
    let mut named_extension = false;
    let mut signal_header = None;
    let mut signal_bytes = None;
    let mut playback_bytes = None;
    if shstr != 0 {
        let sh = headers.clone().nth(shstr).unwrap();
        if word(sh, 4)? != 3 {
            return Err("invalid ELF section names".into());
        }
        let names = section_data(data, sh)?;
        for sh in headers.clone().skip(1) {
            let name = string_at(names, word(sh, 0)?)?;
            match name {
                b".sig_header" | b".sig_store" | b".play_store" => {
                    let section = match name {
                        b".sig_header" => &mut signal_header,
                        b".sig_store" => &mut signal_bytes,
                        _ => &mut playback_bytes,
                    };
                    if section.is_some() || word(sh, 4)? != 1 || word(sh, 8)? & 2 != 0 {
                        return Err(
                            "expected unique nonallocated module store PROGBITS sections"
                                .into(),
                        );
                    }
                    let file = word(sh, 16)? as usize;
                    let bytes = section_data(data, sh)?;
                    let overlaps =
                        |offset, size| file < offset + size && offset < file + bytes.len();
                    if overlaps(rx_offset, rx.len())
                        || extension.is_some_and(|(offset, ext)| overlaps(offset, ext.len()))
                    {
                        return Err("module store section overlaps an ELF RX load".into());
                    }
                    *section = Some(bytes);
                }
                b".cal_module" => {
                    if bytes.is_some() || word(sh, 4)? != 1 || word(sh, 8)? & 2 != 0 {
                        return Err("expected one nonallocated .cal_module PROGBITS section".into());
                    }
                    let file = word(sh, 16)? as usize;
                    let cal = section_data(data, sh)?;
                    if let Some((ext_offset, ext)) = extension {
                        let overlaps =
                            |offset, size| file < offset + size && offset < file + cal.len();
                        if overlaps(rx_offset, rx.len()) || overlaps(ext_offset, ext.len()) {
                            return Err(".cal_module overlaps a paired ELF RX load".into());
                        }
                    }
                    bytes = Some(cal);
                }
                b".core_a_extension" => {
                    let Some((offset, ext)) = extension else {
                        return Err(".core_a_extension has no RX load".into());
                    };
                    if named_extension
                        || word(sh, 4)? != 1
                        || word(sh, 8)? != 6
                        || word(sh, 12)? != extension_base(ext)
                        || word(sh, 16)? as usize != offset
                        || word(sh, 20)? as usize != ext.len()
                    {
                        return Err("invalid .core_a_extension mapping".into());
                    }
                    named_extension = true;
                }
                _ => {}
            }
        }
    }

    let signals = signals(rx, signal_header, signal_bytes, playback_bytes)?;
    if playback_bytes.is_some() {
        let end = (CODE + MAX_RX).next_multiple_of(4) + COMPANION_BYTES;
        if extension.is_none() {
            return Err("playback store requires a full split companion".into());
        }
        if signal_header != Some(slot_header(SLOT_LABEL.as_bytes(), end).as_slice()) {
            return Err("playback store requires the canonical .sig_header".into());
        }
    }

    let names: [&[u8]; 15] = [
        b"__cal_module_load",
        b"__cal_module_bytes",
        b"__cal_rx_source",
        b"__cal_rx_limit",
        b"__cal_checksum",
        b"__foreground_start",
        b"__foreground_end",
        b"__foreground_used",
        b"__catalog_start",
        b"__catalog_end",
        b"__companion_end",
        b"__companion_checksum",
        b"__cal_rx_base",
        b"__cal_rx_end",
        b"__core_a_extension_used_end",
    ];
    let mut bounds = [None; 15];
    for sh in headers.clone().filter(|sh| word(sh, 4) == Ok(2)) {
        let table = section_data(data, sh)?;
        if word(sh, 36)? as usize != SYMBOL || !table.len().is_multiple_of(SYMBOL) {
            return Err("invalid ELF symbol table".into());
        }
        let strings = headers
            .clone()
            .nth(word(sh, 24)? as usize)
            .ok_or("missing ELF symbol strings")?;
        if word(strings, 4)? != 3 {
            return Err("invalid ELF symbol strings".into());
        }
        let strings = section_data(data, strings)?;
        for symbol in table.chunks_exact(SYMBOL) {
            if half(symbol, 14)? == 0 {
                continue;
            }
            let name = string_at(strings, word(symbol, 0)?)?;
            if let Some(index) = names.iter().position(|&key| key == name) {
                let value = word(symbol, 4)?;
                if bounds[index]
                    .replace(value)
                    .is_some_and(|previous| previous != value)
                {
                    return Err("conflicting ELF layout symbols".into());
                }
            }
        }
    }

    let [
        load,
        size,
        source,
        limit,
        checksum,
        start,
        end,
        used,
        catalog_start,
        catalog_end,
        companion_end,
        companion_checksum,
        cal_rx_base,
        cal_rx_end,
        extension_used_end,
    ] = bounds;
    let extension = extension.map(|(_, bytes)| bytes);
    let foreground_used = match (start, end, used) {
        (None, None, None) => None,
        (Some(FOREGROUND_START), Some(FOREGROUND_END), Some(used))
            if (1..=FOREGROUND_BYTES).contains(&used) =>
        {
            Some(used)
        }
        _ => return Err("invalid ELF foreground arena bounds or usage".into()),
    };
    if extension.is_none() && bytes.is_none() && load.is_none() && size.is_none() {
        return Ok(Image {
            rx,
            signals,
            extension: None,
            cal: None,
            foreground_used,
        });
    }
    let (Some(load), Some(size), Some(source), Some(limit), Some(checksum)) =
        (load, size, source, limit, checksum)
    else {
        return Err("missing split CAL metadata".into());
    };
    let retention_end = if foreground_used.is_some() {
        FOREGROUND_START
    } else {
        BASE
    };
    let (load_base, retained_base, retained_end, min_size) = if let Some(extension) = extension {
        (COMPANION_BASE, COMPANION_BASE, extension_base(extension), 8)
    } else {
        (LEGACY_CATALOG_BASE, LEGACY_RETENTION_BASE, retention_end, 4)
    };
    if load != load_base
        || size < min_size
        || size % 4 != 0
        || source != retained_base
        || source.checked_add(size) != Some(limit)
        || limit > retained_end
    {
        return Err("invalid split CAL load or retention bounds".into());
    }
    let size = size as usize;
    if let Some(bytes) = bytes {
        if bytes.len() != size {
            return Err("split CAL module size disagrees with ELF symbols".into());
        }
        if checksum_words(0x811c_9dc5, bytes) != checksum {
            return Err("split CAL module checksum mismatch".into());
        }
    }
    if let Some(extension) = extension {
        if !named_extension
            || foreground_used.is_none()
            || catalog_start != Some(HIGH_CATALOG_BASE)
            || catalog_end != Some(HIGH_CATALOG_BASE + CATALOG_BYTES)
            || companion_end != Some(COMPANION_END)
            || cal_rx_base != Some(CAL_RX_BASE)
            || cal_rx_end != Some(CAL_RX_BASE + size as u32)
        {
            return Err("invalid paired ELF memory ownership".into());
        }
        let base = extension_base(extension);
        let used = extension_used_end
            .filter(|end| (base + 1..=COMPANION_END).contains(end))
            .ok_or("invalid Core A extension usage")?;
        if extension[(used - base) as usize..]
            .iter()
            .any(|&byte| byte != 0)
        {
            return Err("nonzero Core A extension padding".into());
        }
        let cal = bytes.ok_or("missing paired ELF .cal_module")?;
        let checksum_offset = companion_checksum
            .and_then(|addr| addr.checked_sub(BASE + VECTORS as u32))
            .ok_or("missing resident companion checksum word")?
            as usize
            + VECTORS;
        let expected = word(rx, checksum_offset)?;
        let mut hash = checksum_words(0x811c_9dc5, cal);
        let padding = (retained_end - limit) as usize;
        for _ in 0..padding / 4 {
            hash = hash.wrapping_mul(0x0100_0193);
        }
        if !checksum_offset.is_multiple_of(4) || checksum_words(hash, extension) != expected {
            return Err("ELF companion checksum mismatch".into());
        }
    }
    Ok(Image {
        rx,
        signals,
        extension,
        cal: Some(CalModule { size, bytes }),
        foreground_used,
    })
}

fn checksum_words(seed: u32, bytes: &[u8]) -> u32 {
    bytes.chunks_exact(4).fold(seed, |hash, bytes| {
        (hash ^ u32::from_le_bytes(bytes.try_into().unwrap())).wrapping_mul(0x0100_0193)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rx(data: &[u8]) -> Result<&[u8], String> {
        decode(data).map(|image| image.rx)
    }

    fn put(data: &mut [u8], offset: usize, value: u32) {
        data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn bare() -> Vec<u8> {
        let mut data = vec![0; 0x406];
        put(&mut data, 0, STACK);
        for i in 1..256 {
            if !matches!(i, 7 | 8 | 9 | 10 | 13) {
                put(&mut data, i * 4, BASE + 0x401);
            }
        }
        data
    }

    fn executable() -> Vec<u8> {
        let mut data = vec![0; 0x80];
        data[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
        put(&mut data, 16, 40 << 16 | 2);
        put(&mut data, 20, 1);
        put(&mut data, 24, BASE + 0x401);
        put(&mut data, 28, 52);
        put(&mut data, 40, 32 << 16 | 52);
        data[44] = 1;
        for (i, value) in [1, 0x80, BASE, BASE, 0x406, 0x406, 5, 4]
            .into_iter()
            .enumerate()
        {
            put(&mut data, 52 + 4 * i, value);
        }
        data.extend(bare());
        data
    }

    const COMPANION: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];

    fn split_executable_with_arena(arena: &[(&str, u32)]) -> (Vec<u8>, usize, usize, usize) {
        let mut elf = executable();
        let module_offset = elf.len();
        elf.extend(COMPANION);
        let section_names = b"\0.shstrtab\0.cal_module\0.strtab\0.symtab\0";
        let string_offset = elf.len();
        elf.extend(section_names);
        let symbol_names_offset = elf.len();
        let mut symbols = vec![0; 16];
        let mut strings = vec![0];
        for (name, value) in [
            ("__cal_module_load", LEGACY_CATALOG_BASE),
            ("__cal_module_bytes", COMPANION.len() as u32),
            ("__cal_rx_source", LEGACY_RETENTION_BASE),
            (
                "__cal_rx_limit",
                LEGACY_RETENTION_BASE + COMPANION.len() as u32,
            ),
            ("__cal_checksum", 0xa3b2_5cab),
        ]
        .into_iter()
        .chain(arena.iter().copied())
        {
            let mut symbol = [0; 16];
            put(&mut symbol, 0, strings.len() as u32);
            put(&mut symbol, 4, value);
            symbol[12] = 0x10; // STB_GLOBAL
            symbol[14..16].copy_from_slice(&0xfff1_u16.to_le_bytes()); // SHN_ABS
            symbols.extend(symbol);
            strings.extend(name.as_bytes());
            strings.push(0);
        }
        elf.extend(&strings);
        let symbol_offset = elf.len();
        elf.extend(&symbols);

        let section_offset = elf.len();
        put(&mut elf, 32, section_offset as u32);
        put(&mut elf, 46, 5 << 16 | SHDR as u32);
        elf[50] = 1;
        elf.resize(section_offset + SHDR, 0);
        for (name, kind, offset, size, link, entsize) in [
            (1, 3, string_offset, section_names.len(), 0, 0),
            (11, 1, module_offset, COMPANION.len(), 0, 0),
            (23, 3, symbol_names_offset, strings.len(), 0, 0),
            (31, 2, symbol_offset, symbols.len(), 3, 16),
        ] {
            let mut sh = [0; SHDR];
            for (at, value) in [
                (0, name),
                (4, kind),
                (16, offset as u32),
                (20, size as u32),
                (24, link),
                (36, entsize),
            ] {
                put(&mut sh, at, value);
            }
            elf.extend(sh);
        }
        (elf, module_offset, section_offset + 2 * SHDR, symbol_offset)
    }

    fn split_executable() -> (Vec<u8>, usize, usize, usize) {
        split_executable_with_arena(&[])
    }

    #[test]
    fn linked_arena_constrains_cal_while_legacy_elf_keeps_full_capacity() {
        let arena = [
            ("__foreground_start", FOREGROUND_START),
            ("__foreground_end", FOREGROUND_END),
            ("__foreground_used", 2048),
        ];
        let (elf, _, _, _) = split_executable_with_arena(&arena);
        assert_eq!(decode(&elf).unwrap().foreground_used, Some(2048));
        let (elf, _, _, _) = split_executable_with_arena(&arena[..2]);
        assert!(decode(&elf).err().unwrap().contains("foreground arena"));

        for (arena, limit, fits) in [
            (&arena[..], FOREGROUND_START, true),
            (&arena[..], FOREGROUND_START + 4, false),
            (&arena[..0], BASE, true),
        ] {
            let (mut elf, _, section, symbols) = split_executable_with_arena(arena);
            // Symbols-only ELF: the external Loader provides the companion.
            put(&mut elf, section, 0);
            put(
                &mut elf,
                symbols + 2 * 16 + 4,
                limit - LEGACY_RETENTION_BASE,
            );
            put(&mut elf, symbols + 4 * 16 + 4, limit);
            assert_eq!(decode(&elf).is_ok(), fits);
        }
    }

    #[test]
    fn split_elf_preloads_only_catalog_before_reset() {
        use crate::nano::{Nano, validate};
        let (elf, _, _, _) = split_executable();
        validate(&elf).unwrap();
        assert_eq!(rx(&elf).unwrap(), bare());
        let mut nano = Nano::load(&elf).unwrap();
        assert_eq!(nano.cycles(), 0);
        assert_eq!(&nano.catalog_ram()[..COMPANION.len()], &COMPANION);
        let (load, retention, execution) = nano.cal_module_ram().unwrap();
        assert_eq!(load, &COMPANION);
        assert_eq!(retention, &[0; COMPANION.len()]);
        assert_eq!(execution, &[0; COMPANION.len()]);
        assert!(
            Nano::load(&executable())
                .unwrap()
                .cal_module_ram()
                .is_none()
        );
    }

    #[test]
    fn split_elf_with_missing_companion_has_empty_handoff() {
        let (mut elf, _, section, _) = split_executable();
        put(&mut elf, section, 0); // The companion section is no longer named.
        let mut nano = crate::nano::Nano::load(&elf).unwrap();
        assert_eq!(nano.cal_module_ram().unwrap().0, &[0; COMPANION.len()]);
    }

    #[test]
    fn rejects_malformed_split_elf() {
        let (elf, module, section, symbols) = split_executable();
        for (index, offset, value) in [
            ("allocated module", section + 8, 2),
            ("wrong kind", section + 4, 8),
            ("size mismatch", section + 20, 4),
            ("unaligned length", symbols + 2 * 16 + 4, 7),
            (
                "wrong load address",
                symbols + 16 + 4,
                LEGACY_CATALOG_BASE + 4,
            ),
            (
                "wrong retention start",
                symbols + 3 * 16 + 4,
                LEGACY_RETENTION_BASE + 4,
            ),
            ("wrong retention end", symbols + 4 * 16 + 4, BASE + 4),
            ("invalid checksum", symbols + 5 * 16 + 4, 0),
        ] {
            let mut invalid = elf.clone();
            put(&mut invalid, offset, value);
            assert!(decode(&invalid).is_err(), "{index}");
        }
        let mut damaged = elf;
        damaged[module] ^= 1;
        assert!(decode(&damaged).is_err());
    }

    fn slot(profile: &[u8]) -> Vec<u8> {
        slot_with_size(profile, bare().len())
    }

    fn slot_with_size(profile: &[u8], size: usize) -> Vec<u8> {
        let end = (CODE + size + 3) & !3;
        let mirror = (end + 0x3fff) & !0x3fff;
        let mut data = vec![0; SLOT];
        for (off, value) in [
            (0, 0x0101_2000),
            (0xc, 0x7654_3210),
            (0x50, 4),
            (0x54, 0x200),
            (0x5c, 0x200),
            (0x64, 0x200),
            (0x6c, 0x200),
            (0x70, (end - HEADER) as u32),
            (0x19c, 1),
            (0x1f4, mirror as u32),
            (0x200, BASE),
            (0x204, 1),
            (0x208, BASE + 0x200),
            (0x20c, BASE),
            (0x210, size as u32),
            (0x214, BASE + (end - HEADER) as u32),
            (0x218, BASE),
            (0x220, STACK),
        ] {
            put(&mut data, off, value);
        }
        data[0x10..0x18].copy_from_slice(b"Rockchip");
        data[0x30..0x30 + profile.len()].copy_from_slice(profile);
        data[0x1f8..0x200].copy_from_slice(b"RKnanoFW");
        data.copy_within(..HEADER, mirror);
        data[0x400..0x806].copy_from_slice(&bare());
        data
    }

    const SPLIT_SOURCE: usize = 0x038400;

    fn split_slot(companion: &[u8]) -> (Vec<u8>, usize, usize) {
        let mut data = slot_with_size(SLOT_LABEL.as_bytes(), MAX_RX);
        let old_mirror = word(&data, 0x1f4).unwrap() as usize;
        data[old_mirror..old_mirror + HEADER].fill(0);
        let padded = companion.len().div_ceil(512) * 512;
        let end = SPLIT_SOURCE + padded;
        let mirror = end.div_ceil(0x4000) * 0x4000;
        for (offset, value) in [
            (0x70, (end - 0x200) as u32),
            (0x1f4, mirror as u32),
            (0x204, 2),
            (0x228, BASE + 0x038200),
            (0x22c, LEGACY_CATALOG_BASE),
            (0x230, padded as u32),
        ] {
            put(&mut data, offset, value);
        }
        data[SPLIT_SOURCE..SPLIT_SOURCE + companion.len()].copy_from_slice(companion);
        data.copy_within(..HEADER, mirror);
        (data, end, mirror)
    }

    fn signal_fixture() -> ([u8; 24], Vec<u8>) {
        let mut metadata = [0; 24];
        metadata[..8].copy_from_slice(b"ODSIG120");
        let mut bytes = vec![0; SIGNAL_BYTES];
        for index in 0..2 {
            let kind = index as u32 + 1;
            let extent = &mut bytes[index * (SIGNAL_BYTES / 2)..];
            for (word, value) in [u32::from_le_bytes(*b"SIG1"), 1, kind, 520, 33, 35, 144, 8]
                .into_iter()
                .enumerate()
            {
                put(extent, word * 4, value);
            }
            extent[519] = kind as u8;
            put(&mut metadata, 8 + index * 8, 520);
            put(
                &mut metadata,
                12 + index * 8,
                signal_store::crc32(&extent[..520]),
            );
        }
        (metadata, bytes)
    }

    fn signal_elf(metadata: &[u8], header: &[u8], store: &[u8]) -> (Vec<u8>, usize, usize) {
        let mut elf = executable();
        elf.extend(metadata);
        let rx_len = (elf.len() - 0x80) as u32;
        put(&mut elf, 52 + 16, rx_len);
        put(&mut elf, 52 + 20, rx_len);
        let names = b"\0.shstrtab\0.sig_header\0.sig_store\0.play_store\0";
        let names_offset = elf.len();
        elf.extend(names);
        let header_offset = elf.len();
        elf.extend(header);
        let store_offset = elf.len();
        elf.extend(store);

        let sections = elf.len();
        put(&mut elf, 32, sections as u32);
        put(&mut elf, 46, 4 << 16 | SHDR as u32);
        elf[50] = 1;
        elf.resize(sections + 4 * SHDR, 0);
        for (index, (name, kind, offset, size)) in [
            (1, 3, names_offset, names.len()),
            (11, 1, header_offset, header.len()),
            (23, 1, store_offset, store.len()),
        ]
        .into_iter()
        .enumerate()
        {
            let sh = &mut elf[sections + (index + 1) * SHDR..];
            put(sh, 0, name);
            put(sh, 4, kind);
            put(sh, 16, offset as u32);
            put(sh, 20, size as u32);
        }
        (elf, store_offset, sections + 3 * SHDR)
    }

    #[test]
    fn signal_store_validates_and_backs_slot_and_elf() {
        use crate::nano::{EmmcImage, Nano};

        let (metadata, store) = signal_fixture();
        let companion = vec![0; COMPANION_BYTES];
        let (mut slot, _, _) = split_slot(&companion);
        let marker = CODE + 0x500;
        slot[marker..marker + metadata.len()].copy_from_slice(&metadata);
        let seal = opendac::player_image::header(&slot[CODE..CODE + MAX_RX], &companion).unwrap();
        let seal_offset = CODE + opendac::nano_layout::COMPANION_CHECKSUM_OFFSET as usize;
        slot[seal_offset..seal_offset + 4].copy_from_slice(&seal[12..]);
        slot[SIGNAL_OFFSET..SIGNAL_OFFSET + SIGNAL_BYTES].copy_from_slice(&store);
        validate_release_slot(&slot).unwrap();

        let header = &slot[..HEADER];
        let (elf, store_offset, store_section) = signal_elf(&metadata, header, &store);
        let mut missing_header = elf.clone();
        put(&mut missing_header, store_section - SHDR, 0);
        assert!(Nano::load(&missing_header).is_err());
        let mut short_header = elf.clone();
        put(&mut short_header, store_section - SHDR + 20, 511);
        assert!(Nano::load(&short_header).is_err());

        let check_card = |card: EmmcImage| {
            assert_eq!(&card.read_sector(8192).unwrap()[..], header);
            assert_eq!(card.read_sector(8193).unwrap(), [0; 512]);
            assert_eq!(card.read_sector(12287).unwrap(), [0; 512]);
            for (lba, sector) in (12288..).zip(store.chunks_exact(512)) {
                assert_eq!(&card.read_sector(lba).unwrap()[..], sector);
            }
            assert_eq!(card.read_sector(12352).unwrap(), [0; 512]);
            assert_eq!(&card.read_sector(471104).unwrap()[3..11], b"MSWIN4.1");
        };
        for bytes in [&slot, &elf] {
            let mut nano = Nano::load(bytes).unwrap();
            let mut card = nano.take_emmc().unwrap();
            let mut damaged = card.read_sector(12320).unwrap();
            damaged[0] ^= 1;
            card.store(12320, damaged);
            nano.attach_emmc(card);
            assert_eq!(nano.take_emmc().unwrap().read_sector(12320), Some(damaged));

            nano.attach_emmc_raw(EmmcImage::formatted_internal_sd());
            assert_eq!(nano.take_emmc().unwrap().read_sector(8192), Some([0; 512]));
            nano.attach_emmc(EmmcImage::formatted_internal_sd());
            check_card(nano.take_emmc().unwrap());
            check_card(Nano::load(bytes).unwrap().take_emmc().unwrap());
        }

        for offset in [
            store_offset + 519,
            store_offset + SIGNAL_BYTES - 1,
            0x80 + 0x406,
        ] {
            let mut corrupt = elf.clone();
            corrupt[offset] ^= 1;
            assert!(Nano::load(&corrupt).is_err(), "ELF byte {offset:#x}");
        }
        for (field, value) in [(0, 11), (4, 8), (8, 2), (20, 512)] {
            let mut corrupt = elf.clone();
            put(&mut corrupt, store_section + field, value);
            assert!(Nano::load(&corrupt).is_err(), "ELF section field {field}");
        }
        for offset in [
            marker,
            SIGNAL_OFFSET - 1,
            PLAYBACK_OFFSET,
            PLAYBACK_OFFSET + PLAYBACK_BYTES - 1,
            PLAYBACK_OFFSET + PLAYBACK_BYTES,
            SIGNAL_OFFSET + 519,
            SIGNAL_OFFSET + SIGNAL_BYTES - 1,
        ] {
            slot[offset] ^= 1;
            assert!(
                validate_release_slot(&slot).is_err(),
                "slot byte {offset:#x}"
            );
            slot[offset] ^= 1;
        }
    }

    #[test]
    fn rejects_unpaired_playback_elf_section() {
        let (metadata, store) = signal_fixture();
        let header = [0; HEADER];
        let (mut elf, _, sig_section) = signal_elf(&metadata, &header, &store);
        let play_section = elf.len();
        let store_offset = play_section + SHDR;
        put(&mut elf, 46, 5 << 16 | SHDR as u32);
        elf.resize(store_offset + PLAYBACK_BYTES, 0);
        put(&mut elf, play_section, 34); // .play_store in the section names.
        put(&mut elf, play_section + 4, 1);
        put(&mut elf, play_section + 16, store_offset as u32);
        put(&mut elf, play_section + 20, PLAYBACK_BYTES as u32);

        assert_eq!(
            decode(&elf).err().unwrap(),
            ".play_store requires a resident descriptor"
        );
        elf[store_offset] = 1;
        assert!(decode(&elf).is_err());
        elf[store_offset] = 0;
        put(&mut elf, play_section + 16, 0x80);
        assert_eq!(
            decode(&elf).err().unwrap(),
            "module store section overlaps an ELF RX load"
        );
        put(&mut elf, play_section + 16, store_offset as u32);
        put(&mut elf, sig_section, 34);
        assert_eq!(
            decode(&elf).err().unwrap(),
            "expected unique nonallocated module store PROGBITS sections"
        );
    }

    #[test]
    fn release_requires_the_canonical_player_slot() {
        let companion = vec![0; COMPANION_BYTES];
        let (mut data, _, mirror) = split_slot(&companion);
        let seal_offset = CODE + opendac::nano_layout::COMPANION_CHECKSUM_OFFSET as usize;
        let header = opendac::player_image::header(&data[CODE..CODE + MAX_RX], &companion).unwrap();
        data[seal_offset..seal_offset + 4].copy_from_slice(&header[12..]);
        assert_eq!(SLOT, 11 * 1024 * 1024);
        validate_release_slot(&data).unwrap();
        assert!(
            crate::nano::Nano::load(&data)
                .unwrap()
                .take_emmc()
                .is_none()
        );
        assert!(validate_release_slot(&data[..SLOT - 1]).is_err());
        data.push(0);
        assert!(validate_release_slot(&data).is_err());
        data.pop();

        for offset in [0x1f8, 0x234, mirror, SLOT - 1, SPLIT_SOURCE, seal_offset] {
            data[offset] ^= 1;
            assert!(
                validate_release_slot(&data).is_err(),
                "slot offset {offset:#x}"
            );
            data[offset] ^= 1;
        }

        let diagnostic = slot(b"EchoLab menu");
        assert!(decode(&diagnostic).is_ok());
        assert!(validate_release_slot(&diagnostic).is_err());

        let single = slot_with_size(SLOT_LABEL.as_bytes(), MAX_RX);
        assert!(decode(&single).is_ok());
        assert!(validate_release_slot(&single).is_err());

        let (short, _, _) = split_slot(&[0; HEADER]);
        assert!(decode(&short).is_ok());
        assert!(validate_release_slot(&short).is_err());

        let image = decode(&data).unwrap();
        let header = opendac::player_image::header(image.rx, &companion).unwrap();
        let legacy = [header.as_slice(), image.rx, &companion].concat();
        assert!(decode(&legacy).is_ok());
        assert!(validate_release_slot(&legacy).is_err());
    }

    #[test]
    fn split_slot_borrows_padded_companion_across_mirror_boundaries() {
        for size in [4, 0x3c00, 39_380, (BASE - LEGACY_RETENTION_BASE) as usize] {
            let companion = vec![0xa5; size];
            let (data, end, _) = split_slot(&companion);
            let image = decode(&data).unwrap();
            assert_eq!(image.rx.len(), MAX_RX);
            assert_eq!(image.rx.as_ptr(), data[CODE..].as_ptr());
            let cal = image.cal.unwrap();
            let bytes = cal.bytes.unwrap();
            assert_eq!(cal.size, end - SPLIT_SOURCE);
            assert_eq!(bytes.len(), cal.size);
            assert_eq!(bytes.as_ptr(), data[SPLIT_SOURCE..].as_ptr());
            assert_eq!(&bytes[..size], companion);
            assert!(bytes[size..].iter().all(|&byte| byte == 0));
        }
    }

    #[test]
    fn paired_slot_keeps_catalog_clear_and_loads_the_companion_in_place() {
        use opendac_thumb::Bus;

        for base in [EXTENSION_BASE, compatibility::SPLIT_V1_0_EXTENSION_BASE] {
            let mut companion = vec![0; COMPANION_BYTES];
            companion[..COMPANION.len()].copy_from_slice(&COMPANION);
            let entry = (base - COMPANION_BASE) as usize;
            companion[entry..entry + 4].copy_from_slice(&[1, 0x20, 0x70, 0x47]);
            let (data, _, _) = split_slot(&companion);
            let mut nano = crate::nano::Nano::load(&data).unwrap();
            let (handoff, cal, run) = nano.cal_module_ram().unwrap();
            assert!(handoff.is_empty());
            assert_eq!(cal, &companion[..CAL_SLOT_BYTES]);
            assert!(run.iter().all(|&byte| byte == 0));
            assert!(nano.catalog_ram().iter().all(|&byte| byte == 0));
            assert_eq!(nano.board.fetch16(base).unwrap(), 0x2001);
            assert_eq!(nano.board.fetch16(base + 2).unwrap(), 0x4770);
            nano.board.write(HIGH_CATALOG_BASE, 4, 0xaabb_ccdd).unwrap();
            assert_eq!(&nano.catalog_ram()[..4], &[0xdd, 0xcc, 0xbb, 0xaa]);
            assert_eq!(
                &nano.cal_module_ram().unwrap().1[..COMPANION.len()],
                &COMPANION
            );
        }
    }

    #[test]
    fn split_slot_preloads_catalog_before_reset() {
        let (data, _, _) = split_slot(&COMPANION);
        crate::nano::validate(&data).unwrap();
        let mut nano = crate::nano::Nano::load(&data).unwrap();
        assert_eq!(nano.cycles(), 0);
        let (load, retention, execution) = nano.cal_module_ram().unwrap();
        assert_eq!(load.len(), 512);
        assert_eq!(load[..COMPANION.len()], COMPANION);
        assert!(load[COMPANION.len()..].iter().all(|&byte| byte == 0));
        assert_eq!(retention, &[0; 512]);
        assert_eq!(execution, &[0; 512]);
    }

    #[test]
    fn rejects_malformed_split_slots() {
        let (mut data, end, mirror) = split_slot(&COMPANION);
        assert!(decode(&data[..SLOT - 1]).is_err());
        data.push(0);
        assert!(decode(&data).is_err());
        data.pop();
        for offset in [
            0x204,
            0x208,
            0x20c,
            0x214,
            0x218,
            0x21c,
            0x220,
            0x224,
            0x228,
            0x22c,
            0x234,
            0x238,
            0x23c,
            0x240,
            0x244,
            CODE - 1,
            CODE,
            end,
            mirror + HEADER - 1,
            SLOT - 1,
        ] {
            data[offset] ^= 1;
            assert!(decode(&data).is_err(), "offset {offset:#x}");
            data[offset] ^= 1;
        }
        for (offset, value) in [(0x70, u32::MAX), (0x1f4, u32::MAX)] {
            let original = word(&data, offset).unwrap();
            put(&mut data, offset, value);
            data.copy_within(..HEADER, mirror);
            assert!(decode(&data).is_err(), "header field {offset:#x}");
            put(&mut data, offset, original);
            data.copy_within(..HEADER, mirror);
        }
        for size in [0, 511, BASE - LEGACY_RETENTION_BASE + 512, u32::MAX] {
            put(&mut data, 0x230, size);
            assert!(decode(&data).is_err(), "companion size {size}");
        }

        let mut historical = slot(b"EchoLab menu");
        put(&mut historical, 0x204, 2);
        assert!(decode(&historical).is_err());

        let (oversized, _, _) =
            split_slot(&vec![0xa5; (BASE - LEGACY_RETENTION_BASE) as usize + 1]);
        assert!(decode(&oversized).is_err());
    }

    #[test]
    #[ignore = "requires the sealed split player ELF"]
    fn linked_paired_image_formats_and_corruption() {
        use crate::nano::Nano;
        use opendac_thumb::Bus;
        use opendac_xtask::{elf::Elf, nano, player, split};

        let raw = std::fs::read(player::test_image()).unwrap();
        let elf = Elf::parse(&raw).unwrap();
        let Some(section) = elf.section_by_name(".core_a_extension") else {
            return; // Other linked tests also run against legacy player images.
        };
        let symbol = |name| elf.symbols_named(name)[0].value;
        let cal_section = elf.section_by_name(".cal_module").unwrap();
        let cal = elf.section_slice(cal_section).unwrap();
        let extension = elf.section_slice(section).unwrap();
        let image = decode(&raw).unwrap();
        assert_eq!(image.extension, Some(extension));
        assert_eq!(image.cal.unwrap().bytes, Some(cal));

        let companion = split::module(&raw).unwrap().unwrap();
        assert_eq!(companion.len(), COMPANION_BYTES);
        assert_eq!(&companion[..cal.len()], cal);
        assert!(
            companion[cal.len()..CAL_SLOT_BYTES]
                .iter()
                .all(|&byte| byte == 0)
        );
        assert_eq!(&companion[CAL_SLOT_BYTES..], extension);
        let header = opendac::player_image::header(image.rx, &companion).unwrap();
        let odp = [header.as_slice(), image.rx, &companion].concat();
        let candidate = nano::pack_elf(&raw, nano::PLAYER_PROFILE).unwrap();

        for (format, bytes) in [("ELF", &raw), ("ODP1", &odp), ("candidate", &candidate)] {
            if format == "ODP1" && image.signals.is_some() {
                assert!(decode(bytes).is_err());
                continue;
            }
            let loaded = decode(bytes).unwrap_or_else(|e| panic!("{format}: {e}"));
            assert_eq!(loaded.rx, image.rx, "{format}");
            assert_eq!(loaded.extension, Some(extension), "{format}");
            let mut nano = Nano::load(bytes).unwrap();
            let (handoff, retained, execution) = nano.cal_module_ram().unwrap();
            assert!(handoff.is_empty(), "{format}");
            assert_eq!(&retained[..cal.len()], cal, "{format}");
            assert!(
                retained[cal.len()..].iter().all(|&byte| byte == 0),
                "{format}"
            );
            assert!(execution.iter().all(|&byte| byte == 0), "{format}");
            assert!(nano.catalog_ram().iter().all(|&byte| byte == 0), "{format}");
            nano.device_enumerate()
                .unwrap_or_else(|e| panic!("{format}: {e}"));
        }

        let checksum_in_rx = (symbol("__companion_checksum") - BASE) as usize;
        for offset in [
            cal_section.offset as usize,
            section.offset as usize,
            (section.offset + section.size - 1) as usize,
            image.rx.as_ptr() as usize - raw.as_ptr() as usize + checksum_in_rx,
        ] {
            let mut corrupt = raw.clone();
            corrupt[offset] ^= 1;
            assert!(crate::nano::validate(&corrupt).is_err(), "ELF {offset:#x}");
        }
        let companion_offset = header.len() + MAX_RX;
        let mut corrupt = odp;
        for offset in [
            companion_offset,
            companion_offset + CAL_SLOT_BYTES - 1,
            corrupt.len() - 1,
        ] {
            corrupt[offset] ^= 1;
            assert!(crate::nano::validate(&corrupt).is_err(), "ODP1 {offset:#x}");
            corrupt[offset] ^= 1;
        }
        let mut corrupt = candidate;
        for offset in [0x21c, 0x224, 0x234, 0x238, 0x23c, 0x240, 0x244] {
            corrupt[offset] ^= 1;
            assert!(
                crate::nano::validate(&corrupt).is_err(),
                "candidate {offset:#x}"
            );
            corrupt[offset] ^= 1;
        }
        // Check all architecturally reserved vector words on a paired image.
        for index in [7, 8, 9, 10, 13] {
            let offset = CODE + index * 4;
            corrupt[offset] ^= 1;
            assert!(
                crate::nano::validate(&corrupt).is_err(),
                "reserved vector {index}"
            );
            corrupt[offset] ^= 1;
        }

        // A candidate carries no named checksum location. The resident
        // firmware checks the Loader delivery before entering the foreground.
        for offset in [0, CAL_SLOT_BYTES - 4, CAL_SLOT_BYTES, COMPANION_BYTES - 4] {
            corrupt[SPLIT_SOURCE + offset] ^= 1;
            let mut nano = Nano::load(&corrupt).unwrap();
            assert_loader_return(&mut nano);
            corrupt[SPLIT_SOURCE + offset] ^= 1;
        }
        // Also model a RAM bit flip after a validated ELF has been loaded.
        let mut nano = Nano::load(&raw).unwrap();
        let before = nano.board.read(EXTENSION_BASE, 4).unwrap();
        nano.board.write(EXTENSION_BASE, 4, before ^ 1).unwrap();
        assert_loader_return(&mut nano);
    }

    fn assert_loader_return(nano: &mut crate::nano::Nano) {
        use opendac_thumb::Bus;

        let error = nano.run(300_000).unwrap_err();
        assert!(error.contains("requested a system reset"), "{error}");
        assert_eq!(nano.board.read(0x5002_004c, 4).unwrap(), 0xffff_18af);
        assert_eq!(nano.board.read(0xe000_ed08, 4).unwrap(), 0);
        assert!(nano.catalog_ram().iter().all(|&byte| byte == 0));
    }

    #[test]
    fn borrows_rx_from_each_format() {
        for (data, offset) in [
            (bare(), 0),
            (executable(), 0x80),
            (slot(b"EchoLab menu"), 0x400),
        ] {
            let result = rx(&data).unwrap();
            assert_eq!(result, bare());
            assert_eq!(result.as_ptr(), data[offset..].as_ptr());
        }
    }

    #[test]
    fn accepts_only_unified_player_slots() {
        let player_label = SLOT_LABEL.as_bytes();
        let image = slot_with_size(player_label, MAX_RX);
        assert_eq!(rx(&image).unwrap().len(), MAX_RX);
        assert!(rx(&slot(player_label)).is_err());
        assert!(rx(&slot_with_size(b"EchoLab menu152-player", 152 * 1024)).is_err()); // cleanup-guard: allow legacy rejection fixture
        assert!(rx(&slot_with_size(b"OpenDAC virtual", 152 * 1024)).is_err());
        assert!(rx(&slot_with_size(b"EchoLab virtual", 152 * 1024)).is_err());
        assert!(rx(&slot_with_size(b"OpenDAC hardware", MAX_RX)).is_err());
    }

    #[test]
    fn imports_historical_slot_profiles() {
        let expected = bare();
        for profile in [
            &b"EchoLab hello"[..],
            b"EchoLab rocker",
            b"EchoLab probe",
            b"EchoLab pcm",
            b"EchoLab snapshot",
            b"EchoLab ack",
            b"EchoLab wake",
            b"EchoLab dacid",
            b"EchoLab dacstate",
            b"EchoLab dacmute",
            b"EchoLab loadtone",
            b"EchoLab txproof",
            b"EchoLab rxproof",
            b"EchoLab menu",
            b"EchoLab menu64",      // cleanup-guard: allow legacy reader
            b"EchoLab menu96-flac", // cleanup-guard: allow legacy reader
        ] {
            let image = slot(profile);
            assert_eq!(
                rx(&image).unwrap_or_else(|error| panic!("{profile:?}: {error}")),
                expected
            );
        }
    }

    #[test]
    fn accepts_new_payload_bytes_for_same_profile() {
        let mut data = slot(b"EchoLab menu");
        data[0x800..0x802].copy_from_slice(&[0x70, 0x47]);
        assert_eq!(&rx(&data).unwrap()[0x400..0x402], &[0x70, 0x47]);
    }

    #[test]
    fn rejects_malformed_vectors() {
        for (index, value) in [
            (0, STACK - 8),
            (1, BASE + 0x400),
            (1, BASE + 1),
            (7, BASE + 0x401),
            (255, BASE + 0x407),
        ] {
            let mut data = bare();
            put(&mut data, index * 4, value);
            assert!(rx(&data).is_err());
        }
    }

    #[test]
    fn rejects_malformed_elf_without_panicking() {
        let original = executable();
        for end in 0..original.len() {
            assert!(rx(&original[..end]).is_err(), "prefix {end}");
        }
        for (offset, value) in [
            (28, u32::MAX),
            (32, u32::MAX),
            (24, BASE),
            (56, u32::MAX),
            (60, BASE + 4),
            (64, BASE + 4),
            (68, u32::MAX),
            (72, 0x408),
            (76, 7),
            (80, 3),
        ] {
            let mut data = original.clone();
            put(&mut data, offset, value);
            assert!(rx(&data).is_err(), "offset {offset}");
        }
        let mut duplicate = original;
        duplicate[44] = 2;
        duplicate.copy_within(52..84, 84);
        assert!(rx(&duplicate).is_err());
    }

    #[test]
    fn rejects_malformed_slot_without_panicking() {
        let mut data = slot(b"EchoLab menu");
        for end in [0, HEADER, CODE, 0x806, 0x4200, SLOT - 1] {
            assert!(rx(&data[..end]).is_err());
        }
        for offset in [
            0x10,
            0x30,
            0x70,
            0x1f4,
            0x204,
            0x208,
            0x210,
            0x21c,
            0x224,
            0x228,
            0x807,
            0x4000,
            SLOT - 1,
        ] {
            data[offset] ^= 0xff;
            assert!(rx(&data).is_err(), "offset {offset:#x}");
            data[offset] ^= 0xff;
        }
        put(&mut data, 0x210, u32::MAX);
        assert!(rx(&data).is_err());
    }
}
