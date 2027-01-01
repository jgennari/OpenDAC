//! Deterministic ZIP/TAR/GZIP helpers implemented with the standard library.

pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

#[derive(Debug, Clone)]
pub struct ZipEntry {
    pub name: String,
    pub data: Vec<u8>,
    pub mode: u32,
    pub file_size: u32,
}

pub fn write_zip(entries: &[ZipEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for entry in entries {
        let name = entry.name.as_bytes();
        let crc = crc32(&entry.data);
        let size = entry.data.len() as u32;
        let offset = out.len() as u32;
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(&entry.data);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&((3u16 << 8) | 20).to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&(entry.mode << 16).to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name);
    }
    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&central_size.to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

pub fn read_zip(data: &[u8]) -> Result<Vec<ZipEntry>, String> {
    read_zip_entries(data, None)
}

pub(crate) fn read_stored_zip(data: &[u8], max_entries: usize) -> Result<Vec<ZipEntry>, String> {
    read_zip_entries(data, Some(max_entries))
}

fn read_zip_entries(
    data: &[u8],
    stored_max_entries: Option<usize>,
) -> Result<Vec<ZipEntry>, String> {
    if data.len() < 22 {
        return Err("invalid ZIP archive".into());
    }
    let max_back = (data.len() - 22).min(65_535);
    let eocd = (0..=max_back)
        .map(|back| data.len() - 22 - back)
        .find(|&offset| {
            data.get(offset..offset + 4) == Some(&0x0605_4b50u32.to_le_bytes())
                && u16::from_le_bytes([data[offset + 20], data[offset + 21]]) as usize
                    == data.len() - offset - 22
        })
        .ok_or_else(|| "invalid ZIP archive".to_string())?;
    let count = u16::from_le_bytes([data[eocd + 10], data[eocd + 11]]) as usize;
    if stored_max_entries.is_some_and(|max| count > max) {
        return Err("Unexpected player archive members".into());
    }
    let mut offset = u32::from_le_bytes([
        data[eocd + 16],
        data[eocd + 17],
        data[eocd + 18],
        data[eocd + 19],
    ]) as usize;
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        if offset + 46 > data.len()
            || data.get(offset..offset + 4) != Some(&0x0201_4b50u32.to_le_bytes())
        {
            return Err("invalid ZIP central directory".into());
        }
        let flags = u16::from_le_bytes([data[offset + 8], data[offset + 9]]);
        let method = u16::from_le_bytes([data[offset + 10], data[offset + 11]]);
        let crc = u32::from_le_bytes([
            data[offset + 16],
            data[offset + 17],
            data[offset + 18],
            data[offset + 19],
        ]);
        let compressed = u32::from_le_bytes([
            data[offset + 20],
            data[offset + 21],
            data[offset + 22],
            data[offset + 23],
        ]) as usize;
        let uncompressed = u32::from_le_bytes([
            data[offset + 24],
            data[offset + 25],
            data[offset + 26],
            data[offset + 27],
        ]) as usize;
        let name_len = u16::from_le_bytes([data[offset + 28], data[offset + 29]]) as usize;
        let extra_len = u16::from_le_bytes([data[offset + 30], data[offset + 31]]) as usize;
        let comment_len = u16::from_le_bytes([data[offset + 32], data[offset + 33]]) as usize;
        let external = u32::from_le_bytes([
            data[offset + 38],
            data[offset + 39],
            data[offset + 40],
            data[offset + 41],
        ]);
        let local_offset = u32::from_le_bytes([
            data[offset + 42],
            data[offset + 43],
            data[offset + 44],
            data[offset + 45],
        ]) as usize;
        let name = String::from_utf8_lossy(
            data.get(offset + 46..offset + 46 + name_len)
                .ok_or_else(|| "truncated ZIP central directory".to_string())?,
        )
        .into_owned();
        let local = data
            .get(local_offset..)
            .ok_or_else(|| "invalid ZIP local header".to_string())?;
        if local.len() < 30 || local.get(..4) != Some(&0x0403_4b50u32.to_le_bytes()) {
            return Err("invalid ZIP local header".into());
        }
        let local_name = u16::from_le_bytes([local[26], local[27]]) as usize;
        let local_extra = u16::from_le_bytes([local[28], local[29]]) as usize;
        let start = local_offset + 30 + local_name + local_extra;
        let compressed_data = data
            .get(start..start + compressed)
            .ok_or_else(|| "truncated ZIP member".to_string())?;
        let payload = if flags & 1 != 0 {
            return Err("encrypted ZIP members are unsupported".into());
        } else if method == 0 {
            compressed_data.to_vec()
        } else if method == 8 && stored_max_entries.is_none() {
            let inflated = inflate(compressed_data)?;
            if inflated.len() != uncompressed {
                return Err("ZIP member size mismatch".into());
            }
            inflated
        } else {
            return Err(format!("unsupported ZIP compression method {method}"));
        };
        if crc32(&payload) != crc {
            return Err(format!("ZIP member CRC mismatch for {name}"));
        }
        entries.push(ZipEntry {
            name,
            data: payload,
            mode: external >> 16,
            file_size: uncompressed as u32,
        });
        offset += 46 + name_len + extra_len + comment_len;
    }
    Ok(entries)
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    bit: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            bit: 0,
        }
    }

    fn bits(&mut self, count: u32) -> Result<u32, String> {
        let mut value = 0u32;
        for index in 0..count {
            if self.pos >= self.data.len() {
                return Err("truncated deflate stream".into());
            }
            let bit = (self.data[self.pos] >> self.bit) & 1;
            value |= (bit as u32) << index;
            self.bit += 1;
            if self.bit == 8 {
                self.bit = 0;
                self.pos += 1;
            }
        }
        Ok(value)
    }

    fn align(&mut self) {
        if self.bit != 0 {
            self.bit = 0;
            self.pos += 1;
        }
    }

    fn byte(&mut self) -> Result<u8, String> {
        let value = *self.data.get(self.pos).ok_or("truncated deflate stream")?;
        self.pos += 1;
        Ok(value)
    }
}

struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn build(lengths: &[u8]) -> Result<Self, String> {
        let mut counts = [0u16; 16];
        for &length in lengths {
            if length > 15 {
                return Err("invalid deflate code length".into());
            }
            counts[length as usize] += 1;
        }
        counts[0] = 0;
        let mut offsets = [0usize; 16];
        let mut total = 0usize;
        for length in 1..16 {
            offsets[length] = total;
            total += counts[length] as usize;
        }
        if total == 0 {
            return Ok(Self {
                counts,
                symbols: Vec::new(),
            });
        }
        let mut symbols = vec![0u16; total];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length != 0 {
                let offset = &mut offsets[length as usize];
                symbols[*offset] = symbol as u16;
                *offset += 1;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16, String> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0usize;
        for length in 1..=15 {
            code |= reader.bits(1)? as i32;
            let count = self.counts[length] as i32;
            if code - count < first {
                return self
                    .symbols
                    .get(index + (code - first) as usize)
                    .copied()
                    .ok_or_else(|| "invalid deflate code".to_string());
            }
            index += count as usize;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err("invalid deflate code".into())
    }
}

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u32; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u32; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

pub fn inflate(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut reader = BitReader::new(data);
    let mut out = Vec::new();
    loop {
        let final_block = reader.bits(1)? != 0;
        let kind = reader.bits(2)?;
        match kind {
            0 => {
                reader.align();
                let len = reader.byte()? as u16 | (reader.byte()? as u16) << 8;
                let nlen = reader.byte()? as u16 | (reader.byte()? as u16) << 8;
                if len != !nlen {
                    return Err("invalid stored deflate block".into());
                }
                for _ in 0..len {
                    out.push(reader.byte()?);
                }
            }
            1 => {
                let mut lit_lengths = vec![8u8; 288];
                for length in &mut lit_lengths[144..256] {
                    *length = 9;
                }
                for length in &mut lit_lengths[256..280] {
                    *length = 7;
                }
                let lit = Huffman::build(&lit_lengths)?;
                let dist = Huffman::build(&[5u8; 32])?;
                decode_block(&mut reader, &lit, &dist, &mut out)?;
            }
            2 => {
                let hlit = reader.bits(5)? as usize + 257;
                let hdist = reader.bits(5)? as usize + 1;
                let hclen = reader.bits(4)? as usize + 4;
                const ORDER: [usize; 19] = [
                    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
                ];
                let mut code_lengths = [0u8; 19];
                for &index in ORDER.iter().take(hclen) {
                    code_lengths[index] = reader.bits(3)? as u8;
                }
                let code_table = Huffman::build(&code_lengths)?;
                let mut lengths = Vec::with_capacity(hlit + hdist);
                while lengths.len() < hlit + hdist {
                    let symbol = code_table.decode(&mut reader)?;
                    match symbol {
                        0..=15 => lengths.push(symbol as u8),
                        16 => {
                            let previous = *lengths.last().ok_or("invalid deflate repeat")?;
                            let repeat = reader.bits(2)? as usize + 3;
                            for _ in 0..repeat {
                                lengths.push(previous);
                            }
                        }
                        17 => {
                            let repeat = reader.bits(3)? as usize + 3;
                            lengths.resize(lengths.len() + repeat, 0);
                        }
                        18 => {
                            let repeat = reader.bits(7)? as usize + 11;
                            lengths.resize(lengths.len() + repeat, 0);
                        }
                        _ => return Err("invalid deflate code length symbol".into()),
                    }
                }
                if lengths.len() != hlit + hdist {
                    return Err("invalid deflate code lengths".into());
                }
                let lit = Huffman::build(&lengths[..hlit])?;
                let dist = Huffman::build(&lengths[hlit..])?;
                decode_block(&mut reader, &lit, &dist, &mut out)?;
            }
            _ => return Err("invalid deflate block type".into()),
        }
        if final_block {
            break;
        }
    }
    Ok(out)
}

fn decode_block(
    reader: &mut BitReader<'_>,
    lit: &Huffman,
    dist: &Huffman,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    loop {
        let symbol = lit.decode(reader)?;
        if symbol < 256 {
            out.push(symbol as u8);
        } else if symbol == 256 {
            return Ok(());
        } else {
            let index = (symbol - 257) as usize;
            if index >= LENGTH_BASE.len() {
                return Err("invalid deflate length symbol".into());
            }
            let length = LENGTH_BASE[index] as usize + reader.bits(LENGTH_EXTRA[index])? as usize;
            let dist_symbol = dist.decode(reader)? as usize;
            if dist_symbol >= DIST_BASE.len() {
                return Err("invalid deflate distance symbol".into());
            }
            let distance =
                DIST_BASE[dist_symbol] as usize + reader.bits(DIST_EXTRA[dist_symbol])? as usize;
            if distance == 0 || distance > out.len() {
                return Err("invalid deflate distance".into());
            }
            for _ in 0..length {
                let byte = out[out.len() - distance];
                out.push(byte);
            }
        }
    }
}

pub struct TarMember {
    pub path: String,
    pub data: Vec<u8>,
    pub mode: u32,
    pub directory: bool,
}

pub fn write_tar_gz(members: &[TarMember]) -> Vec<u8> {
    let mut tar = Vec::new();
    for member in members {
        let mut header = [0u8; 512];
        let name = member.path.as_bytes();
        let name_len = name.len().min(100);
        header[..name_len].copy_from_slice(&name[..name_len]);
        put_octal(&mut header[100..108], member.mode as u64);
        put_octal(&mut header[108..116], 0);
        put_octal(&mut header[116..124], 0);
        put_octal(
            &mut header[124..136],
            if member.directory {
                0
            } else {
                member.data.len() as u64
            },
        );
        put_octal(&mut header[136..148], 0);
        for byte in &mut header[148..156] {
            *byte = b' ';
        }
        header[156] = if member.directory { b'5' } else { b'0' };
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let checksum: u64 = header.iter().map(|&byte| byte as u64).sum();
        let text = format!("{checksum:06o}\0 ");
        header[148..156].copy_from_slice(text.as_bytes());
        tar.extend_from_slice(&header);
        if !member.directory {
            tar.extend_from_slice(&member.data);
            let padding = (512 - member.data.len() % 512) % 512;
            tar.resize(tar.len() + padding, 0);
        }
    }
    tar.resize(tar.len() + 1024, 0);
    let crc = crc32(&tar);
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3];
    let mut offset = 0;
    while offset < tar.len() {
        let len = (tar.len() - offset).min(65_535);
        let final_block = offset + len == tar.len();
        out.push(if final_block { 1 } else { 0 });
        out.extend_from_slice(&(len as u16).to_le_bytes());
        out.extend_from_slice(&(!(len as u16)).to_le_bytes());
        out.extend_from_slice(&tar[offset..offset + len]);
        offset += len;
    }
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&(tar.len() as u32).to_le_bytes());
    out
}

fn put_octal(field: &mut [u8], value: u64) {
    let digits = field.len() - 1;
    let text = format!("{value:0digits$o}");
    let bytes = text.as_bytes();
    let start = bytes.len().saturating_sub(digits);
    field[..digits].fill(b'0');
    field[digits - (bytes.len() - start)..digits].copy_from_slice(&bytes[start..]);
    field[digits] = 0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deflate_stored_and_fixed_streams() {
        // zlib raw deflate of "hello" using fixed Huffman from Python.
        let data = [0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00];
        assert_eq!(inflate(&data).unwrap(), b"hello");
        let stored = [0x01, 0x05, 0x00, 0xfa, 0xff, b'h', b'e', b'l', b'l', b'o'];
        assert_eq!(inflate(&stored).unwrap(), b"hello");
    }

    fn unhex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn deflate_dynamic_stream() {
        let compressed = unhex(
            "258cc901003008c266e5d87f8606eb4781881595b1ca56630ca6ae8c1dbb10721454c69c7f66835c606b60c672aca79d0258f83b156af66a7a07b70f",
        );
        let expected = unhex(
            "6261636164646464626164616464616463626163616161616462646162646462636262646361646162636163646263636464616462646462636361646162646364616461636462626261626264636364636164626264616463626464636463616364616262626163616161616461636263616263636162626362636364636464",
        );
        assert_eq!(inflate(&compressed).unwrap(), expected);
    }

    #[test]
    fn zip_round_trip() {
        let entries = vec![
            ZipEntry {
                name: "a.txt".into(),
                data: b"hello".to_vec(),
                mode: 0,
                file_size: 5,
            },
            ZipEntry {
                name: "dir/b.bin".into(),
                data: vec![1, 2, 3],
                mode: 0o100755,
                file_size: 3,
            },
        ];
        let archive = write_zip(&entries);
        let read = read_zip(&archive).unwrap();
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].data, b"hello");
        assert_eq!(read[1].name, "dir/b.bin");
        assert_eq!(read[1].data, vec![1, 2, 3]);
    }
}
