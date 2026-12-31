//! Pair a separately linked CAL decoder with its Core A player. Only the
//! worker's RX bytes travel in the non-allocated player ELF section.
use crate::elf::{
    EM_ARM, ET_EXEC, Elf, PT_LOAD, SHF_ALLOC, SHF_WRITE, SHN_ABS, SHN_UNDEF, SHT_NOBITS,
};
use crate::nano::require;
use opendac::nano_layout::{CAL_RX_BASE, CATALOG_BASE, CATALOG_BYTES, RX_BASE};
use std::fmt::Write;

const RETAINED: u32 = CATALOG_BASE + CATALOG_BYTES;
const CAPACITY: u32 = RX_BASE - RETAINED;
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
    require(fields[0] == 1, "unsupported decoder ABI")?;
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

/// Validate the split format independently of a local worker build.
pub fn module(raw: &[u8]) -> Result<Option<&[u8]>, String> {
    let elf = Elf::parse(raw)?;
    let mut sections = elf.sections.iter().filter(|s| s.name == ".cal_module");
    let Some(section) = sections.next() else {
        require(
            ![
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
    abi(&elf)?;
    for (name, expected) in [
        ("__cal_module_bytes", section.size),
        ("__cal_checksum", checksum(bytes)),
        ("__cal_module_load", CATALOG_BASE),
        ("__cal_rx_source", RETAINED),
        ("__cal_rx_limit", RETAINED + section.size),
        ("__cal_rx_base", CAL_RX_BASE),
        ("__cal_rx_end", CAL_RX_BASE + section.size),
    ] {
        require(
            value(&elf, name)? == expected,
            &format!("decoder mismatch at {name}"),
        )?;
    }
    for (_, name, alias) in ENTRIES {
        let offset = value(&elf, name)?;
        require(
            offset % 2 == 1 && offset < section.size && value(&elf, alias)? == RETAINED + offset,
            "invalid decoder entry",
        )?;
    }
    Ok(Some(bytes))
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
            module(player)? == Some(self.bytes),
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

/// Produce the symbol-free emulator image from the verified pair.
pub fn player_bin(raw: &[u8]) -> Result<Vec<u8>, String> {
    let rx = crate::nano::elf_rx(raw, crate::nano::PLAYER_PROFILE)?;
    let cal = module(raw)?.ok_or("missing split decoder")?;
    let header = opendac::player_image::header(&rx, cal)?;
    Ok([header.as_slice(), &rx, cal].concat())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retained_region_limits() {
        assert_eq!(CAPACITY, 48 * 1024);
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
        let bin = player_bin(&raw).unwrap();
        assert_eq!(opendac::player_image::decode(&bin).unwrap().1, worker.bytes);
    }
}
