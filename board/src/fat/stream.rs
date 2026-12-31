//! Detached, bounded file access for the browser scheduler.

use super::{BlockDevice, Entry, Error, OwnedFat32, ReadAt};
#[cfg(feature = "player")]
use super::{Sector, dword, read};

/// Mount-local FAT sectors for forward audio reads. The data sector and
/// Floyd's two FAT positions can stay cached independently.
#[cfg(feature = "player")]
#[repr(C)]
pub struct FatLinkCache {
    keys: [u64; 2],
    sectors: [Sector; 2],
    replace: usize,
}

#[cfg(feature = "player")]
impl FatLinkCache {
    pub fn clear(&mut self) {
        self.keys = [0; 2];
        self.replace = 0;
    }

    fn next<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        cluster: u32,
    ) -> Result<Option<u32>, Error<D::Error>> {
        let lba = volume.fat_lba(cluster)?;
        // A FAT LBA comes from a 32-bit partition offset plus a 32-bit
        // volume offset. Zero is reserved for cache entries without data.
        let key = lba + 1;
        let slot = if let Some(i) = self.keys.iter().position(|&cached| cached == key) {
            i
        } else {
            let i = self.replace;
            self.keys[i] = 0;
            read(&mut volume.disk, lba, &mut self.sectors[i])?;
            self.keys[i] = key;
            self.replace ^= 1;
            i
        };
        volume.decode_link(dword(&self.sectors[slot], (cluster % 128) as usize * 4))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileStep {
    /// Advanced chain traversal. Poll again with the same offset.
    Pending,
    /// Copied a prefix within one sector. Zero indicates EOF or an empty buffer.
    Read(usize),
}

/// A file position tied to the mount that supplied its entry.
pub struct FileCursor {
    first: u32,
    size: u32,
    expected: u32,
    cluster: u32,
    ordinal: u32,
    // The hare runs twice as far as the read position until it proves the
    // full chain. Floyd detects any cycle before a repeated cluster is read.
    hare: Option<u32>,
    hare_ordinal: u32,
}

impl FileCursor {
    pub fn byte_len(&self) -> u64 {
        u64::from(self.size)
    }
}

pub type BoundFile<'v, 'a, 'c, D> = OwnedBoundFile<'v, 'c, &'a mut D>;

/// Temporary synchronous ReadAt adapter. Each call can walk multiple links
/// to reach its offset. Use poll_file for a strict sector budget.
pub struct OwnedBoundFile<'v, 'c, D> {
    volume: &'v mut OwnedFat32<D>,
    cursor: &'c mut FileCursor,
}

impl<D: BlockDevice> OwnedFat32<D> {
    /// Prepare a selected file without lookup or an exhaustive chain walk.
    pub fn file_cursor(&self, entry: Entry) -> Result<FileCursor, Error<D::Error>> {
        if entry.is_dir() {
            return Err(Error::IsDirectory);
        }
        let expected = entry.size.div_ceil(self.layout.sectors_per_cluster * 512);
        if expected == 0 {
            if entry.first != 0 {
                return Err(Error::ChainLength);
            }
        } else {
            if expected > self.layout.clusters {
                return Err(Error::ChainLength);
            }
            self.layout.check(entry.first)?;
        }
        Ok(FileCursor {
            first: entry.first,
            size: entry.size,
            expected,
            cluster: entry.first,
            ordinal: 0,
            hare: (expected != 0).then_some(entry.first),
            hare_ordinal: 0,
        })
    }

    pub fn bind_file<'v, 'c>(
        &'v mut self,
        cursor: &'c mut FileCursor,
    ) -> OwnedBoundFile<'v, 'c, D> {
        OwnedBoundFile {
            volume: self,
            cursor,
        }
    }

    /// Read within one sector or advance one FAT link. A failed transfer
    /// leaves that link or sector available to retry on the same medium.
    pub fn poll_file(
        &mut self,
        cursor: &mut FileCursor,
        offset: u64,
        dst: &mut [u8],
    ) -> Result<FileStep, Error<D::Error>> {
        self.poll_file_using(
            cursor,
            offset,
            dst,
            #[cfg(feature = "player")]
            None,
            #[cfg(feature = "player")]
            false,
        )
    }

    #[cfg(feature = "player")]
    pub fn poll_file_cached(
        &mut self,
        cursor: &mut FileCursor,
        offset: u64,
        dst: &mut [u8],
        cache: &mut FatLinkCache,
    ) -> Result<FileStep, Error<D::Error>> {
        self.poll_file_using(cursor, offset, dst, Some(cache), true)
    }

    /// Read a tag sector into caller storage without evicting the shared
    /// sector cache. The indexer alternates between FAT, directory and tags.
    #[cfg(feature = "player")]
    pub(crate) fn poll_tag_sector(
        &mut self,
        cursor: &mut FileCursor,
        offset: u64,
        dst: &mut [u8; 512],
    ) -> Result<FileStep, Error<D::Error>> {
        self.poll_file_using(cursor, offset, dst, None, true)
    }

    // Keep one copy of the cursor state machine in the player image.
    #[cfg_attr(feature = "player", inline(never))]
    fn poll_file_using(
        &mut self,
        cursor: &mut FileCursor,
        offset: u64,
        dst: &mut [u8],
        #[cfg(feature = "player")] mut links: Option<&mut FatLinkCache>,
        #[cfg(feature = "player")] direct_sector: bool,
    ) -> Result<FileStep, Error<D::Error>> {
        #[cfg(not(feature = "player"))]
        let next_link = Self::next;
        #[cfg(feature = "player")]
        let mut next_link = |volume: &mut Self, cluster| {
            if let Some(cache) = links.as_deref_mut() {
                return cache.next(volume, cluster);
            }
            volume.next(cluster)
        };

        self.check_media()?;
        if dst.is_empty() || offset >= cursor.byte_len() {
            return Ok(FileStep::Read(0));
        }
        let spc = self.layout.sectors_per_cluster;
        let sector = offset as u32 / 512;
        let target = sector / spc;
        if target < cursor.ordinal {
            cursor.cluster = cursor.first;
            cursor.ordinal = 0;
            if cursor.hare.is_some() {
                cursor.hare = Some(cursor.first);
                cursor.hare_ordinal = 0;
            }
        }

        let advance = cursor.ordinal < target;
        let required = if advance { 2 * (cursor.ordinal + 1) } else { 1 };
        if let Some(hare) = cursor.hare
            && cursor.hare_ordinal < required
        {
            let next = next_link(self, hare)?;
            let ordinal = cursor.hare_ordinal + 1;
            if next.is_none() != (ordinal == cursor.expected) {
                return Err(Error::ChainLength);
            }
            cursor.hare = next;
            cursor.hare_ordinal = ordinal;
            return Ok(FileStep::Pending);
        }
        if advance {
            let next = next_link(self, cursor.cluster)?.ok_or(Error::ChainLength)?;
            if cursor.hare == Some(next) {
                return Err(Error::Cycle);
            }
            cursor.cluster = next;
            cursor.ordinal += 1;
            return Ok(FileStep::Pending);
        }

        let lba = self.layout.lba(cursor.cluster, sector % spc)?;
        #[cfg(feature = "player")]
        if direct_sector
            && offset.is_multiple_of(512)
            && self.cached != Some(lba)
            && let Ok(sector) = <&mut [u8; 512]>::try_from(&mut *dst)
        {
            read(&mut self.disk, lba, sector)?;
            return Ok(FileStep::Read(
                (cursor.byte_len() - offset).min(512) as usize
            ));
        }
        let data = self.load_sector(lba)?;
        let start = offset as usize % 512;
        let count = dst
            .len()
            .min(512 - start)
            .min((cursor.byte_len() - offset) as usize);
        dst[..count].copy_from_slice(&data[start..start + count]);
        Ok(FileStep::Read(count))
    }
}

impl<D: BlockDevice> ReadAt for OwnedBoundFile<'_, '_, D> {
    type Error = Error<D::Error>;

    fn byte_len(&self) -> u64 {
        self.cursor.byte_len()
    }

    fn read_at(&mut self, offset: u64, dst: &mut [u8]) -> Result<usize, Self::Error> {
        loop {
            if let FileStep::Read(n) = self.volume.poll_file(self.cursor, offset, dst)? {
                return Ok(n);
            }
        }
    }
}
