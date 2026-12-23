//! Minimal self-contained ELF32 little-endian parser for the firmware tools.

use std::collections::BTreeMap;

pub const EM_ARM: u16 = 40;
pub const ET_EXEC: u16 = 2;
pub const PT_LOAD: u32 = 1;
pub const SHT_SYMTAB: u32 = 2;
pub const SHT_STRTAB: u32 = 3;
pub const SHT_NOBITS: u32 = 8;
pub const SHF_ALLOC: u32 = 2;
pub const SHF_WRITE: u32 = 1;
pub const SHN_ABS: u16 = 0xfff1;
pub const SHN_UNDEF: u16 = 0;

#[derive(Debug, Clone)]
pub struct Segment {
    pub kind: u32,
    pub offset: u32,
    pub vaddr: u32,
    pub paddr: u32,
    pub filesz: u32,
    pub memsz: u32,
    pub flags: u32,
    pub align: u32,
}

#[derive(Debug, Clone)]
pub struct Section {
    pub index: usize,
    pub name: String,
    pub kind: u32,
    pub flags: u32,
    pub addr: u32,
    pub offset: u32,
    pub size: u32,
    pub link: u32,
    pub info: u32,
    pub entsize: u32,
    pub header_offset: usize,
}

#[derive(Debug, Clone)]
pub struct Symbol {
    pub index: usize,
    pub name: String,
    pub value: u32,
    pub size: u32,
    pub kind: u8,
    pub shndx: u16,
    pub entry_offset: usize,
}

#[derive(Debug, Clone)]
pub struct Symtab {
    pub section_offset: u32,
    pub entsize: u32,
    pub symbols: Vec<Symbol>,
}

#[derive(Debug, Clone)]
pub struct Elf<'a> {
    pub data: &'a [u8],
    pub e_type: u16,
    pub e_machine: u16,
    pub e_entry: u32,
    pub e_phoff: u32,
    pub e_shoff: u32,
    pub e_phentsize: u16,
    pub e_shentsize: u16,
    pub segments: Vec<Segment>,
    pub sections: Vec<Section>,
    pub symtab: Option<Symtab>,
}

fn u16_at(data: &[u8], offset: usize) -> Result<u16, String> {
    let bytes = data
        .get(offset..offset + 2)
        .ok_or_else(|| "truncated ELF".to_string())?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn u32_at(data: &[u8], offset: usize) -> Result<u32, String> {
    let bytes = data
        .get(offset..offset + 4)
        .ok_or_else(|| "truncated ELF".to_string())?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn slice_at(data: &[u8], offset: usize, size: usize) -> Result<&[u8], String> {
    offset
        .checked_add(size)
        .and_then(|end| data.get(offset..end))
        .ok_or_else(|| "truncated ELF".to_string())
}

fn c_string(data: &[u8], offset: usize) -> Result<String, String> {
    let tail = data
        .get(offset..)
        .ok_or_else(|| "ELF string offset outside table".to_string())?;
    let end = tail
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(tail.len());
    Ok(String::from_utf8_lossy(&tail[..end]).into_owned())
}

impl<'a> Elf<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, String> {
        if data.len() < 52 || data.get(..4) != Some(b"\x7fELF") {
            return Err("not an ELF file".into());
        }
        if data[4] != 1 || data[5] != 1 || data[6] != 1 {
            return Err("expected ARM ELF32 little-endian executable".into());
        }
        let e_type = u16_at(data, 16)?;
        let e_machine = u16_at(data, 18)?;
        let e_version = u32_at(data, 20)?;
        if e_version != 1 {
            return Err("invalid ELF version".into());
        }
        let e_entry = u32_at(data, 24)?;
        let e_phoff = u32_at(data, 28)?;
        let e_shoff = u32_at(data, 32)?;
        let e_ehsize = u16_at(data, 40)?;
        let e_phentsize = u16_at(data, 42)?;
        let e_phnum = u16_at(data, 44)?;
        let e_shentsize = u16_at(data, 46)?;
        let e_shnum = u16_at(data, 48)?;
        let e_shstrndx = u16_at(data, 50)?;
        if e_ehsize < 52 {
            return Err("invalid ELF header size".into());
        }

        let mut segments = Vec::new();
        if e_phnum > 0 {
            if e_phentsize < 32 {
                return Err("invalid ELF program header size".into());
            }
            let phoff = e_phoff as usize;
            slice_at(data, phoff, e_phnum as usize * e_phentsize as usize)?;
            for index in 0..e_phnum as usize {
                let base = phoff + index * e_phentsize as usize;
                segments.push(Segment {
                    kind: u32_at(data, base)?,
                    offset: u32_at(data, base + 4)?,
                    vaddr: u32_at(data, base + 8)?,
                    paddr: u32_at(data, base + 12)?,
                    filesz: u32_at(data, base + 16)?,
                    memsz: u32_at(data, base + 20)?,
                    flags: u32_at(data, base + 24)?,
                    align: u32_at(data, base + 28)?,
                });
            }
        }

        let mut raw_sections = Vec::new();
        if e_shoff != 0 {
            if e_shentsize < 40 {
                return Err("invalid ELF section header size".into());
            }
            let shoff = e_shoff as usize;
            let mut shnum = e_shnum as usize;
            if e_shnum == 0 {
                shnum = u32_at(data, shoff + 20)? as usize;
            }
            slice_at(data, shoff, shnum * e_shentsize as usize)?;
            for index in 0..shnum {
                let base = shoff + index * e_shentsize as usize;
                let sh_name = u32_at(data, base)?;
                let kind = u32_at(data, base + 4)?;
                let flags = u32_at(data, base + 8)?;
                let addr = u32_at(data, base + 12)?;
                let offset = u32_at(data, base + 16)?;
                let size = u32_at(data, base + 20)?;
                let link = u32_at(data, base + 24)?;
                let info = u32_at(data, base + 28)?;
                let entsize = u32_at(data, base + 36)?;
                raw_sections.push((
                    index, sh_name, kind, flags, addr, offset, size, link, info, entsize, base,
                ));
            }
            let shstr = if (e_shstrndx as usize) < raw_sections.len() {
                Some(&raw_sections[e_shstrndx as usize])
            } else if e_shstrndx == 0 {
                None
            } else {
                return Err("invalid ELF section name table".into());
            };
            let string_table = match shstr {
                Some(section) => slice_at(data, section.5 as usize, section.6 as usize)?,
                None => &[][..],
            };
            let mut sections = Vec::with_capacity(raw_sections.len());
            for (
                index,
                sh_name,
                kind,
                flags,
                addr,
                offset,
                size,
                link,
                info,
                entsize,
                header_offset,
            ) in raw_sections
            {
                let name = if sh_name == 0 {
                    String::new()
                } else {
                    c_string(string_table, sh_name as usize)?
                };
                sections.push(Section {
                    index,
                    name,
                    kind,
                    flags,
                    addr,
                    offset,
                    size,
                    link,
                    info,
                    entsize,
                    header_offset,
                });
            }
            let symtab_section = sections.iter().find(|section| section.name == ".symtab");
            let symtab = match symtab_section {
                Some(section) if section.kind == SHT_SYMTAB => {
                    Some(Self::parse_symtab(data, section, &sections)?)
                }
                _ => None,
            };
            return Ok(Self {
                data,
                e_type,
                e_machine,
                e_entry,
                e_phoff,
                e_shoff,
                e_phentsize,
                e_shentsize,
                segments,
                sections,
                symtab,
            });
        }

        Ok(Self {
            data,
            e_type,
            e_machine,
            e_entry,
            e_phoff,
            e_shoff,
            e_phentsize,
            e_shentsize,
            segments,
            sections: Vec::new(),
            symtab: None,
        })
    }

    fn parse_symtab(
        data: &[u8],
        section: &Section,
        sections: &[Section],
    ) -> Result<Symtab, String> {
        if section.entsize == 0 || !section.size.is_multiple_of(section.entsize) {
            return Err("invalid symbol table section".into());
        }
        let strings = sections
            .get(section.link as usize)
            .filter(|linked| linked.kind == SHT_STRTAB)
            .ok_or_else(|| "symbol table points at a missing string table".to_string())?;
        let string_data = slice_at(data, strings.offset as usize, strings.size as usize)?;
        let table = slice_at(data, section.offset as usize, section.size as usize)?;
        let count = section.size as usize / section.entsize as usize;
        let mut symbols = Vec::with_capacity(count);
        for index in 0..count {
            let base = index * section.entsize as usize;
            let entry = &table[base..base + 16.min(table.len() - base)];
            if entry.len() < 16 {
                return Err("truncated symbol table".into());
            }
            let st_name = u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]);
            let value = u32::from_le_bytes([entry[4], entry[5], entry[6], entry[7]]);
            let shndx = u16::from_le_bytes([entry[14], entry[15]]);
            let name = c_string(string_data, st_name as usize)?;
            symbols.push(Symbol {
                index,
                name,
                value,
                size: u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]),
                kind: entry[12] & 0x0f,
                shndx,
                entry_offset: section.offset as usize + base,
            });
        }
        Ok(Symtab {
            section_offset: section.offset,
            entsize: section.entsize,
            symbols,
        })
    }

    pub fn section_by_name(&self, name: &str) -> Option<&Section> {
        self.sections.iter().find(|section| section.name == name)
    }

    pub fn section_slice(&self, section: &Section) -> Result<&'a [u8], String> {
        if section.kind == SHT_NOBITS {
            return Ok(&[]);
        }
        slice_at(self.data, section.offset as usize, section.size as usize)
    }

    pub fn symbols_named(&self, name: &str) -> Vec<&Symbol> {
        match &self.symtab {
            Some(table) => table
                .symbols
                .iter()
                .filter(|symbol| symbol.name == name)
                .collect(),
            None => Vec::new(),
        }
    }

    pub fn has_symbol(&self, name: &str) -> bool {
        self.symtab
            .as_ref()
            .is_some_and(|table| table.symbols.iter().any(|symbol| symbol.name == name))
    }

    pub fn segment_data(&self, segment: &Segment) -> Result<&'a [u8], String> {
        slice_at(self.data, segment.offset as usize, segment.filesz as usize)
    }
}

impl Segment {
    /// Match pyelftools' strict ELF_SECTION_IN_SEGMENT checks.
    pub fn section_in_segment(&self, section: &Section) -> bool {
        const PT_TLS: u32 = 7;
        const PT_PHDR: u32 = 6;
        const PT_DYNAMIC: u32 = 2;
        const PT_GNU_EH_FRAME: u32 = 0x6474_e550;
        const PT_GNU_STACK: u32 = 0x6474_e551;
        const PT_GNU_RELRO: u32 = 0x6474_e552;
        const SHF_TLS: u32 = 0x400;
        let segtype = self.kind;
        let sectype = section.kind;
        let secflags = section.flags;
        if secflags & SHF_TLS != 0 && matches!(segtype, PT_TLS | PT_GNU_RELRO | PT_LOAD) {
            // TLS is allowed in these segments.
        } else if secflags & SHF_TLS == 0 && !matches!(segtype, PT_TLS | PT_PHDR) {
            // Ordinary sections are allowed outside TLS/PHDR segments.
        } else {
            return false;
        }
        if secflags & SHF_ALLOC == 0
            && matches!(
                segtype,
                PT_LOAD | PT_DYNAMIC | PT_GNU_EH_FRAME | PT_GNU_RELRO | PT_GNU_STACK
            )
        {
            return false;
        }
        if secflags & SHF_ALLOC != 0 {
            let secaddr = section.addr as u64;
            let vaddr = self.vaddr as u64;
            let memsz = self.memsz as u64;
            let size = section.size as u64;
            if !(secaddr >= vaddr
                && secaddr - vaddr + size <= memsz
                && (memsz == 0 || secaddr - vaddr < memsz))
            {
                return false;
            }
        }
        if sectype == SHT_NOBITS {
            return true;
        }
        let secoffset = section.offset as u64;
        let poffset = self.offset as u64;
        let filesz = self.filesz as u64;
        let size = section.size as u64;
        secoffset >= poffset
            && secoffset - poffset + size <= filesz
            && (filesz == 0 || secoffset - poffset < filesz)
    }
}

/// Parse ARM EABI build attributes from a `.ARM.attributes` section.
pub fn arm_attribute_tags(data: &[u8]) -> Result<BTreeMap<u32, u64>, String> {
    if data.first() != Some(&b'A') {
        return Err("invalid ARM attributes format".into());
    }
    let mut tags = BTreeMap::new();
    let mut pos = 1usize;
    while pos < data.len() {
        let length = u32_at(data, pos)? as usize;
        if length < 5 || pos + length > data.len() {
            return Err("invalid ARM attributes subsection".into());
        }
        let subsection_end = pos + length;
        let vendor_start = pos + 4;
        let vendor_end = data[vendor_start..subsection_end]
            .iter()
            .position(|&byte| byte == 0)
            .map(|index| vendor_start + index)
            .ok_or_else(|| "unterminated ARM attributes vendor".to_string())?;
        let mut sub = vendor_end + 1;
        while sub < subsection_end {
            let sub_start = sub;
            let (tag, next) = read_uleb(data, sub, subsection_end)?;
            sub = next;
            if matches!(tag, 1..=3) {
                let sub_length = u32_at(data, sub)? as usize;
                if sub_length < 5 || sub_start + sub_length > subsection_end {
                    return Err("invalid ARM attributes subsubsection".into());
                }
                let sub_end = sub_start + sub_length;
                sub += 4;
                if tag != 1 {
                    while sub < sub_end {
                        let (s_number, next) = read_uleb(data, sub, sub_end)?;
                        sub = next;
                        if s_number == 0 {
                            break;
                        }
                    }
                }
                while sub < sub_end {
                    let (attr_tag, next) = read_uleb(data, sub, sub_end)?;
                    sub = next;
                    match attr_tag {
                        4 | 5 | 67 => {
                            let end = data[sub..sub_end]
                                .iter()
                                .position(|&byte| byte == 0)
                                .map(|index| sub + index)
                                .ok_or_else(|| "unterminated ARM attribute string".to_string())?;
                            sub = end + 1;
                        }
                        32 => {
                            let (_, next) = read_uleb(data, sub, sub_end)?;
                            sub = next;
                            let end = data[sub..sub_end]
                                .iter()
                                .position(|&byte| byte == 0)
                                .map(|index| sub + index)
                                .ok_or_else(|| "unterminated ARM attribute vendor".to_string())?;
                            sub = end + 1;
                        }
                        65 => {
                            let (inner_tag, next) = read_uleb(data, sub, sub_end)?;
                            sub = next;
                            if inner_tag <= 3 {
                                sub += 4;
                                if inner_tag != 1 {
                                    while sub < sub_end {
                                        let (s_number, next) = read_uleb(data, sub, sub_end)?;
                                        sub = next;
                                        if s_number == 0 {
                                            break;
                                        }
                                    }
                                }
                            } else {
                                match inner_tag {
                                    4 | 5 | 67 => {
                                        let end = data[sub..sub_end]
                                            .iter()
                                            .position(|&byte| byte == 0)
                                            .map(|index| sub + index)
                                            .ok_or_else(|| {
                                                "unterminated ARM attribute string".to_string()
                                            })?;
                                        sub = end + 1;
                                    }
                                    _ => {
                                        let (_, next) = read_uleb(data, sub, sub_end)?;
                                        sub = next;
                                    }
                                }
                                if sub < sub_end && data[sub] == 0 {
                                    sub += 1;
                                }
                            }
                        }
                        _ => {
                            let (value, next) = read_uleb(data, sub, sub_end)?;
                            sub = next;
                            tags.insert(attr_tag as u32, value);
                        }
                    }
                }
                sub = sub_end;
            } else {
                return Err("expected ARM attributes file scope".into());
            }
        }
        pos = subsection_end;
    }
    Ok(tags)
}

fn read_uleb(data: &[u8], mut pos: usize, end: usize) -> Result<(u64, usize), String> {
    let mut result = 0u64;
    let mut shift = 0u32;
    loop {
        if pos >= end {
            return Err("truncated ULEB128".into());
        }
        let byte = data[pos];
        pos += 1;
        result |= ((byte & 0x7f) as u64) << shift;
        if byte & 0x80 == 0 {
            return Ok((result, pos));
        }
        shift += 7;
        if shift >= 64 {
            return Err("ULEB128 overflow".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_truncated_and_invalid_headers() {
        assert!(Elf::parse(b"").is_err());
        assert!(Elf::parse(b"not an ELF").is_err());
        let mut short = vec![0u8; 64];
        short[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
        assert!(Elf::parse(&short).is_err());
    }
}
