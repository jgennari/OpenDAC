//! Bind the CAL worker and Core A extension into the Loader companion.
use crate::elf::{
    EM_ARM, ET_EXEC, Elf, PT_LOAD, SHF_ALLOC, SHF_WRITE, SHN_ABS, SHN_UNDEF, SHT_NOBITS, Section,
    Segment,
};
use crate::nano::require;
use opendac::nano_layout::{
    CAL_RETAINED_BASE as RETAINED, CAL_RETAINED_BYTES as CAPACITY, CAL_RX_BASE, COMPANION_BASE,
    COMPANION_BYTES, COMPANION_CHECKSUM_OFFSET, COMPANION_END, CORE_A_EXTENSION_BASE,
    CORE_A_EXTENSION_BYTES, RX_BASE,
};
use opendac::{playback_store, signal_store};
use std::fmt::Write;

const ABI: [&str; 5] = [
    "__cal_abi_version",
    "__cal_context_size",
    "__cal_context_align",
    "__cal_codec_size",
    "__cal_codec_align",
];
// Worker Thumb symbol, Core A link input, Core A source alias.
const ENTRIES: [(&str, &str, &str); 4] = [
    (
        "worker_entry",
        "__cal_worker_offset",
        "cal_payload_worker_entry",
    ),
    (
        "opendac_decode_core_reset",
        "__cal_reset_offset",
        "opendac_decode_core_reset",
    ),
    (
        "opendac_decode_core_fault",
        "__cal_fault_offset",
        "opendac_decode_core_fault",
    ),
    (
        "opendac_decode_core_fault_park",
        "__cal_park_offset",
        "opendac_decode_core_fault_park",
    ),
];

fn value(elf: &Elf<'_>, name: &str) -> Result<u32, String> {
    match elf.symbols_named(name).as_slice() {
        [s] if s.shndx != SHN_UNDEF => Ok(s.value),
        _ => Err(format!("missing or ambiguous decoder symbol {name}")),
    }
}

fn abi(elf: &Elf<'_>) -> Result<Vec<u32>, String> {
    let mut fields = Vec::new();
    for name in ABI {
        let v = value(elf, name)?;
        require(v != 0 && elf.symbols_named(name)[0].shndx == SHN_ABS, name)?;
        fields.push(v);
    }
    require(fields[0] == 2, "unsupported decoder ABI")?;
    Ok(fields)
}

fn words(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    bytes
        .chunks_exact(4)
        .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
}

fn checksum(bytes: &[u8]) -> u32 {
    words(bytes).fold(0x811c9dc5, |h, w| (h ^ w).wrapping_mul(0x01000193))
}

fn bounds(size: u32) -> Result<(), String> {
    require(
        size != 0 && size <= CAPACITY && size.is_multiple_of(4),
        "decoder does not fit retained SYSRAM0",
    )
}

pub(crate) fn extension<'a>(
    elf: &'a Elf<'_>,
) -> Result<Option<(&'a Section, &'a Segment)>, String> {
    let mut sections = elf
        .sections
        .iter()
        .filter(|s| s.name == ".core_a_extension");
    let Some(section) = sections.next() else {
        return Ok(None);
    };
    let mut loads = elf
        .segments
        .iter()
        .filter(|s| s.kind == PT_LOAD && s.vaddr == CORE_A_EXTENSION_BASE);
    let load = loads
        .next()
        .ok_or("missing Core A extension load segment")?;
    require(
        sections.next().is_none()
            && loads.next().is_none()
            && section.kind == 1
            && section.flags == 6
            && section.addr == CORE_A_EXTENSION_BASE
            && section.size == CORE_A_EXTENSION_BYTES
            && load.paddr == section.addr
            && load.flags == 5
            && load.filesz == section.size
            && load.memsz == section.size
            && load.offset == section.offset,
        "invalid Core A RX extension",
    )?;
    Ok(Some((section, load)))
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Stores<'a> {
    pub signal: Option<&'a [u8]>,
    pub playback: Option<&'a [u8]>,
}

pub(crate) fn stores<'a>(elf: &Elf<'a>, rx: &[u8]) -> Result<Stores<'a>, String> {
    let signal =
        bound_store::<{ signal_store::BYTES }>(elf, rx, ".sig_store", signal_store::validate)?;
    let playback = bound_store::<{ playback_store::BYTES }>(
        elf,
        rx,
        ".play_store",
        playback_store::validate,
    )?;
    if playback.is_some() {
        require(signal.is_some(), "playback store requires SIG1")?;
        let header = store_section(elf, ".sig_header", crate::nano::TABLE)?;
        require(
            header == Some(crate::nano::signal_header().as_slice()),
            "playback store requires the canonical .sig_header",
        )?;
    }
    Ok(Stores { signal, playback })
}

fn bound_store<'a, const BYTES: usize>(
    elf: &Elf<'a>,
    rx: &[u8],
    name: &str,
    validate: fn(&[u8], &[u8]) -> Result<bool, &'static str>,
) -> Result<Option<&'a [u8]>, String> {
    let store = store_section(elf, name, BYTES)?;
    let present = validate(rx, store.unwrap_or(&[0; BYTES]))
        .map_err(|reason| format!("ELF {name}: {reason}"))?;
    require(
        present == store.is_some(),
        &format!("unpaired {name} section"),
    )?;
    Ok(store)
}

fn store_section<'a>(
    elf: &Elf<'a>,
    name: &str,
    size: usize,
) -> Result<Option<&'a [u8]>, String> {
    let mut sections = elf.sections.iter().filter(|s| s.name == name);
    let Some(section) = sections.next() else {
        return Ok(None);
    };
    let start = u64::from(section.offset);
    let end = start + u64::from(section.size);
    require(
        sections.next().is_none()
            && section.flags & SHF_ALLOC == 0
            && section.kind == 1
            && section.size as usize == size
            && !elf.segments.iter().any(|s| {
                let load_start = u64::from(s.offset);
                s.kind == PT_LOAD
                    && s.filesz != 0
                    && start < load_start + u64::from(s.filesz)
                    && load_start < end
            }),
        &format!("invalid {name} section"),
    )?;
    Ok(Some(elf.section_slice(section)?))
}

struct Companion {
    bytes: Vec<u8>,
    checksum_at: usize,
}

fn companion(elf: &Elf<'_>) -> Result<Option<Companion>, String> {
    let extension = extension(elf)?;
    let mut sections = elf.sections.iter().filter(|s| s.name == ".cal_module");
    let Some(section) = sections.next() else {
        require(
            extension.is_none()
                && ![
                    "__companion_checksum",
                    "__cal_module_bytes",
                    "__cal_module_load",
                    "__cal_checksum",
                    "__cal_worker_offset",
                ]
                .iter()
                .any(|name| elf.has_symbol(name)),
            "missing decoder section",
        )?;
        return Ok(None);
    };
    require(
        sections.next().is_none()
            && section.flags & SHF_ALLOC == 0
            && section.kind == 1
            && section.addr == 0,
        "invalid decoder section",
    )?;
    bounds(section.size)?;
    let bytes = elf.section_slice(section)?;
    abi(elf)?;
    for (name, expected) in [
        ("__cal_module_bytes", section.size),
        ("__cal_checksum", checksum(bytes)),
        ("__cal_module_load", COMPANION_BASE),
        ("__companion_end", COMPANION_END),
        ("__cal_rx_source", RETAINED),
        ("__cal_rx_limit", RETAINED + section.size),
        ("__cal_rx_base", CAL_RX_BASE),
        ("__cal_rx_end", CAL_RX_BASE + section.size),
    ] {
        require(
            value(elf, name)? == expected,
            &format!("decoder mismatch at {name}"),
        )?;
    }
    for (_, name, alias) in ENTRIES {
        let offset = value(elf, name)?;
        require(
            offset % 2 == 1 && offset < section.size && value(elf, alias)? == RETAINED + offset,
            "invalid decoder entry",
        )?;
    }
    let (extension, _) = extension.ok_or("missing companion Core A extension")?;
    let mut checksums = elf
        .sections
        .iter()
        .filter(|s| s.name == ".companion_checksum");
    let word = checksums
        .next()
        .ok_or("missing resident companion checksum")?;
    let resident = elf
        .segments
        .iter()
        .find(|s| s.kind == PT_LOAD && s.vaddr == RX_BASE)
        .ok_or("missing resident RX segment")?;
    require(
        checksums.next().is_none()
            && word.flags == SHF_ALLOC
            && word.kind == 1
            && word.size == 4
            && word.addr == RX_BASE + COMPANION_CHECKSUM_OFFSET
            && word.offset.checked_sub(resident.offset) == Some(COMPANION_CHECKSUM_OFFSET)
            && resident.section_in_segment(word)
            && value(elf, "__companion_checksum")? == word.addr,
        "invalid resident companion checksum placement",
    )?;
    elf.section_slice(word)?;
    let used = value(elf, "__core_a_extension_used_end")?
        .checked_sub(extension.addr)
        .ok_or("invalid Core A extension use")? as usize;
    let ext_bytes = elf.section_slice(extension)?;
    require(
        used > 0
            && ext_bytes
                .get(used..)
                .is_some_and(|tail| tail.iter().all(|&b| b == 0)),
        "invalid Core A extension padding",
    )?;
    let mut payload = Vec::with_capacity(COMPANION_BYTES as usize);
    payload.extend_from_slice(bytes);
    payload.resize(CAPACITY as usize, 0);
    payload.extend_from_slice(ext_bytes);
    Ok(Some(Companion {
        bytes: payload,
        checksum_at: word.offset as usize,
    }))
}

/// Fill the resident checksum word after the final link determines extension bytes.
pub(crate) fn seal(raw: &mut [u8]) -> Result<(), String> {
    crate::nano::elf_rx(raw, crate::nano::PLAYER_PROFILE)?;
    let companion = companion(&Elf::parse(raw)?)?.ok_or("missing companion")?;
    let word = &mut raw[companion.checksum_at..][..4];
    let expected = checksum(&companion.bytes).to_le_bytes();
    require(
        word == [0; 4] || word == expected,
        "unexpected unsealed companion checksum",
    )?;
    word.copy_from_slice(&expected);
    Ok(())
}

/// Assemble and verify the exact bytes delivered as Loader module 1.
pub fn module(raw: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let Some(companion) = companion(&Elf::parse(raw)?)? else {
        return Ok(None);
    };
    require(
        raw[companion.checksum_at..][..4] == checksum(&companion.bytes).to_le_bytes(),
        "companion checksum differs from linked payload",
    )?;
    Ok(Some(companion.bytes))
}

pub struct Worker<'a> {
    bytes: &'a [u8],
    fields: Vec<u32>,
    offsets: Vec<(&'static str, u32)>,
}

impl<'a> Worker<'a> {
    pub fn parse(raw: &'a [u8]) -> Result<Self, String> {
        let elf = Elf::parse(raw)?;
        require(
            elf.e_machine == EM_ARM && elf.e_type == ET_EXEC,
            "expected ARM decoder executable",
        )?;
        let mut loads = elf.segments.iter().filter(|s| s.kind == PT_LOAD);
        let load = loads.next().ok_or("missing decoder RX")?;
        require(
            loads.next().is_none()
                && load.flags == 5
                && load.vaddr == CAL_RX_BASE
                && load.paddr == CAL_RX_BASE
                && load.memsz == load.filesz,
            "expected one fixed-address decoder RX segment",
        )?;
        bounds(load.filesz)?;
        for s in &elf.sections {
            if s.flags & SHF_ALLOC != 0 && s.size != 0 {
                require(
                    s.flags & SHF_WRITE == 0 && s.kind != SHT_NOBITS && load.section_in_segment(s),
                    "unexpected decoder allocation",
                )?;
            }
        }
        let text = elf.section_by_name(".text").ok_or("missing decoder text")?;
        require(
            text.flags == 6
                && text.addr == CAL_RX_BASE
                && elf.e_entry == value(&elf, "worker_entry")?,
            "invalid decoder text or entry",
        )?;
        let mut offsets = Vec::new();
        for (symbol, name, _) in ENTRIES {
            let offset = value(&elf, symbol)?
                .checked_sub(CAL_RX_BASE)
                .ok_or("decoder entry below RX")?;
            require(
                offset % 2 == 1 && offset < text.size,
                "decoder entry outside Thumb text",
            )?;
            offsets.push((name, offset));
        }
        Ok(Self {
            bytes: elf.segment_data(load)?,
            fields: abi(&elf)?,
            offsets,
        })
    }

    // A content-addressed script makes Cargo relink when any module byte changes.
    pub fn script(&self) -> String {
        let mut script = String::from("SECTIONS { .cal_module 0 (INFO) : {\n");
        for word in words(self.bytes) {
            writeln!(script, "LONG(0x{word:08x})").unwrap();
        }
        script.push_str("} :NONE }\n");
        script
    }

    pub fn definitions(&self) -> impl Iterator<Item = (&'static str, u32)> + '_ {
        self.offsets.iter().copied().chain([
            ("__cal_module_bytes", self.bytes.len() as u32),
            ("__cal_checksum", checksum(self.bytes)),
        ])
    }

    pub fn verify(&self, player: &[u8]) -> Result<(), String> {
        require(
            module(player)?.is_some_and(|payload| payload.starts_with(self.bytes))
                && value(&Elf::parse(player)?, "__cal_module_bytes")? as usize == self.bytes.len(),
            "decoder payload differs from worker ELF",
        )?;
        let elf = Elf::parse(player)?;
        require(abi(&elf)? == self.fields, "decoder shared ABI mismatch")?;
        for (name, v) in self.definitions() {
            require(value(&elf, name)? == v, name)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retained_region_limits() {
        assert_eq!((RETAINED, CAPACITY), (0x0302_4000, 48 * 1024));
        for len in [0, 1, CAPACITY - 1, CAPACITY + 4, u32::MAX] {
            assert!(bounds(len).is_err());
        }
        bounds(CAPACITY).unwrap();
    }
    #[test]
    fn guard_uses_little_endian_words() {
        assert_eq!(
            checksum(&[1, 2, 3, 4]),
            (0x811c9dc5u32 ^ 0x04030201).wrapping_mul(0x01000193)
        );
    }

    #[test]
    #[ignore = "requires NANO_RX pointing to the split ELF and sibling cal.elf"]
    fn linked_pair_rejects_mutations() {
        let path = crate::player::test_image();
        let raw = std::fs::read(&path).unwrap();
        let cal = std::fs::read(path.with_file_name("cal.elf")).unwrap();
        let worker = Worker::parse(&cal).unwrap();
        worker.verify(&raw).unwrap();
        let elf = Elf::parse(&raw).unwrap();
        let section = elf.section_by_name(".cal_module").unwrap();
        for at in [
            section.header_offset,
            section.offset as usize,
            (section.offset + section.size - 1) as usize,
        ] {
            let mut bad = raw.clone();
            bad[at] ^= 1;
            assert!(worker.verify(&bad).is_err());
        }
        for name in ABI.into_iter().chain([
            "__cal_module_load",
            "__companion_checksum",
            "__cal_rx_source",
            "__cal_rx_limit",
            "__cal_rx_base",
            "__cal_rx_end",
            "__cal_checksum",
            "__cal_module_bytes",
            "__cal_worker_offset",
            "opendac_decode_core_reset",
        ]) {
            let mut bad = raw.clone();
            bad[elf.symbols_named(name)[0].entry_offset + 4] ^= 1;
            assert!(worker.verify(&bad).is_err(), "{name}");
        }
        let candidate = crate::nano::pack_elf(&raw, crate::nano::PLAYER_PROFILE).unwrap();
        crate::nano::verify(&candidate, &raw, crate::nano::PLAYER_PROFILE).unwrap();
        let rx = crate::nano::elf_rx(&raw, crate::nano::PLAYER_PROFILE).unwrap();
        for (name, offset, size) in [
            (".sig_store", signal_store::OFFSET, signal_store::BYTES),
            (".play_store", playback_store::OFFSET, playback_store::BYTES),
        ] {
            let Some(section) = elf.section_by_name(name) else {
                continue;
            };
            let store = elf.section_slice(section).unwrap();
            assert_eq!(&candidate[offset..offset + size], store);
            for at in [
                section.header_offset,
                section.header_offset + 8,
                section.offset as usize,
            ] {
                let mut bad = raw.clone();
                if at == section.header_offset + 8 {
                    bad[at] |= SHF_ALLOC as u8;
                } else {
                    bad[at] ^= 1;
                }
                assert!(
                    crate::nano::verify(&candidate, &bad, crate::nano::PLAYER_PROFILE).is_err()
                );
            }
        }
        let companion = module(&raw).unwrap().unwrap();
        let header = opendac::player_image::header(&rx, &companion).unwrap();
        let bin = [header.as_slice(), &rx, &companion].concat();
        let (rx, companion) = opendac::player_image::decode(&bin).unwrap();
        opendac::player_image::verify_companion(rx, companion).unwrap();
        assert_eq!(companion.len(), COMPANION_BYTES as usize);
        assert_eq!(&companion[..worker.bytes.len()], worker.bytes);
        assert!(
            companion[worker.bytes.len()..CAPACITY as usize]
                .iter()
                .all(|&b| b == 0)
        );

        let ext = elf.section_by_name(".core_a_extension").unwrap();
        let seal = super::companion(&elf).unwrap().unwrap();
        for at in [ext.header_offset, ext.offset as usize, seal.checksum_at] {
            let mut bad = raw.clone();
            bad[at] ^= 1;
            assert!(worker.verify(&bad).is_err());
        }
    }
}
