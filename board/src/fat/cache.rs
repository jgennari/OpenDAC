//! Bounded allocation for the removable-card index.
use super::*;

const NAME: &[u8; 11] = b"OPENDAC IDX";
const MAGIC: &[u8; 8] = b"ODIDX011";
const MASK: u32 = 0x0fff_ffff;
const SECTORS: u32 = 256;
const SIZE: u32 = SECTORS * 512;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CacheFile {
    pub lba: u64,
}

fn put32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

struct Fats {
    count: u8,
    stride: u64,
}

impl<D: BlockDevice> OwnedFat32<D> {
    fn cache_flush(&mut self, lba: u64) -> Option<()> {
        self.cached = None;
        self.disk.check_media().ok()?;
        self.disk.cache_write(lba, &self.sector).then_some(())
    }

    fn root_link(&mut self, cluster: u32, fats: &Fats) -> Option<Option<u32>> {
        let lba = self.fat_lba(cluster).ok()?;
        let offset = (cluster % 128 * 4) as usize;
        let value = dword(self.load_sector(lba).ok()?, offset) & MASK;
        if fats.count == 2
            && dword(self.load_sector(lba + fats.stride).ok()?, offset) & MASK != value
        {
            return None;
        }
        self.decode_link(value).ok()
    }

    /// Locate the signed, contiguous root file, optionally creating it on SD.
    pub fn cache_file(&mut self, create: bool) -> Option<CacheFile> {
        self.disk.cache_id()?;
        self.cached = None;
        let layout = Self::read_layout(&mut self.disk, &mut self.sector).ok()?;
        if layout.data != self.layout.data
            || layout.fat != self.layout.fat
            || layout.clusters != self.layout.clusters
            || layout.root != self.layout.root
            || layout.sectors_per_cluster != self.layout.sectors_per_cluster
            || word(&self.sector, 40) != 0
        {
            return None;
        }
        let fats = Fats {
            count: self.sector[16],
            stride: u64::from(dword(&self.sector, 36)),
        };
        let reserved = word(&self.sector, 14);
        // Only update a conventional primary FSInfo distinct from the backup BPB.
        let info = (word(&self.sector, 48) == 1 && reserved > 1 && word(&self.sector, 50) != 1)
            .then_some(layout.fat - u64::from(reserved) + 1);
        for copy in 0..fats.count {
            let header = self
                .load_sector(layout.fat + u64::from(copy) * fats.stride)
                .ok()?;
            if dword(header, 4) & MASK != MASK {
                return None;
            }
        }
        let count = SECTORS / layout.sectors_per_cluster;
        let mut cluster = layout.root;
        let mut vacant = None;
        let mut existing = None;
        let mut ended = false;
        let mut lfn = false;
        let mut budget = 128u32;
        loop {
            budget = budget.checked_sub(layout.sectors_per_cluster)?;
            if !ended {
                for s in 0..layout.sectors_per_cluster {
                    let lba = layout.lba::<()>(cluster, s).ok()?;
                    let data = self.load_sector(lba).ok()?;
                    for (i, slot) in data.chunks_exact(32).enumerate() {
                        if slot[0] == 0 {
                            // Keep an end marker in the same sector when appending.
                            if !lfn && i < 15 {
                                vacant.get_or_insert((lba, i, true));
                            }
                            ended = true;
                            break;
                        }
                        if slot[0] == 0xe5 {
                            if !lfn {
                                vacant.get_or_insert((lba, i, false));
                            }
                        } else if slot[11] == 0x0f {
                            // A VFAT long name can shadow the desired short alias.
                            if slot[0] == 0x41
                                && [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24]
                                    .iter()
                                    .zip(b"OPENDAC.IDX\0")
                                    .all(|(&p, &c)| {
                                        let v = word(slot, p);
                                        v <= 127 && (v as u8).eq_ignore_ascii_case(&c)
                                    })
                            {
                                return None;
                            }
                        } else if slot[..11].eq_ignore_ascii_case(NAME) {
                            if existing.is_some()
                                || lfn
                                || slot[11] & !0x26 != 0
                                || dword(slot, 28) != SIZE
                            {
                                return None;
                            }
                            existing =
                                Some(u32::from(word(slot, 20)) << 16 | u32::from(word(slot, 26)));
                        }
                        lfn = slot[0] != 0xe5 && slot[11] == 0x0f;
                    }
                    if ended {
                        break;
                    }
                }
            }
            match self.root_link(cluster, &fats)? {
                Some(next) => cluster = next,
                None => break,
            }
        }
        let first = if let Some(first) = existing {
            first
        } else {
            if !create || !self.disk.cache_writable() {
                return None;
            }
            vacant?;
            let mut run = 0;

            let mut start = 2;
            if let Some(info) = info {
                let b = self.load_sector(info).ok()?;
                if valid_info(b) {
                    let hint = dword(b, 492);
                    if (2..=layout.clusters + 2 - count).contains(&hint) {
                        start = hint;
                    }
                }
            }
            let limit = (start + 8192).min(layout.clusters + 2);
            let mut n = start;
            'search: loop {
                if n == limit {
                    return None;
                }
                let sector = self.fat_lba(n).ok()?;
                let data = self.load_sector(sector).ok()?;
                for offset in (n % 128 * 4..512).step_by(4) {
                    if dword(data, offset as usize) & MASK == 0 {
                        run += 1;
                        if run == count {
                            break 'search n + 1 - count;
                        }
                    } else {
                        run = 0;
                    }
                    n += 1;
                    if n == limit {
                        return None;
                    }
                }
            }
        };
        layout.check::<()>(first).ok()?;
        let end = first.checked_add(count)?;
        // Chains that intersect share their tail, including the root's last cluster.
        if (first..end).contains(&cluster) {
            return None;
        }
        layout.check::<()>(end - 1).ok()?;
        let lba = layout.lba::<()>(first, 0).ok()?;
        // Preflight every affected link in every copy before any mutation.
        for pass in 0..=u8::from(existing.is_none()) {
            for copy in 0..fats.count {
                let mut n = first;
                while n < end {
                    let sector = self.fat_lba(n).ok()? + u64::from(copy) * fats.stride;
                    self.load_sector(sector).ok()?;
                    loop {
                        let offset = (n % 128 * 4) as usize;
                        let old = dword(&self.sector, offset);
                        let value = old & MASK;
                        let next = if n + 1 == end { MASK } else { n + 1 };
                        if existing.is_none() {
                            if value != 0 {
                                return None;
                            }
                            if pass == 1 {
                                put32(&mut self.sector, offset, (old & !MASK) | next);
                            }
                        } else if !(value == next || (n + 1 == end && value >= MASK - 7)) {
                            return None;
                        }
                        n += 1;
                        if n == end || n % 128 == 0 {
                            break;
                        }
                    }
                    if pass == 1 {
                        self.cache_flush(sector)?;
                    }
                }
            }
        }
        if existing.is_some() {
            return (self.load_sector(lba).ok()?[..8] == *MAGIC).then_some(CacheFile { lba });
        }
        self.sector.fill(0);
        // Avoid exposing stale data from formerly allocated files through
        // the unused tail of the new fixed-size extent.
        for i in 1..SECTORS {
            self.cache_flush(lba + u64::from(i))?;
        }
        self.sector[..8].copy_from_slice(MAGIC);
        self.cache_flush(lba)?;
        let (sector, i, append) = vacant?;
        self.load_sector(sector).ok()?;
        let off = i * 32;
        if self.sector[off] != if append { 0 } else { 0xe5 } {
            return None;
        }
        if append {
            self.sector[off + 32] = 0;
        }
        let slot = &mut self.sector[off..off + 32];
        slot.fill(0);
        slot[..11].copy_from_slice(NAME);
        slot[11] = 0x22;
        slot[20..22].copy_from_slice(&((first >> 16) as u16).to_le_bytes());
        slot[26..28].copy_from_slice(&(first as u16).to_le_bytes());
        put32(slot, 28, SIZE);
        self.cache_flush(sector)?;
        if let Some(info) = info
            && self.load_sector(info).is_ok()
            && valid_info(&self.sector)
        {
            put32(&mut self.sector, 488, u32::MAX);
            put32(
                &mut self.sector,
                492,
                if end <= layout.clusters + 1 { end } else { 2 },
            );
            self.cache_flush(info);
        }
        Some(CacheFile { lba })
    }
}

fn valid_info(b: &Sector) -> bool {
    dword(b, 0) == 0x41615252 && dword(b, 484) == 0x61417272 && dword(b, 508) == 0xaa550000
}
