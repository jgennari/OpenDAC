//! Decode the Nano firmware image formats used by the emulator.

use opendac::nano_layout::{
    CAL_RETAINED_BASE, CATALOG_BASE, CATALOG_BYTES, FOREGROUND_BYTES, FOREGROUND_END,
    FOREGROUND_START, RX_BASE as BASE, RX_BYTES, SLOT_BYTES as SLOT, SLOT_CODE_OFFSET as CODE,
    SLOT_HEADER_BYTES as HEADER, SLOT_LABEL, STACK_TOP as STACK, VECTORS_BYTES, compatibility,
};

const VECTORS: usize = VECTORS_BYTES as usize;
const MAX_RX: usize = RX_BYTES as usize;
const ELF_MAGIC: &[u8] = b"\x7fELF";
const SHDR: usize = 40;

pub(super) const CAL_RETENTION_BASE: u32 = CAL_RETAINED_BASE;

pub(super) struct Image<'a> {
    pub rx: &'a [u8],
    pub cal: Option<CalModule<'a>>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub foreground_used: Option<u32>,
}

pub(super) struct CalModule<'a> {
    pub size: usize,
    pub bytes: Option<&'a [u8]>,
}

/// Decode a Nano slot, single-load ARM ELF32 executable, or bare RX bytes.
pub(super) fn decode(data: &[u8]) -> Result<Image<'_>, String> {
    if data.starts_with(opendac::player_image::MAGIC) {
        let (rx, cal) = opendac::player_image::decode(data)?;
        vectors(rx, MAX_RX)?;
        return Ok(Image {
            rx,
            foreground_used: None,
            cal: Some(CalModule {
                size: cal.len(),
                bytes: Some(cal),
            }),
        });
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

fn candidate(data: &[u8]) -> Result<Image<'_>, String> {
    const CAL_ENTRY: usize = HEADER + 8 + 32;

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
    let cal_size = match count {
        1 => 0,
        2 if player_slot => {
            let size = word(data, CAL_ENTRY + 8)? as usize;
            if size == 0
                || size > (BASE - CAL_RETENTION_BASE) as usize
                || !size.is_multiple_of(HEADER)
            {
                return Err("invalid split Nano slot companion size".into());
            }
            size
        }
        _ => return Err("unsupported Nano slot module count".into()),
    };

    // Match the canonical slot encoding from xtask::nano, including its zero
    // padding and unused descriptors read by the Nano bootloader.
    let end = rx_end + cal_size;
    let mirror = end.next_multiple_of(0x4000);
    let mut prefix = [0; CODE];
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
    if cal_size != 0 {
        for (index, value) in [
            BASE + (rx_end - HEADER) as u32,
            CATALOG_BASE,
            cal_size as u32,
        ]
        .into_iter()
        .enumerate()
        {
            let offset = CAL_ENTRY + index * 4;
            prefix[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    if data[..CODE] != prefix
        || data[mirror..mirror + HEADER] != prefix[..HEADER]
        || data[CODE + size..rx_end].iter().any(|&byte| byte != 0)
        || data[end..mirror].iter().any(|&byte| byte != 0)
        || data[mirror + HEADER..].iter().any(|&byte| byte != 0)
    {
        return Err("noncanonical Nano slot layout".into());
    }
    // The descriptor records the Loader's padded copy size. Only the matching
    // ELF can identify the unpadded length and verify the payload and its tail.
    let cal = (cal_size != 0).then(|| CalModule {
        size: cal_size,
        bytes: Some(&data[rx_end..end]),
    });
    Ok(Image {
        rx: payload,
        cal,
        foreground_used: None,
    })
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
        let align = word(ph, 28)? as usize;
        if load.is_some()
            || offset < phoff + programs.len()
            || word(ph, 8)? != BASE
            || word(ph, 12)? != BASE
            || word(ph, 20)? as usize != size
            || word(ph, 24)? != 5
            || (align > 1 && (!align.is_power_of_two() || offset % align != BASE as usize % align))
        {
            return Err("expected one file-backed ELF RX load at 0x03050000".into());
        }
        load = Some((offset, segment));
    }
    let (offset, payload) = load.ok_or("missing ELF RX load")?;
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
        return Ok(Image {
            rx: payload,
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
            let relative = file
                .checked_sub(offset)
                .ok_or("allocated ELF section starts before RX")?;
            if flags & 1 != 0
                || kind == 8
                || word(sh, 12)?.checked_sub(BASE).map(|addr| addr as usize) != Some(relative)
            {
                return Err("allocated ELF section disagrees with RX mapping".into());
            }
            checked_slice(payload, relative, size)?;
        }
    }
    elf_metadata(data, payload, sections, shstr)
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
    rx: &'a [u8],
    sections: &[u8],
    shstr: usize,
) -> Result<Image<'a>, String> {
    const SYMBOL: usize = 16;
    let headers = sections.chunks_exact(SHDR);
    let mut bytes = None;
    if shstr != 0 {
        let sh = headers.clone().nth(shstr).unwrap();
        if word(sh, 4)? != 3 {
            return Err("invalid ELF section names".into());
        }
        let names = section_data(data, sh)?;
        for sh in headers.clone().skip(1) {
            if string_at(names, word(sh, 0)?)? != b".cal_module" {
                continue;
            }
            if bytes.is_some() || word(sh, 4)? != 1 || word(sh, 8)? & 2 != 0 {
                return Err("expected one nonallocated .cal_module PROGBITS section".into());
            }
            bytes = Some(section_data(data, sh)?);
        }
    }

    let mut bounds = [None; 8];
    let names: [&[u8]; 8] = [
        b"__cal_module_load",
        b"__cal_module_bytes",
        b"__cal_rx_source",
        b"__cal_rx_limit",
        b"__cal_checksum",
        b"__foreground_start",
        b"__foreground_end",
        b"__foreground_used",
    ];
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
                    return Err("conflicting split CAL symbols".into());
                }
            }
        }
    }

    let [load, size, source, limit, checksum, start, end, used] = bounds;
    let foreground_used = match (start, end, used) {
        (None, None, None) => None,
        (Some(FOREGROUND_START), Some(FOREGROUND_END), Some(used))
            if (1..=FOREGROUND_BYTES).contains(&used) =>
        {
            Some(used)
        }
        _ => return Err("invalid ELF foreground arena bounds or usage".into()),
    };
    if bytes.is_none() && load.is_none() && size.is_none() {
        return Ok(Image {
            rx,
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
    if load != CATALOG_BASE
        || size == 0
        || size % 4 != 0
        || size > CATALOG_BYTES
        || source != CAL_RETENTION_BASE
        || source.checked_add(size) != Some(limit)
        || limit > retention_end
    {
        return Err("invalid split CAL load or retention bounds".into());
    }
    let size = size as usize;
    if let Some(bytes) = bytes {
        if bytes.len() != size {
            return Err("split CAL module size disagrees with ELF symbols".into());
        }
        let hash = bytes.chunks_exact(4).fold(0x811c_9dc5_u32, |hash, bytes| {
            (hash ^ u32::from_le_bytes(bytes.try_into().unwrap())).wrapping_mul(0x0100_0193)
        });
        if hash != checksum {
            return Err("split CAL module checksum mismatch".into());
        }
    }
    Ok(Image {
        rx,
        cal: Some(CalModule { size, bytes }),
        foreground_used,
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
            ("__cal_module_load", CATALOG_BASE),
            ("__cal_module_bytes", COMPANION.len() as u32),
            ("__cal_rx_source", CAL_RETENTION_BASE),
            (
                "__cal_rx_limit",
                CAL_RETENTION_BASE + COMPANION.len() as u32,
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
            put(&mut elf, symbols + 2 * 16 + 4, limit - CAL_RETENTION_BASE);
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
            ("wrong load address", symbols + 16 + 4, CATALOG_BASE + 4),
            (
                "wrong retention start",
                symbols + 3 * 16 + 4,
                CAL_RETENTION_BASE + 4,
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
            (0x22c, CATALOG_BASE),
            (0x230, padded as u32),
        ] {
            put(&mut data, offset, value);
        }
        data[SPLIT_SOURCE..SPLIT_SOURCE + companion.len()].copy_from_slice(companion);
        data.copy_within(..HEADER, mirror);
        (data, end, mirror)
    }

    #[test]
    fn split_slot_borrows_padded_companion_across_mirror_boundaries() {
        for size in [4, 0x3c00, 39_380, (BASE - CAL_RETENTION_BASE) as usize] {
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
        for size in [0, 511, BASE - CAL_RETENTION_BASE + 512, u32::MAX] {
            put(&mut data, 0x230, size);
            assert!(decode(&data).is_err(), "companion size {size}");
        }

        let mut historical = slot(b"EchoLab menu");
        put(&mut historical, 0x204, 2);
        assert!(decode(&historical).is_err());

        let (oversized, _, _) = split_slot(&vec![0xa5; (BASE - CAL_RETENTION_BASE) as usize + 1]);
        assert!(decode(&oversized).is_err());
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
