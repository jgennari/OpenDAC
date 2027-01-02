//! Decode the main load segments in a retail Nano IMG.

use std::ops::Range;

use opendac::nano_layout::{
    HIGHRAM0_START, HIGHRAM1_END, RX_BASE, SLOT_BYTES, SLOT_HEADER_BYTES, SYSRAM0_START,
    SYSRAM1_END,
};

const MAGIC: [u8; 4] = [0x26, 0x20, 0x23, 0x12];
const TABLE_START: usize = SLOT_HEADER_BYTES + 8;
const DESCRIPTOR_BYTES: usize = 32;
const SYSRAM0: Range<u32> = SYSRAM0_START..RX_BASE;
const SYSRAM1: Range<u32> = RX_BASE..SYSRAM1_END;
const HIGHRAM: Range<u32> = HIGHRAM0_START..HIGHRAM1_END;

#[derive(Debug)]
pub(super) struct Retail<'a> {
    pub startup: Vec<(u32, &'a [u8])>,
    pub rx: &'a [u8],
    pub ram: Option<(u32, &'a [u8])>,
}

pub(super) fn matches(data: &[u8]) -> bool {
    (data.len() < SLOT_BYTES || data.len() == SLOT_BYTES + 4)
        && (data.starts_with(&MAGIC) || data.get(12..24) == Some(b"\x10\x32\x54\x76Rockchip"))
        && data.get(0x1f8..SLOT_HEADER_BYTES) == Some(b"RKnanoFW")
}

pub(super) fn decode(data: &[u8]) -> Result<Retail<'_>, String> {
    if !matches(data) {
        return Err("invalid retail Nano IMG signature or size".into());
    }
    let header = data
        .get(SLOT_HEADER_BYTES..TABLE_START)
        .ok_or("truncated retail Nano IMG header")?;
    if word(header, 0) != RX_BASE {
        return Err("invalid retail Nano IMG load base".into());
    }
    let count = word(header, 4) as usize;
    let table_end = count
        .checked_mul(DESCRIPTOR_BYTES)
        .and_then(|size| TABLE_START.checked_add(size))
        .ok_or("retail Nano IMG descriptor table size overflow")?;
    let table = data
        .get(TABLE_START..table_end)
        .ok_or("truncated retail Nano IMG descriptor table")?;
    let mut descriptors = table.chunks_exact(DESCRIPTOR_BYTES);
    let main = descriptors
        .next()
        .ok_or("missing retail Nano IMG main descriptor")?;

    let rx = load(data, table_end, main, &[SYSRAM1])
        .map_err(|err| format!("retail Nano IMG main RX: {err}"))?
        .filter(|&(address, _)| address == RX_BASE)
        .map(|(_, bytes)| bytes)
        .ok_or("missing retail Nano IMG main RX at the load base")?;
    validate_vectors(rx)?;
    let ram = load(data, table_end, &main[12..], &[SYSRAM0])
        .map_err(|err| format!("retail Nano IMG main data: {err}"))?;
    validate_destination(word(main, 24), word(main, 28), &[SYSRAM0])
        .map_err(|err| format!("retail Nano IMG main BSS: {err}"))?;

    // Overlay slots can be empty and reuse destinations. Only the main
    // descriptor and V3 startup overlay contribute boot-time bytes.
    let windows = [SYSRAM0, RX_BASE..super::bus::RETAIL_END, HIGHRAM];
    let mut startup = Vec::new();
    for (index, descriptor) in descriptors.enumerate() {
        let slot = index + 1;
        let code = load(data, table_end, descriptor, &windows)
            .map_err(|err| format!("retail Nano IMG descriptor {slot} RX: {err}"))?;
        let init = load(data, table_end, &descriptor[12..], &windows)
            .map_err(|err| format!("retail Nano IMG descriptor {slot} data: {err}"))?;
        if slot == 1 && data.len() == SLOT_BYTES + 4 && data.get(16..24) == Some(b"Rockchip") {
            startup.extend(code);
            startup.extend(init);
        }
        validate_destination(word(descriptor, 24), word(descriptor, 28), &windows)
            .map_err(|err| format!("retail Nano IMG descriptor {slot} BSS: {err}"))?;
    }
    Ok(Retail { rx, ram, startup })
}

fn load<'a>(
    data: &'a [u8],
    table_end: usize,
    descriptor: &[u8],
    windows: &[Range<u32>],
) -> Result<Option<(u32, &'a [u8])>, &'static str> {
    let len = word(descriptor, 8);
    if len == 0 {
        return Ok(None);
    }
    let src = word(descriptor, 0);
    let dest = word(descriptor, 4);
    validate_destination(dest, len, windows)?;
    let offset = |address: u32| {
        address
            .checked_sub(RX_BASE)
            .and_then(|offset| SLOT_HEADER_BYTES.checked_add(offset as usize))
    };
    let start = offset(src)
        .filter(|&start| start >= table_end)
        .ok_or("source before descriptor table end")?;
    let end = src
        .checked_add(len)
        .and_then(offset)
        .ok_or("source range overflow")?;
    let bytes = data.get(start..end).ok_or("source range outside file")?;
    Ok(Some((dest, bytes)))
}

fn validate_destination(start: u32, len: u32, windows: &[Range<u32>]) -> Result<(), &'static str> {
    if len == 0 {
        return Ok(());
    }
    let end = start.checked_add(len).ok_or("destination range overflow")?;
    if windows
        .iter()
        .any(|window| window.start <= start && end <= window.end)
    {
        Ok(())
    } else {
        Err("destination range outside permitted RAM")
    }
}

fn validate_vectors(rx: &[u8]) -> Result<(), String> {
    const VECTOR_BYTES: usize = 8;
    if rx.len() < VECTOR_BYTES + 2 {
        return Err("truncated retail Nano IMG main vectors or reset instruction".into());
    }
    let stack = word(rx, 0);
    if stack <= SYSRAM0_START || stack > RX_BASE || !stack.is_multiple_of(8) {
        return Err("invalid retail Nano IMG initial stack pointer".into());
    }
    let reset = word(rx, 4);
    let code = RX_BASE + VECTOR_BYTES as u32..=RX_BASE + rx.len() as u32 - 2;
    if reset & 1 == 0 || !code.contains(&(reset & !1)) {
        return Err("invalid retail Nano IMG Thumb reset vector".into());
    }
    Ok(())
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    const COUNT: usize = 91;
    const PAYLOAD: usize = TABLE_START + COUNT * DESCRIPTOR_BYTES;
    const RX_LEN: usize = 0x100;
    const RAM: u32 = SYSRAM0_START + 0x4000;

    fn put(data: &mut [u8], offset: usize, value: u32) {
        data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn descriptor(data: &mut [u8], index: usize, words: [u32; 8]) {
        for (field, value) in words.into_iter().enumerate() {
            put(
                data,
                TABLE_START + index * DESCRIPTOR_BYTES + field * 4,
                value,
            );
        }
    }

    fn source(offset: usize) -> u32 {
        RX_BASE + (offset - SLOT_HEADER_BYTES) as u32
    }

    fn image() -> Vec<u8> {
        let mut data = vec![0; PAYLOAD + RX_LEN + 8];
        data[..4].copy_from_slice(&MAGIC);
        data[0x1f8..SLOT_HEADER_BYTES].copy_from_slice(b"RKnanoFW");
        put(&mut data, SLOT_HEADER_BYTES, RX_BASE);
        put(&mut data, SLOT_HEADER_BYTES + 4, COUNT as u32);
        descriptor(
            &mut data,
            0,
            [
                source(PAYLOAD),
                RX_BASE,
                RX_LEN as u32,
                source(PAYLOAD + RX_LEN),
                RAM,
                4,
                RAM + 4,
                4,
            ],
        );
        put(&mut data, PAYLOAD, RAM);
        put(&mut data, PAYLOAD + 4, RX_BASE + 0xe5);
        data[PAYLOAD + RX_LEN..PAYLOAD + RX_LEN + 4].copy_from_slice(b"data");
        let overlay = [
            source(PAYLOAD + RX_LEN + 4),
            HIGHRAM0_START,
            4,
            0,
            0,
            0,
            HIGHRAM0_START + 4,
            4,
        ];
        descriptor(&mut data, 35, overlay);
        descriptor(&mut data, COUNT - 1, overlay);
        data
    }

    #[test]
    fn returns_main_segments_with_empty_and_overlapping_overlays() {
        let data = image();
        let retail = decode(&data).unwrap();
        assert_eq!(retail.rx, &data[PAYLOAD..PAYLOAD + RX_LEN]);
        assert_eq!(retail.ram, Some((RAM, b"data".as_slice())));
    }

    #[test]
    fn local_import_runs_with_fresh_ram_and_internal_media_only() {
        use crate::nano::{Nano, validate, validate_release_slot};
        use opendac_thumb::Bus;
        let mut data = image();
        // ldr r0, [pc, #4]; ldr r1, [r0]; str r1, [r0, #4]; b .
        data[PAYLOAD + 0xe4..PAYLOAD + 0xec]
            .copy_from_slice(&[1, 0x48, 1, 0x68, 0x41, 0x60, 0xfe, 0xe7]);
        put(&mut data, PAYLOAD + 0xec, RAM);
        validate(&data).unwrap();
        assert!(validate_release_slot(&data).is_err());
        let mut nano = Nano::load(&data).unwrap();
        assert_eq!(nano.board.read(RAM + 4, 4).unwrap(), 0);
        nano.run(12).unwrap();
        assert_eq!(
            nano.board.read(RAM + 4, 4).unwrap(),
            u32::from_le_bytes(*b"data")
        );
        let mut disk = nano.take_emmc().unwrap();
        assert_eq!(disk.read_sector(8192).unwrap(), data[..512]);
        disk.store(8192, [0; 512]);
        let mut reboot = Nano::load(&data).unwrap();
        assert_eq!(reboot.board.read(RAM + 4, 4).unwrap(), 0);
        assert_eq!(
            reboot.take_emmc().unwrap().read_sector(8192).unwrap(),
            data[..512]
        );
    }

    #[test]
    fn full_update_with_crc_is_distinct_from_an_opendac_slot() {
        let mut data = image();
        data[12..24].copy_from_slice(b"\x10\x32\x54\x76Rockchip");
        data.resize(SLOT_BYTES, 0);
        assert!(!matches(&data));
        data.extend_from_slice(&[0; 4]);
        assert!(decode(&data).is_ok());
        assert!(crate::nano::validate_release_slot(&data).is_err());
        data.push(0);
        assert!(!matches(&data));
    }

    #[test]
    fn accepts_empty_main_data() {
        let mut data = image();
        put(&mut data, TABLE_START + 20, 0);
        assert!(decode(&data).unwrap().ram.is_none());
    }

    #[test]
    fn rejects_every_truncated_prefix() {
        let data = image();
        for end in 0..data.len() {
            assert!(decode(&data[..end]).is_err(), "accepted length {end}");
        }
    }

    #[test]
    fn rejects_invalid_header_table_and_segment_ranges() {
        let overlay = TABLE_START + (COUNT - 1) * DESCRIPTOR_BYTES;
        for (offset, value) in [
            (0, 0),
            (0x1f8, 0),
            (SLOT_HEADER_BYTES, RX_BASE + 4),
            (SLOT_HEADER_BYTES + 4, 0),
            (SLOT_HEADER_BYTES + 4, u32::MAX),
            (TABLE_START, RX_BASE - 1),
            (TABLE_START, source(PAYLOAD - 1)),
            (TABLE_START, u32::MAX - 1),
            (TABLE_START + 4, RX_BASE + 4),
            (TABLE_START + 16, RX_BASE - 2),
            (TABLE_START + 24, RX_BASE - 2),
            (overlay, source(PAYLOAD + RX_LEN + 5)),
            (overlay + 4, HIGHRAM1_END - 2),
            (overlay + 24, u32::MAX - 1),
        ] {
            let mut data = image();
            put(&mut data, offset, value);
            assert!(decode(&data).is_err(), "accepted {value:#x} at {offset:#x}");
        }
    }

    #[test]
    fn rejects_invalid_stack_and_thumb_reset() {
        for (offset, value) in [
            (0, SYSRAM0_START),
            (0, RX_BASE + 8),
            (0, RAM + 4),
            (4, RX_BASE + 0xe4),
            (4, RX_BASE + 5),
            (4, RX_BASE + RX_LEN as u32 + 1),
        ] {
            let mut data = image();
            put(&mut data, PAYLOAD + offset, value);
            assert!(decode(&data).is_err(), "accepted vector {value:#x}");
        }
    }
}
