//! Decode the Nano firmware image formats used by the emulator.

use opendac::nano_layout::{
    RX_BASE as BASE, SLOT_BYTES as SLOT, SLOT_CODE_OFFSET as CODE, SLOT_HEADER_BYTES as HEADER,
    STACK_TOP as STACK, Target, VECTORS_BYTES, compatibility,
};

const VECTORS: usize = VECTORS_BYTES as usize;
const MAX_RX: usize = Target::Hardware.rx_bytes() as usize;
const ELF_MAGIC: &[u8] = b"\x7fELF";

/// Return the borrowed RX payload linked at 0x03050000. Accepts a canonical
/// Nano slot, a single-load ARM ELF32 executable, or bare RX bytes.
/// Validation is structural. Callers must select firmware they trust.
pub fn rx(data: &[u8]) -> Result<&[u8], String> {
    if data.starts_with(ELF_MAGIC) {
        elf(data)
    } else if data.len() == SLOT
        || data.get(0x10..0x18) == Some(b"Rockchip")
        || data.get(0x1f8..HEADER) == Some(b"RKnanoFW")
    {
        candidate(data)
    } else {
        vectors(data, MAX_RX)?;
        Ok(data)
    }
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

fn candidate(data: &[u8]) -> Result<&[u8], String> {
    if data.len() != SLOT {
        return Err("invalid Nano slot size".into());
    }
    let label = &data[0x30..0x50];
    let name = label.split(|&byte| byte == 0).next().unwrap_or_default();
    let virtual_slot = name == Target::Virtual.slot_label().as_bytes()
        || name == compatibility::previous_slot_label(Target::Virtual).as_bytes();
    let historical_profile = name.strip_prefix(b"EchoLab ");
    let limit = if virtual_slot {
        Target::Virtual.rx_bytes() as usize
    } else if historical_profile == Some(compatibility::VIRTUAL_PROFILE.as_bytes()) {
        compatibility::VIRTUAL_RX_BYTES as usize
    } else {
        historical_profile
            .and_then(compatibility::diagnostic_rx_limit)
            .ok_or("unsupported Nano slot profile")?
    };
    let size = word(data, 0x210)? as usize;
    if virtual_slot && size != limit {
        return Err("invalid virtual player RX size".into());
    }
    let payload = checked_slice(data, CODE, size)?;
    vectors(payload, limit)?;

    // Match the canonical slot encoding from xtask::nano, including its zero
    // padding and unused descriptors read by the Nano bootloader.
    let end = (CODE + size + 3) & !3;
    let mirror = (end + 0x3fff) & !0x3fff;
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
        (0x204, 1),
        (0x208, BASE + (CODE - HEADER) as u32),
        (0x20c, BASE),
        (0x210, size as u32),
        (0x214, BASE + (end - HEADER) as u32),
        (0x218, BASE),
        (0x220, STACK),
    ] {
        prefix[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    if data[..CODE] != prefix
        || data[mirror..mirror + HEADER] != prefix[..HEADER]
        || data[CODE + size..mirror].iter().any(|&byte| byte != 0)
        || data[mirror + HEADER..].iter().any(|&byte| byte != 0)
    {
        return Err("noncanonical Nano slot layout".into());
    }
    Ok(payload)
}

fn elf(data: &[u8]) -> Result<&[u8], String> {
    const ELF_HEADER: usize = 52;
    const PHDR: usize = 32;
    const SHDR: usize = 40;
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
        return Ok(payload);
    }
    if shoff < ELF_HEADER || shnum == 0 || shstr >= shnum || half(header, 46)? as usize != SHDR {
        return Err("invalid ELF section table".into());
    }
    for sh in checked_slice(data, shoff, shnum * SHDR)?.chunks_exact(SHDR) {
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
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn borrows_rx_from_each_format() {
        for (data, offset) in [
            (bare(), 0),
            (executable(), 0x80),
            (slot(b"EchoLab menu152-player"), 0x400),
        ] {
            let result = rx(&data).unwrap();
            assert_eq!(result, bare());
            assert_eq!(result.as_ptr(), data[offset..].as_ptr());
        }
    }

    #[test]
    fn accepts_only_virtual_slots_for_active_players() {
        let virtual_size = Target::Virtual.rx_bytes() as usize;
        let hardware_size = Target::Hardware.rx_bytes() as usize;
        for virtual_label in [b"OpenDAC virtual", b"EchoLab virtual"] {
            let image = slot_with_size(virtual_label, virtual_size);
            assert_eq!(rx(&image).unwrap().len(), virtual_size);
            assert!(rx(&slot(virtual_label)).is_err());
            assert!(rx(&slot_with_size(virtual_label, hardware_size)).is_err());
        }
        assert!(
            rx(&slot_with_size(
                Target::Hardware.slot_label().as_bytes(),
                hardware_size
            ))
            .is_err()
        );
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
            b"EchoLab menu64",
            b"EchoLab menu96-flac",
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
