#![cfg(feature = "player")]
use opendac_board::fat::{BlockDevice, OwnedFat32};
use std::collections::BTreeMap;
const FAT: u64 = 32;
const MIRROR: u64 = FAT + 512;
const ROOT: u64 = MIRROR + 512;
const EOC: u32 = 0x0fff_ffff;
#[derive(Default)]
struct Disk {
    sectors: BTreeMap<u64, [u8; 512]>,
    writes: Vec<u64>,
    fail: Option<u64>,
    internal: bool,
    extra_sectors: u64,
}
fn put(b: &mut [u8], i: usize, v: u32) {
    b[i..i + 4].copy_from_slice(&v.to_le_bytes());
}
impl Disk {
    fn sector(&mut self, n: u64) -> &mut [u8; 512] {
        self.sectors.entry(n).or_insert([0; 512])
    }
    fn card() -> Self {
        let mut d = Self::default();
        let cap = d.sectors() as u32;
        let b = d.sector(0);
        b[12] = 2;
        b[13] = 1;
        b[14] = 32;
        b[16] = 2;
        put(b, 32, cap);
        put(b, 36, 512);
        put(b, 44, 2);
        b[48] = 1;
        b[50] = 6;
        b[510..].copy_from_slice(&[0x55, 0xaa]);
        let b = d.sector(1);
        put(b, 0, 0x41615252);
        put(b, 484, 0x61417272);
        put(b, 508, 0xaa550000);
        for i in [FAT, MIRROR] {
            let b = d.sector(i);
            put(b, 0, EOC - 7);
            put(b, 4, EOC);
            put(b, 8, EOC);
            put(b, 12, 0xa0000000);
        }
        d
    }
}
impl BlockDevice for Disk {
    type Error = ();
    fn sectors(&self) -> u64 {
        ROOT + 65530 + self.extra_sectors
    }
    fn read_sector(&mut self, n: u64, b: &mut [u8; 512]) -> Result<(), ()> {
        *b = self.sectors.get(&n).copied().unwrap_or([0; 512]);
        Ok(())
    }
    fn cache_write(&mut self, n: u64, b: &[u8; 512]) -> bool {
        self.writes.push(n);
        if self.fail == Some(n) {
            return false;
        }
        *self.sector(n) = *b;
        true
    }
    fn cache_id(&self) -> Option<[u32; 4]> {
        (!self.internal).then_some([0; 4])
    }
}
#[test]
fn mirrored_creation_and_read_only_reopen() {
    let mut fs = OwnedFat32::mount(Disk::card()).unwrap();
    assert_eq!(fs.cache_file(false), None);
    let f = fs.cache_file(true).unwrap();
    assert_eq!(f.lba, ROOT + 1);
    let mut d = fs.into_device();
    assert_eq!(&d.sector(f.lba)[..8], b"ODIDX011");
    assert!(d.sector(f.lba)[8..].iter().all(|&x| x == 0));
    for i in 0..3 {
        assert_eq!(d.sectors.get(&(FAT + i)), d.sectors.get(&(MIRROR + i)));
    }
    assert_eq!(d.sector(FAT)[15], 0xa0);
    assert_eq!(&d.sector(1)[492..496], &259u32.to_le_bytes());
    assert_eq!(&d.sector(ROOT)[..11], b"OPENDAC IDX");
    d.writes.clear();
    let mut fs = OwnedFat32::mount(d).unwrap();
    assert_eq!(fs.cache_file(false), Some(f));
    assert!(fs.device().writes.is_empty());
    let mut d = fs.into_device();
    d.sector(f.lba)[0] = 0;
    let mut fs = OwnedFat32::mount(d).unwrap();
    assert_eq!(fs.cache_file(true), None);
    assert!(fs.device().writes.is_empty());
}
#[test]
fn refuse_unsafe_media_before_writing() {
    for case in 0..6 {
        let mut d = Disk::card();
        match case {
            0 => d.internal = true,
            1 => d.sector(0)[40] = 0x80,
            2 => put(d.sector(MIRROR + 2), 8, EOC),
            3 => put(d.sector(MIRROR), 8, 3),
            4 => {
                d.sector(ROOT)[..11].copy_from_slice(b"OPENDAC IDX");
            }
            _ => {
                for i in [FAT, MIRROR] {
                    put(d.sector(i), 8, 2);
                }
            }
        }
        let mut fs = OwnedFat32::mount(d).unwrap();
        assert_eq!(fs.cache_file(true), None);
        assert!(fs.device().writes.is_empty());
    }
}
#[test]
fn failed_writes_do_not_publish_unsigned_file() {
    for n in [FAT, MIRROR, ROOT + 1, ROOT] {
        let mut d = Disk::card();
        d.fail = Some(n);
        let mut fs = OwnedFat32::mount(d).unwrap();
        assert_eq!(fs.cache_file(true), None);
        assert_eq!(fs.into_device().sector(ROOT)[0], 0);
    }
}

#[test]
fn partition_with_eight_sector_clusters() {
    let mut d = Disk::card();
    let start = 2048;
    let length = ROOT + 65530 * 8;
    d.extra_sectors = start + 65530 * 7;
    d.sector(0)[13] = 8;
    put(d.sector(0), 32, length as u32);
    d.sectors = std::mem::take(&mut d.sectors)
        .into_iter()
        .map(|(n, b)| (n + start, b))
        .collect();
    let mbr = d.sector(0);
    mbr[510..].copy_from_slice(&[0x55, 0xaa]);
    mbr[450] = 0x0c;
    put(mbr, 454, start as u32);
    put(mbr, 458, length as u32);
    let mut fs = OwnedFat32::mount(d).unwrap();
    let file = fs.cache_file(true).unwrap();
    assert_eq!(file.lba, start + ROOT + 8);
    assert_eq!(fs.cache_file(false), Some(file));
    let mut d = fs.into_device();
    // Break the contiguous chain while preserving the directory and signature.
    for fat in [FAT, MIRROR] {
        put(d.sector(start + fat), 3 * 4, 5);
    }
    d.writes.clear();
    let mut fs = OwnedFat32::mount(d).unwrap();
    assert_eq!(fs.cache_file(true), None);
    assert!(fs.device().writes.is_empty());
}
