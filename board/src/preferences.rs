//! Small FAT32 preferences file on the checked Internal partition.

use crate::emmc::{USER_END, USER_START};

const RESERVED: u32 = 320;
const FAT_SIZE: u32 = 3936;
const DATA: u32 = RESERVED + 2 * FAT_SIZE;
const ROOT: u32 = 2;
const END: u32 = USER_END - USER_START - DATA + ROOT;
const MASK: u32 = 0x0fff_ffff;
const EOC: u32 = 0x0fff_fff8;
const NAME: &[u8; 11] = b"OPENDAC CFG";
const MAGIC: &[u8; 8] = b"ODCFG001";
const SIZE: u32 = 20;

type Sector = [u8; 512];

/// Sector numbers are relative to the checked Internal partition, starting at
/// its boot sector. The caller holds exclusive access throughout an operation.
/// A successful write means programming has completed before the next I/O.
pub trait Storage {
    fn read_sector(&mut self, lba: u32, data: &mut [u8; 512]) -> bool;
    fn write_sector(&mut self, lba: u32, data: &[u8; 512]) -> bool;
}

pub fn load(device: &mut impl Storage) -> Option<[u8; 8]> {
    let mut sector = [0; 512];
    let mut volume = Volume::open(device, &mut sector)?;
    let cluster = volume.root(None)?.file?;
    volume.record(cluster)
}

pub fn save(device: &mut impl Storage, bytes: [u8; 8]) -> bool {
    save_record(device, bytes).is_some()
}

fn save_record(device: &mut impl Storage, bytes: [u8; 8]) -> Option<()> {
    let mut sector = [0; 512];
    let mut volume = Volume::open(device, &mut sector)?;
    let root = volume.root(None)?;
    if let Some(cluster) = root.file {
        if volume.record(cluster)? == bytes {
            return Some(());
        }
        return volume.write_record(cluster, bytes);
    }
    let slot = root.vacant?;
    let cluster = volume.free()?;
    volume.root(Some(cluster))?;

    // Make the free-space counters unknown before changing allocation.
    if volume.fsinfo {
        volume.invalidate_info(1)?;
        volume.invalidate_info(7)?;
    }
    volume.write_record(cluster, bytes)?;
    let (lba, offset) = fat_entry(cluster);
    for sector in [lba, lba + FAT_SIZE] {
        volume.read(sector)?;
        let old = dword(volume.sector, offset);
        if old & MASK != 0 {
            return None;
        }
        put32(volume.sector, offset, old | MASK);
        volume.write(sector)?;
    }

    // Publish last. A stopped create can leak a cluster but never publishes
    // an entry whose data or FAT writes have yet to complete.
    volume.read(slot.lba)?;
    if slot.append && slot.offset < 480 {
        volume.sector[slot.offset + 32] = 0;
    }
    let entry = &mut volume.sector[slot.offset..slot.offset + 32];
    entry.fill(0);
    entry[..11].copy_from_slice(NAME);
    entry[11] = 0x22; // hidden and archive
    entry[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
    entry[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
    put32(entry, 28, SIZE);
    volume.write(slot.lba)
}

#[derive(Clone, Copy)]
struct Slot {
    lba: u32,
    offset: usize,
    append: bool,
}

struct Root {
    file: Option<u32>,
    vacant: Option<Slot>,
}

struct Volume<'a, D> {
    device: &'a mut D,
    sector: &'a mut Sector,
    fsinfo: bool,
    dirty: bool,
}

impl<'a, D: Storage> Volume<'a, D> {
    fn open(device: &'a mut D, sector: &'a mut Sector) -> Option<Self> {
        device.read_sector(0, sector).then_some(())?;
        // Stock Nano BPB, with the mirrored FATs enabled and FAT32 version 0.
        let info = word(sector, 48);
        if sector[510..] != [0x55, 0xaa]
            || sector[11..21] != [0, 2, 1, 64, 1, 2, 0, 0, 0, 0]
            || word(sector, 22) != 0
            || dword(sector, 28) != 64
            || dword(sector, 32) != USER_END - USER_START
            || dword(sector, 36) != FAT_SIZE
            || dword(sector, 40) != 0
            || dword(sector, 44) != ROOT
            || !matches!(info, 1 | 0xffff)
            || word(sector, 50) != 6
            || &sector[82..90] != b"FAT32   "
        {
            return None;
        }
        let mut volume = Volume {
            device,
            sector,
            fsinfo: info == 1,
            dirty: false,
        };
        for lba in [RESERVED, RESERVED + FAT_SIZE] {
            volume.read(lba)?;
            // Some stock media lack the clean-shutdown bit in both copies.
            // Never clear a flag or accept a reported hard I/O error.
            let flags = dword(volume.sector, 4) & MASK;
            let dirty = flags != MASK;
            if flags | (1 << 27) != MASK || (lba != RESERVED && volume.dirty != dirty) {
                return None;
            }
            volume.dirty = dirty;
        }
        Some(volume)
    }

    fn read(&mut self, lba: u32) -> Option<()> {
        self.device.read_sector(lba, self.sector).then_some(())
    }

    fn write(&mut self, lba: u32) -> Option<()> {
        self.device.write_sector(lba, self.sector).then_some(())
    }

    fn link(&mut self, cluster: u32) -> Option<u32> {
        if !(ROOT..END).contains(&cluster) {
            return None;
        }
        let (lba, offset) = fat_entry(cluster);
        self.read(lba)?;
        let first = dword(self.sector, offset) & MASK;
        self.read(lba + FAT_SIZE)?;
        (dword(self.sector, offset) & MASK == first).then_some(first)
    }

    fn root(&mut self, reject_alias: Option<u32>) -> Option<Root> {
        let mut root = Root {
            file: None,
            vacant: None,
        };
        let mut cluster = ROOT;
        let mut ended = false;
        let mut lfn = false;
        for _ in 0..128 {
            let next = self.link(cluster)?;
            if !ended {
                let lba = data_lba(cluster);
                self.read(lba)?;
                for (i, entry) in self.sector.chunks_exact(32).enumerate() {
                    let first = entry[0];
                    if first == 0 || first == 0xe5 {
                        // Keep the next end marker in the same write as the entry.
                        if !lfn && (first == 0xe5 || i < 15 || next >= EOC) {
                            root.vacant.get_or_insert(Slot {
                                lba,
                                offset: i * 32,
                                append: first == 0,
                            });
                        }
                        if first == 0 {
                            ended = true;
                            break;
                        }
                        lfn = false;
                        continue;
                    }
                    if entry[11] == 0x0f {
                        if shadows_name(entry) {
                            return None;
                        }
                        lfn = true;
                        continue;
                    }
                    let start = u32::from(word(entry, 20)) << 16 | u32::from(word(entry, 26));
                    if entry[..11].eq_ignore_ascii_case(NAME) {
                        if root.file.is_some()
                            || lfn
                            || entry[11] & !0x26 != 0
                            || dword(entry, 28) != SIZE
                        {
                            return None;
                        }
                        root.file = Some(start);
                    } else if reject_alias == Some(start & MASK) {
                        return None;
                    }
                    lfn = false;
                }
            }
            if next >= EOC {
                // A one-cluster file can intersect the root only at its tail.
                return (root.file != Some(cluster)).then_some(root);
            }
            cluster = next;
        }
        None
    }

    fn free(&mut self) -> Option<u32> {
        // Music often occupies the first few MiB. Sample across the FAT,
        // including its last page, without scanning the whole partition.
        for sample in 0..64 {
            let mut page = sample * (FAT_SIZE - 1) / 63;
            if self.dirty {
                // Avoid the occupied prefix and partially mirrored music chains.
                page = FAT_SIZE - 1 - page;
                self.read(RESERVED + FAT_SIZE + page)?;
                if self.sector.iter().any(|&b| b != 0) {
                    continue;
                }
                self.read(RESERVED + page)?;
                if self.sector.iter().any(|&b| b != 0) {
                    continue;
                }
                let cluster = page * 128;
                self.read(data_lba(cluster))?;
                if matches!(self.sector[0], 0 | 0xff)
                    && self.sector.iter().all(|&b| b == self.sector[0])
                {
                    return Some(cluster);
                }
                continue;
            }
            self.read(RESERVED + page)?;
            for i in if page == 0 { 3..128 } else { 0..128 } {
                if dword(self.sector, i * 4) & MASK == 0 {
                    let cluster = page * 128 + i as u32;
                    if cluster >= END {
                        break;
                    }
                    return (self.link(cluster)? == 0).then_some(cluster);
                }
            }
        }
        None
    }

    fn record(&mut self, cluster: u32) -> Option<[u8; 8]> {
        if self.link(cluster)? < EOC {
            return None;
        }
        // Catch another root entry pointing directly at the same data.
        self.root(Some(cluster))?;
        self.read(data_lba(cluster))?;
        if &self.sector[..8] != MAGIC || dword(self.sector, 16) != checksum(self.sector) {
            return None;
        }
        self.sector[8..16].try_into().ok()
    }

    fn write_record(&mut self, cluster: u32, bytes: [u8; 8]) -> Option<()> {
        self.sector.fill(0);
        self.sector[..8].copy_from_slice(MAGIC);
        self.sector[8..16].copy_from_slice(&bytes);
        let sum = checksum(self.sector);
        put32(self.sector, 16, sum);
        self.write(data_lba(cluster))
    }

    fn invalidate_info(&mut self, lba: u32) -> Option<()> {
        self.read(lba)?;
        if dword(self.sector, 0) == 0x4161_5252
            && dword(self.sector, 484) == 0x6141_7272
            && dword(self.sector, 508) == 0xaa55_0000
            && (dword(self.sector, 488) != u32::MAX || dword(self.sector, 492) != u32::MAX)
        {
            self.sector[488..496].fill(0xff);
            self.write(lba)?;
        }
        Some(())
    }
}

fn shadows_name(entry: &[u8]) -> bool {
    // This name fits in a single VFAT slot, including its terminator.
    entry[0] == 0x41
        && [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28]
            .into_iter()
            .zip(b"OPENDAC.CFG\0")
            .all(|(offset, &byte)| {
                entry[offset + 1] == 0 && entry[offset].eq_ignore_ascii_case(&byte)
            })
}

fn fat_entry(cluster: u32) -> (u32, usize) {
    (RESERVED + cluster / 128, (cluster % 128 * 4) as usize)
}

fn data_lba(cluster: u32) -> u32 {
    DATA + cluster - ROOT
}

fn word(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([data[offset], data[offset + 1]])
}

fn dword(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
}

fn put32(data: &mut [u8], offset: usize, value: u32) {
    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn checksum(data: &Sector) -> u32 {
    data[..16].iter().fold(0x811c_9dc5, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    })
}

#[cfg(test)]
mod tests {
    extern crate std;
    use self::std::{collections::BTreeMap, vec::Vec};
    use super::*;

    #[derive(Clone)]
    struct Disk {
        sectors: BTreeMap<u32, Sector>,
        writes: Vec<u32>,
        fail_write: usize,
        fail_read: Option<u32>,
    }

    impl Disk {
        fn new() -> Self {
            let mut disk = Self {
                sectors: BTreeMap::new(),
                writes: Vec::new(),
                fail_write: usize::MAX,
                fail_read: None,
            };
            let boot = disk.at(0);
            boot[510..].copy_from_slice(&[0x55, 0xaa]);
            boot[11..17].copy_from_slice(&[0, 2, 1, 64, 1, 2]);
            put32(boot, 28, 64);
            put32(boot, 32, 511_936);
            put32(boot, 36, FAT_SIZE);
            put32(boot, 44, ROOT);
            boot[48] = 1;
            boot[50] = 6;
            boot[82..90].copy_from_slice(b"FAT32   ");
            for lba in [1, 7] {
                let info = disk.at(lba);
                put32(info, 0, 0x4161_5252);
                put32(info, 484, 0x6141_7272);
                put32(info, 488, END - 4);
                put32(info, 492, 3);
                put32(info, 508, 0xaa55_0000);
            }
            disk.set_link(1, MASK);
            disk.set_link(ROOT, MASK);
            let label = disk.at(DATA);
            label[..11].copy_from_slice(b"ECHO NANO  ");
            label[11] = 8;
            // The first free slot is the end marker. Stale bytes follow it.
            label[64..96].fill(0x5a);
            disk
        }

        fn at(&mut self, lba: u32) -> &mut Sector {
            self.sectors.entry(lba).or_insert([0; 512])
        }

        fn set_link(&mut self, cluster: u32, value: u32) {
            let (lba, offset) = fat_entry(cluster);
            put32(self.at(lba), offset, value);
            put32(self.at(lba + FAT_SIZE), offset, value);
        }

        fn rejected(&mut self) {
            self.writes.clear();
            assert_eq!(load(self), None);
            assert!(!save(self, *b"settings"));
            assert!(self.writes.is_empty());
        }
    }

    impl Storage for Disk {
        fn read_sector(&mut self, lba: u32, data: &mut Sector) -> bool {
            assert!(lba < USER_END - USER_START);
            if self.fail_read == Some(lba) {
                return false;
            }
            if let Some(sector) = self.sectors.get(&lba) {
                data.copy_from_slice(sector);
            } else {
                data.fill(0);
            }
            true
        }

        fn write_sector(&mut self, lba: u32, data: &Sector) -> bool {
            assert!(lba < USER_END - USER_START);
            if self.writes.len() == self.fail_write {
                return false;
            }
            self.writes.push(lba);
            self.at(lba).copy_from_slice(data);
            true
        }
    }

    #[test]
    fn creates_and_updates_with_minimal_writes() {
        let mut disk = Disk::new();
        disk.set_link(3, 0xa000_0000);
        let label = disk.sectors[&DATA];
        assert_eq!(load(&mut disk), None);
        assert!(disk.writes.is_empty());
        assert!(save(&mut disk, *b"settings"));
        assert_eq!(
            disk.writes,
            [1, 7, DATA + 1, RESERVED, RESERVED + FAT_SIZE, DATA]
        );
        assert_eq!(load(&mut disk), Some(*b"settings"));
        assert_eq!(&disk.at(DATA)[..32], &label[..32]);
        assert_eq!(disk.at(DATA)[64], 0);
        assert_eq!(disk.at(DATA)[65], 0x5a);
        for lba in [RESERVED, RESERVED + FAT_SIZE] {
            assert_eq!(dword(disk.at(lba), 12), 0xafff_ffff);
        }
        for lba in [1, 7] {
            assert_eq!(&disk.at(lba)[488..496], &[0xff; 8]);
        }
        disk.writes.clear();
        assert!(save(&mut disk, *b"settings"));
        assert!(disk.writes.is_empty());
        assert!(save(&mut disk, *b"updated!"));
        assert_eq!(disk.writes, [DATA + 1]);
        assert_eq!(load(&mut disk), Some(*b"updated!"));
    }

    #[test]
    fn failed_create_never_publishes_a_partial_record() {
        for n in 0..6 {
            let mut disk = Disk::new();
            disk.fail_write = n;
            assert!(!save(&mut disk, *b"settings"));
            assert_eq!(disk.writes.len(), n);
            assert_eq!(load(&mut disk), None);
            assert_eq!(disk.at(DATA)[32], 0);
        }
    }

    #[test]
    fn rejects_foreign_or_damaged_records_and_geometry() {
        let mut valid = Disk::new();
        assert!(save(&mut valid, *b"settings"));
        for (lba, offset) in [
            (0, 13),
            (0, 40),
            (0, 48),
            (0, 510),
            (RESERVED, 6),
            (DATA, 43),
            (DATA, 58),
            (DATA, 60),
            (DATA + 1, 7),
            (DATA + 1, 10),
            (DATA + 1, 18),
            (RESERVED + FAT_SIZE, 12),
        ] {
            let mut bad = valid.clone();
            bad.at(lba)[offset] ^= 0x40;
            bad.rejected();
        }
        let mut foreign = Disk::new();
        foreign.at(DATA)[32..43].copy_from_slice(NAME);
        foreign.rejected();

        let mut shadow = Disk::new();
        let lfn = &mut shadow.at(DATA)[32..64];
        lfn[0] = 0x41;
        lfn[11] = 0x0f;
        for (i, &byte) in [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24]
            .into_iter()
            .zip(b"OpenDAC.cfg")
        {
            lfn[i] = byte;
        }
        shadow.rejected();

        let mut duplicate = valid.clone();
        duplicate.at(DATA).copy_within(32..64, 64);
        duplicate.rejected();

        let mut alias = valid.clone();
        alias.at(DATA).copy_within(32..64, 64);
        alias.at(DATA)[64..75].copy_from_slice(b"FOREIGN BIN");
        alias.at(DATA)[96] = 0;
        alias.rejected();
    }

    #[test]
    fn follows_root_links_and_rejects_shared_tail_or_cycle() {
        let mut disk = Disk::new();
        disk.at(DATA).fill(0xe5);
        disk.set_link(ROOT, 129);
        disk.set_link(129, EOC);
        let mut cyclic = disk.clone();
        cyclic.set_link(129, ROOT);
        cyclic.rejected();

        assert!(save(&mut disk, *b"settings"));
        assert_eq!(load(&mut disk), Some(*b"settings"));
        disk.set_link(ROOT, 3);
        disk.rejected();
    }

    #[test]
    fn failed_reads_and_free_cluster_disagreement_stop_before_writes() {
        let mut disk = Disk::new();
        disk.fail_read = Some(DATA);
        disk.rejected();
        disk.fail_read = None;
        put32(disk.at(RESERVED + FAT_SIZE), 12, EOC);
        disk.rejected();

        let mut dangling = Disk::new();
        let entry = &mut dangling.at(DATA)[32..64];
        entry[..11].copy_from_slice(b"FOREIGN BIN");
        entry[26] = 3;
        dangling.rejected();
    }

    #[test]
    fn stock_unclean_volume_requires_empty_mirrored_page_and_blank_data() {
        let mut disk = Disk::new();
        let flags = MASK ^ (1 << 27);
        put32(disk.at(RESERVED), 4, flags);
        disk.rejected();
        disk.set_link(1, flags);
        let tail = (FAT_SIZE - 1) * 128;
        disk.at(data_lba(tail))[1] = 1;
        assert!(save(&mut disk, *b"settings"));
        assert_eq!(load(&mut disk), Some(*b"settings"));
        assert_eq!(disk.at(data_lba(tail))[1], 1);
        assert_eq!(dword(disk.at(RESERVED), 4), flags);
        disk.set_link(1, MASK ^ (1 << 26));
        disk.rejected();
    }

    #[test]
    fn allocation_reaches_beyond_the_first_four_mib() {
        let mut disk = Disk::new();
        for page in 0..64 {
            for copy in [RESERVED, RESERVED + FAT_SIZE] {
                disk.at(copy + page)[if page == 0 { 12 } else { 0 }..].fill(0xff);
            }
        }
        assert!(save(&mut disk, *b"settings"));
        assert_eq!(load(&mut disk), Some(*b"settings"));
    }

    #[test]
    fn failed_update_preserves_the_old_record_if_the_write_did_not_land() {
        let mut disk = Disk::new();
        assert!(save(&mut disk, *b"settings"));
        disk.fail_write = disk.writes.len();
        assert!(!save(&mut disk, *b"updated!"));
        assert_eq!(load(&mut disk), Some(*b"settings"));
    }

    #[test]
    #[ignore = "requires OPENDAC_USER_IMAGE, an offline backup starting at the MBR"]
    fn user_backup_settings_overlay() {
        use std::{
            fs::File,
            io::{Read, Seek, SeekFrom},
        };
        struct Overlay(File, BTreeMap<u32, Sector>);
        impl Storage for Overlay {
            fn read_sector(&mut self, lba: u32, data: &mut Sector) -> bool {
                assert!(lba < USER_END - USER_START);
                if let Some(bytes) = self.1.get(&lba) {
                    *data = *bytes;
                } else {
                    self.0
                        .seek(SeekFrom::Start(u64::from(lba + 64) * 512))
                        .unwrap();
                    self.0.read_exact(data).unwrap();
                }
                true
            }
            fn write_sector(&mut self, lba: u32, data: &Sector) -> bool {
                assert!(lba < USER_END - USER_START);
                self.1.insert(lba, *data);
                true
            }
        }
        let image = File::open(std::env::var_os("OPENDAC_USER_IMAGE").unwrap()).unwrap();
        let mut disk = Overlay(image, BTreeMap::new());
        for mode in 0..3 {
            let bytes = [1, 20, 3, 0, 3, 0, mode, 15];
            assert!(save(&mut disk, bytes));
            assert_eq!(load(&mut disk), Some(bytes));
        }
    }
}
