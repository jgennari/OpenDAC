//! FAT32 with opt-in SD catalog storage on 512-byte media. See docs/firmware/fat.md for the supported subset.

use crate::wav::ReadAt;
use core::fmt;

#[cfg(feature = "player")]
mod cache;
#[cfg(feature = "player")]
pub use cache::CacheFile;
mod long_name;
pub mod peq;
mod stream;

#[cfg(feature = "player")]
pub use stream::FatLinkCache;
pub use stream::{BoundFile, FileCursor, FileStep, OwnedBoundFile};

/// A stable view of one medium. Report removal or replacement as
/// an error, even when the replacement card has the same capacity.
pub trait BlockDevice {
    type Error;
    /// Only the removable, idle SD transport opts in to catalog persistence.
    fn cache_id(&self) -> Option<[u32; 4]> {
        None
    }
    fn cache_writable(&self) -> bool {
        self.cache_id().is_some()
    }
    fn cache_write(&mut self, _lba: u64, _data: &[u8; 512]) -> bool {
        false
    }
    fn sectors(&self) -> u64;
    /// Check for media change before serving cached bytes. Fixed media can
    /// use the default. Removable devices should check their change latch.
    fn check_media(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
    fn read_sector(&mut self, lba: u64, out: &mut [u8; 512]) -> Result<(), Self::Error>;
}

impl<D: BlockDevice + ?Sized> BlockDevice for &mut D {
    type Error = D::Error;
    fn cache_id(&self) -> Option<[u32; 4]> {
        (**self).cache_id()
    }
    fn cache_writable(&self) -> bool {
        (**self).cache_writable()
    }
    fn cache_write(&mut self, lba: u64, data: &[u8; 512]) -> bool {
        (**self).cache_write(lba, data)
    }

    fn sectors(&self) -> u64 {
        (**self).sectors()
    }

    fn check_media(&mut self) -> Result<(), Self::Error> {
        (**self).check_media()
    }

    fn read_sector(&mut self, lba: u64, out: &mut [u8; 512]) -> Result<(), Self::Error> {
        (**self).read_sector(lba, out)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    Device(E),
    InvalidPartition,
    InvalidBootSector,
    OutOfBounds,
    InvalidCluster,
    Cycle,
    ChainLength,
    DirectoryTooLarge,
    InvalidName,
    NotFound,
    NotDirectory,
    IsDirectory,
}

type Sector = [u8; 512];
const MAX_DIRECTORY_SLOTS: u32 = 65536;
const DISPLAY_NAME_BYTES: usize = 96;
const LAST_DATA: u32 = 0x0fff_ffef;

fn word(bytes: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([bytes[i], bytes[i + 1]])
}

fn dword(bytes: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]])
}

fn read<D: BlockDevice>(disk: &mut D, lba: u64, buf: &mut Sector) -> Result<(), Error<D::Error>> {
    if lba >= disk.sectors() {
        return Err(Error::OutOfBounds);
    }
    disk.read_sector(lba, buf).map_err(Error::Device)
}

struct Layout {
    fat: u64,
    data: u64,
    sectors_per_cluster: u32,
    clusters: u32,
    root: u32,
    serial: u32,
}

impl Layout {
    // All on-disk sector offsets and lengths are at most 32 bits. Widen
    // before arithmetic, including partition end and the size of both FATs.
    fn parse<E>(b: &Sector, start: u64, capacity: u64) -> Result<Self, Error<E>> {
        let spc = u32::from(b[13]);
        let reserved = u64::from(word(b, 14));
        let copies = u64::from(b[16]);
        let total = u64::from(dword(b, 32));
        let fat_size = u64::from(dword(b, 36));
        let flags = word(b, 40);
        let active = if flags & 0x80 == 0 {
            0
        } else {
            u64::from(flags & 15)
        };
        if word(b, 510) != 0xaa55
            || word(b, 11) != 512
            || !spc.is_power_of_two()
            || reserved == 0
            || !(1..=2).contains(&copies)
            || active >= copies
            || word(b, 17) != 0 // FAT12/16 root entry count
            || word(b, 19) != 0 // 16-bit total sectors
            || word(b, 22) != 0 // FAT12/16 FAT size
            // Only version 0 of FAT32 is supported.
            || word(b, 42) != 0
        {
            return Err(Error::InvalidBootSector);
        }
        let overhead = reserved + copies * fat_size;
        if total > capacity || overhead >= total {
            return Err(Error::OutOfBounds);
        }
        let clusters = ((total - overhead) / u64::from(spc)) as u32;
        // The first two FAT entries are reserved. Never let a data cluster
        // number collide with reserved, bad or end-of-chain values.
        if !(65525..LAST_DATA).contains(&clusters) || fat_size * 128 < u64::from(clusters) + 2 {
            return Err(Error::InvalidBootSector);
        }
        let layout = Self {
            fat: start + reserved + active * fat_size,
            data: start + overhead,
            sectors_per_cluster: spc,
            clusters,
            root: dword(b, 44),
            serial: dword(b, 67),
        };
        layout.check(layout.root)?;
        Ok(layout)
    }

    fn check<E>(&self, cluster: u32) -> Result<(), Error<E>> {
        if !(2..=self.clusters + 1).contains(&cluster) {
            return Err(Error::InvalidCluster);
        }
        Ok(())
    }

    fn lba<E>(&self, cluster: u32, sector: u32) -> Result<u64, Error<E>> {
        self.check(cluster)?;
        if sector >= self.sectors_per_cluster {
            return Err(Error::OutOfBounds);
        }
        // Only complete clusters counted by parse() are addressable.
        Ok(self.data
            + u64::from(cluster - 2) * u64::from(self.sectors_per_cluster)
            + u64::from(sector))
    }
}

/// Compatibility name for a FAT32 volume mounted over a borrowed device.
pub type Fat32<'a, D> = OwnedFat32<&'a mut D>;

/// A mounted volume holding its device and one cached sector.
pub struct OwnedFat32<D> {
    disk: D,
    layout: Layout,
    cached: Option<u64>,
    sector: Sector,
}

impl<D: BlockDevice> OwnedFat32<D> {
    #[cfg(feature = "player")]
    pub(crate) fn cache_identity(&mut self) -> Option<[u32; 5]> {
        let [a, b, c, d] = self.disk.cache_id()?;
        self.cached = None;
        Self::read_layout(&mut self.disk, &mut self.sector).ok()?;
        Some([a, b, c, d, dword(&self.sector, 67)])
    }

    #[cfg(feature = "player")]
    pub(crate) fn cache_disk(&mut self) -> &mut D {
        self.cached = None;
        &mut self.disk
    }

    /// Drop a stale sector after an exclusive settings transaction.
    pub fn invalidate_cache(&mut self) {
        self.cached = None;
    }

    /// Only valid immediately after poll_dir emits an entry.
    #[cfg(feature = "player")]
    pub(crate) fn modified(&self, cursor: &DirectoryCursor) -> u32 {
        dword(&self.sector, (cursor.slots.index + 480) % 512 + 22)
    }

    /// Use a sector-zero BPB or the first primary FAT32 partition (0B/0C).
    pub fn mount(mut disk: D) -> Result<Self, Error<D::Error>> {
        let mut b = [0; 512];
        let layout = Self::read_layout(&mut disk, &mut b)?;
        Ok(Self {
            disk,
            layout,
            cached: None,
            sector: b,
        })
    }

    /// Mount directly into application storage without moving a sector-sized result.
    pub fn mount_into(mut disk: D, slot: &mut Option<Self>) -> Result<(), (Error<D::Error>, D)> {
        let mut sector = [0; 512];
        let layout = match Self::read_layout(&mut disk, &mut sector) {
            Ok(l) => l,
            Err(e) => return Err((e, disk)),
        };
        *slot = Some(Self {
            disk,
            layout,
            cached: None,
            sector,
        });
        Ok(())
    }

    /// Recover the block device when a mount attempt fails.
    pub fn try_mount(mut disk: D) -> Result<Self, (Error<D::Error>, D)> {
        let mut b = [0; 512];
        let layout = match Self::read_layout(&mut disk, &mut b) {
            Ok(layout) => layout,
            Err(error) => return Err((error, disk)),
        };
        Ok(Self {
            disk,
            layout,
            cached: None,
            sector: b,
        })
    }

    /// Inspect read-only transport counters without releasing the cached volume.
    pub fn device(&self) -> &D {
        &self.disk
    }

    /// Unmount and return the block device. Discard all entries and cursors.
    pub fn into_device(self) -> D {
        self.disk
    }

    fn read_layout(disk: &mut D, b: &mut Sector) -> Result<Layout, Error<D::Error>> {
        disk.check_media().map_err(Error::Device)?;
        read(disk, 0, b)?;
        if word(b, 510) != 0xaa55 {
            return Err(Error::InvalidBootSector);
        }
        let candidate = Layout::parse(b, 0, disk.sectors());
        if let Some(p) = b[446..510].chunks_exact(16).find(|p| {
            // Boot code on a superfloppy can contain a partition type
            // byte by accident. Only a plausible partition is ambiguous.
            matches!(p[4], 0x0b | 0x0c)
                && (candidate.is_err()
                    || (matches!(p[0], 0 | 0x80) && dword(p, 8) != 0 && dword(p, 12) != 0))
        }) {
            let start = u64::from(dword(p, 8));
            let len = u64::from(dword(p, 12));
            // Refuse ambiguous media instead of bypassing a partition bound.
            if candidate.is_ok() || !matches!(p[0], 0 | 0x80) || start == 0 || len == 0 {
                return Err(Error::InvalidPartition);
            }
            if start + len > disk.sectors() {
                return Err(Error::OutOfBounds);
            }
            read(disk, start, b)?;
            Layout::parse(b, start, len)
        } else {
            candidate
        }
    }

    /// Check the device even when the application only presents cached pages.
    pub fn check_media(&mut self) -> Result<(), Error<D::Error>> {
        self.disk.check_media().map_err(|error| {
            self.cached = None;
            Error::Device(error)
        })
    }

    // Borrow the sector until the caller has consumed the requested bytes.
    fn load_sector(&mut self, lba: u64) -> Result<&Sector, Error<D::Error>> {
        if self.cached == Some(lba) {
            self.check_media()?;
        } else {
            // A failed transfer can overwrite any part of the old cache.
            self.cached = None;
            read(&mut self.disk, lba, &mut self.sector)?;
            self.cached = Some(lba);
        }
        Ok(&self.sector)
    }

    fn next(&mut self, cluster: u32) -> Result<Option<u32>, Error<D::Error>> {
        let lba = self.fat_lba(cluster)?;
        let value = dword(self.load_sector(lba)?, (cluster % 128) as usize * 4);
        self.decode_link(value)
    }

    fn fat_lba(&self, cluster: u32) -> Result<u64, Error<D::Error>> {
        self.layout.check(cluster)?;
        Ok(self.layout.fat + u64::from(cluster / 128))
    }

    fn decode_link(&self, value: u32) -> Result<Option<u32>, Error<D::Error>> {
        let value = value & 0x0fff_ffff;
        if value >= 0x0fff_fff8 {
            return Ok(None);
        }
        self.layout.check(value)?;
        Ok(Some(value))
    }

    // Brent's cycle check needs one saved cluster and one FAT lookup per
    // link. Also bound work by the object size, even for acyclic garbage.
    fn validate(&mut self, first: u32, expected: Option<u32>) -> Result<u32, Error<D::Error>> {
        let limit =
            expected.unwrap_or(MAX_DIRECTORY_SLOTS / (16 * self.layout.sectors_per_cluster));
        if limit > self.layout.clusters {
            return Err(Error::ChainLength);
        }
        let mut current = first;
        let mut anchor = first;
        for count in 1..=limit {
            if count.is_power_of_two() {
                anchor = current;
            }
            let Some(next) = self.next(current)? else {
                return if expected.is_some_and(|n| n != count) {
                    Err(Error::ChainLength)
                } else {
                    Ok(count)
                };
            };
            if next == anchor || next == first {
                return Err(Error::Cycle);
            }
            current = next;
        }
        Err(if expected.is_some() {
            Error::ChainLength
        } else {
            Error::DirectoryTooLarge
        })
    }

    fn directory(&mut self, cluster: u32) -> Result<OwnedDirectory<'_, D>, Error<D::Error>> {
        self.validate(cluster, None)?;
        Ok(OwnedDirectory {
            volume: self,
            cursor: DirectoryCursor::new(cluster, false),
        })
    }

    /// Read the reserved second entry of a FAT32 subdirectory.
    /// The listing cursor continues to hide both dot entries.
    pub(crate) fn parent_cluster(&mut self, child: u32) -> Result<Option<u32>, Error<D::Error>> {
        self.check_media()?;
        let lba = self.layout.lba(child, 0)?;
        let slot = &self.load_sector(lba)?[32..64];
        if &slot[..11] != b"..         " || slot[11] & 0xd8 != 0x10 {
            return Err(Error::NotDirectory);
        }
        let parent = (u32::from(word(slot, 20) & 0x0fff) << 16) | u32::from(word(slot, 26));
        if parent == 0 || parent == self.layout.root {
            return Ok(None);
        }
        if parent == child {
            return Err(Error::Cycle);
        }
        self.layout.check(parent)?;
        Ok(Some(parent))
    }

    /// Start listing the root without reading or validating its FAT chain.
    pub fn root_cursor(&self) -> DirectoryCursor {
        DirectoryCursor::new(self.layout.root, true)
    }

    /// Start listing a directory selected from this mount, without reading its chain.
    pub fn directory_cursor(&self, entry: Entry) -> Result<DirectoryCursor, Error<D::Error>> {
        if !entry.is_dir() {
            return Err(Error::NotDirectory);
        }
        self.layout.check(entry.first)?;
        Ok(DirectoryCursor::new(entry.first, true))
    }

    /// Initialize the large long-name cursor directly in caller-owned storage.
    pub(crate) fn begin_directory(
        &self,
        dst: &mut Option<DirectoryCursor>,
        entry: Option<Entry>,
    ) -> Result<(), Error<D::Error>> {
        let first = if let Some(e) = entry {
            if !e.is_dir() {
                return Err(Error::NotDirectory);
            }
            self.layout.check(e.first)?;
            e.first
        } else {
            self.layout.root
        };
        *dst = Some(DirectoryCursor::new(first, true));
        Ok(())
    }

    /// Process up to one sector of directory slots or one FAT link.
    pub fn poll_dir(
        &mut self,
        cursor: &mut DirectoryCursor,
    ) -> Result<DirectoryStep, Error<D::Error>> {
        cursor.names.len = 0;
        self.poll_slots(&mut cursor.slots, Some(&mut cursor.names))
    }

    fn poll_slots(
        &mut self,
        cursor: &mut DirectorySlots,
        mut names: Option<&mut DirectoryNames>,
    ) -> Result<DirectoryStep, Error<D::Error>> {
        self.check_media()?;
        if cursor.done {
            return Ok(DirectoryStep::End);
        }
        if cursor.sector == self.layout.sectors_per_cluster {
            // An eager compatibility iterator has already validated its
            // chain. For detached cursors, move the hare two links for each
            // cluster advance so no repeated cluster can publish entries.
            if let Some(hare) = cursor.hare
                && cursor.hare_links < 2
            {
                cursor.hare = match self.next(hare) {
                    Err(error @ Error::Device(_)) => return Err(error),
                    // The primary cursor checks every link it actually
                    // follows. A bad link ahead might be beyond an end slot.
                    Err(_) => None,
                    Ok(next) => next,
                };
                cursor.hare_links += 1;
                return Ok(DirectoryStep::Pending);
            }
            let Some(next) = self.next(cursor.cluster)? else {
                cursor.done = true;
                return Ok(DirectoryStep::End);
            };
            if cursor.hare == Some(next) {
                return Err(Error::Cycle);
            }
            if cursor.slots_seen == MAX_DIRECTORY_SLOTS {
                return Err(Error::DirectoryTooLarge);
            }
            cursor.hare_links = 0;
            cursor.cluster = next;
            cursor.sector = 0;
            return Ok(DirectoryStep::Pending);
        }
        let lba = self.layout.lba(cursor.cluster, cursor.sector)?;
        let data = self.load_sector(lba)?;
        loop {
            let slot = &data[cursor.index..][..32];
            cursor.index += 32;
            cursor.slots_seen += 1;
            if cursor.index == 512 {
                cursor.index = 0;
                cursor.sector += 1;
            }
            let entry = cursor.consume(slot, names.as_deref_mut());
            if cursor.done {
                return Ok(DirectoryStep::End);
            }
            if let Some(entry) = entry {
                return Ok(DirectoryStep::Entry(entry));
            }
            if cursor.index == 0 {
                break;
            }
        }
        Ok(DirectoryStep::Pending)
    }

    fn lookup(&mut self, parent: u32, component: &str) -> Result<Entry, Error<D::Error>> {
        let name = ShortName::parse(component).ok_or(Error::InvalidName)?;
        let mut found = None;
        self.visit_short_entries(parent, |entry| {
            if entry.name == name {
                found = Some(entry);
                return Ok(false);
            }
            Ok(true)
        })?;
        found.ok_or(Error::NotFound)
    }

    fn resolve_dir(&mut self, path: &str) -> Result<u32, Error<D::Error>> {
        let mut parent = self.layout.root;
        if !path.is_empty() {
            for component in path.split('/') {
                let entry = self.lookup(parent, component)?;
                if !entry.is_dir() {
                    return Err(Error::NotDirectory);
                }
                parent = entry.first;
            }
        }
        Ok(parent)
    }

    /// List aliases without allocating long-name storage for callers that use only 8.3 names.
    pub(crate) fn visit_short_dir(
        &mut self,
        path: &str,
        visit: impl FnMut(Entry) -> Result<bool, Error<D::Error>>,
    ) -> Result<(), Error<D::Error>> {
        let parent = self.resolve_dir(path.strip_prefix('/').unwrap_or(path))?;
        self.visit_short_entries(parent, visit)
    }

    fn visit_short_entries(
        &mut self,
        parent: u32,
        mut visit: impl FnMut(Entry) -> Result<bool, Error<D::Error>>,
    ) -> Result<(), Error<D::Error>> {
        self.validate(parent, None)?;
        let mut cursor = DirectorySlots::new(parent, false);
        loop {
            match self.poll_slots(&mut cursor, None)? {
                DirectoryStep::Entry(entry) => {
                    if !visit(entry)? {
                        return Ok(());
                    }
                }
                DirectoryStep::Pending => {}
                DirectoryStep::End => return Ok(()),
            }
        }
    }

    /// List the root ("" or "/") or a slash-separated 8.3 directory path.
    pub fn read_dir(&mut self, path: &str) -> Result<OwnedDirectory<'_, D>, Error<D::Error>> {
        let cluster = self.resolve_dir(path.strip_prefix('/').unwrap_or(path))?;
        self.directory(cluster)
    }

    /// Open a root-relative file after checking its entire chain.
    pub fn open(&mut self, path: &str) -> Result<OwnedFile<'_, D>, Error<D::Error>> {
        let path = path.strip_prefix('/').unwrap_or(path);
        let (parent, name) = match path.rsplit_once('/') {
            Some(("", _)) => return Err(Error::InvalidName),
            Some((dir, name)) => (self.resolve_dir(dir)?, name),
            None => (self.layout.root, path),
        };
        let entry = self.lookup(parent, name)?;
        if entry.is_dir() {
            return Err(Error::IsDirectory);
        }
        if entry.size == 0 {
            if entry.first != 0 {
                return Err(Error::ChainLength);
            }
        } else {
            let expected = entry.size.div_ceil(self.layout.sectors_per_cluster * 512);
            self.validate(entry.first, Some(expected))?;
        }
        Ok(OwnedFile {
            volume: self,
            entry,
            cluster: entry.first,
            ordinal: 0,
        })
    }
}

/// Canonical uppercase ASCII, space padded on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShortName([u8; 11]);

impl ShortName {
    fn valid(c: u8) -> bool {
        c.is_ascii_graphic() && !b"\"*+,./:;<=>?[\\]|".contains(&c)
    }

    fn parse(name: &str) -> Option<Self> {
        let (base, ext) = match name.split_once('.') {
            Some((_, "")) => return None,
            Some(parts) => parts,
            None => (name, ""),
        };
        if base.is_empty()
            || base.len() > 8
            || ext.len() > 3
            || !base.bytes().chain(ext.bytes()).all(Self::valid)
        {
            return None;
        }
        let mut raw = [b' '; 11];
        raw[..base.len()].copy_from_slice(base.as_bytes());
        raw[8..8 + ext.len()].copy_from_slice(ext.as_bytes());
        raw.make_ascii_uppercase();
        Some(Self(raw))
    }

    fn from_disk(bytes: &[u8]) -> Option<Self> {
        let mut raw: [u8; 11] = bytes.try_into().ok()?;
        for part in [&raw[..8], &raw[8..]] {
            let n = part.iter().position(|&c| c == b' ').unwrap_or(part.len());
            if !part[..n].iter().copied().all(Self::valid) || part[n..].iter().any(|&c| c != b' ') {
                return None;
            }
        }
        raw.make_ascii_uppercase();
        (raw[0] != b' ').then_some(Self(raw))
    }

    pub fn as_bytes(&self) -> &[u8; 11] {
        &self.0
    }
}

impl fmt::Display for ShortName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let raw = core::str::from_utf8(&self.0).map_err(|_| fmt::Error)?;
        f.write_str(raw[..8].trim_ascii_end())?;
        let ext = raw[8..].trim_ascii_end();
        if !ext.is_empty() {
            f.write_str(".")?;
            f.write_str(ext)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: ShortName,
    pub size: u32,
    pub attributes: u8,
    first: u32,
    pub(crate) labeled: bool,
    display_len: u8,
    display_name: [u8; DISPLAY_NAME_BYTES],
}

/// Mount-local playback handle. The browser owns its display label separately.
#[derive(Clone, Copy)]
pub(crate) struct FileKey {
    first: u32,
    size: u32,
}

impl FileKey {
    pub(crate) const EMPTY: Self = Self { first: 0, size: 0 };

    pub(crate) fn entry(self) -> Entry {
        Entry::from_file(self.first, self.size)
    }
}

impl Entry {
    /// The mount-local starting cluster for this entry.
    pub fn first_cluster(self) -> u32 {
        self.first
    }

    /// Reconstruct a playback entry from a retained mount-local identity.
    /// The caller owns the displayed name and must discard this identity on remount.
    pub fn from_file(first: u32, size: u32) -> Self {
        Self {
            first,
            size,
            name: ShortName(*b"TRACK   WAV"),
            attributes: 0,
            labeled: false,
            display_len: 0,
            display_name: [0; DISPLAY_NAME_BYTES],
        }
    }

    /// Reconstruct a directory selector from a retained mount-local cluster.
    pub fn from_directory(first: u32) -> Self {
        Self {
            attributes: 0x10,
            name: ShortName(*b"FOLDER     "),
            ..Self::from_file(first, 0)
        }
    }

    pub(crate) fn file_key(self) -> FileKey {
        FileKey {
            first: self.first,
            size: self.size,
        }
    }

    pub fn is_dir(&self) -> bool {
        self.attributes & 0x10 != 0
    }

    /// A validated long name, clipped to 96 UTF-8 bytes at a character boundary.
    pub fn long_name(&self) -> Option<&str> {
        (self.display_len != 0).then(|| {
            core::str::from_utf8(&self.display_name[..usize::from(self.display_len)]).unwrap()
        })
    }
}

impl fmt::Display for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.long_name() {
            Some(name) => f.write_str(name),
            None => self.name.fmt(f),
        }
    }
}

/// One scheduler step. `Pending` can mean an unread sector or a skipped batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectoryStep {
    Entry(Entry),
    Pending,
    End,
}

/// A disk-order cursor. Retain it across pages and discard it on remount.
pub struct DirectoryCursor {
    slots: DirectorySlots,
    names: DirectoryNames,
}

struct DirectorySlots {
    cluster: u32,
    hare: Option<u32>,
    hare_links: u8,
    slots_seen: u32,
    sector: u32,
    index: usize,
    done: bool,
}

struct DirectoryNames {
    long: long_name::LongName,
    bytes: [u8; long_name::MAX_UTF8_BYTES],
    len: usize,
}

/// Resumption position immediately after an emitted entry, when there is
/// no partial long name to retain. Also usable at the start of a directory.
#[derive(Clone, Copy)]
pub(crate) struct DirectoryPosition {
    cluster: u32,
    hare: Option<u32>,
    slots: u32,
    sector: u32,
    index: u16,
    hare_links: u8,
}

impl DirectoryPosition {
    pub(crate) const EMPTY: Self = Self {
        cluster: 0,
        hare: None,
        slots: 0,
        sector: 0,
        index: 0,
        hare_links: 0,
    };
}

impl DirectoryCursor {
    fn new(first: u32, check_chain: bool) -> Self {
        Self {
            slots: DirectorySlots::new(first, check_chain),
            names: DirectoryNames {
                long: long_name::LongName::new(),
                bytes: [0; long_name::MAX_UTF8_BYTES],
                len: 0,
            },
        }
    }

    pub(crate) fn position(&self) -> DirectoryPosition {
        DirectoryPosition {
            cluster: self.slots.cluster,
            hare: self.slots.hare,
            slots: self.slots.slots_seen,
            sector: self.slots.sector,
            index: self.slots.index as u16,
            hare_links: self.slots.hare_links,
        }
    }

    pub(crate) fn resume(&mut self, position: DirectoryPosition) {
        self.slots = DirectorySlots {
            cluster: position.cluster,
            hare: position.hare,
            slots_seen: position.slots,
            sector: position.sector,
            index: usize::from(position.index),
            hare_links: position.hare_links,
            done: false,
        };
        self.names.long.clear();
        self.names.len = 0;
    }

    /// Complete validated long name of the entry returned by the last poll.
    pub fn long_name(&self) -> Option<&str> {
        self.names.text()
    }
}

impl DirectoryNames {
    fn text(&self) -> Option<&str> {
        (self.len != 0).then(|| core::str::from_utf8(&self.bytes[..self.len]).unwrap())
    }
}

impl DirectorySlots {
    fn new(first: u32, check_chain: bool) -> Self {
        Self {
            cluster: first,
            hare: check_chain.then_some(first),
            hare_links: 0,
            slots_seen: 0,
            sector: 0,
            index: 0,
            done: false,
        }
    }

    fn consume(&mut self, slot: &[u8], names: Option<&mut DirectoryNames>) -> Option<Entry> {
        if slot[0] == 0 {
            self.done = true;
        } else if slot[0] != 0xe5 {
            if slot[11] == 0x0f {
                if let Some(names) = names {
                    names.long.push(slot);
                }
                return None;
            }
            if slot[11] & 0xc8 == 0
                && let Some(name) = ShortName::from_disk(&slot[..11])
            {
                let mut display_name = [0; DISPLAY_NAME_BYTES];
                let mut display_len = 0;
                if let Some(names) = names {
                    names.len = names.long.finish(&slot[..11], &mut names.bytes);
                    if let Some(text) = names.text() {
                        let len = text.floor_char_boundary(DISPLAY_NAME_BYTES);
                        display_name[..len].copy_from_slice(&text.as_bytes()[..len]);
                        display_len = len as u8;
                    }
                }
                return Some(Entry {
                    name,
                    attributes: slot[11],
                    first: (u32::from(word(slot, 20)) << 16) | u32::from(word(slot, 26)),
                    size: dword(slot, 28),
                    labeled: false,
                    display_len,
                    display_name,
                });
            }
        }
        if let Some(names) = names {
            names.long.clear();
        }
        None
    }
}

pub type Directory<'v, 'a, D> = OwnedDirectory<'v, &'a mut D>;

/// Synchronous iterator borrowing a volume. Opening it eagerly checks the directory chain.
pub struct OwnedDirectory<'v, D> {
    volume: &'v mut OwnedFat32<D>,
    cursor: DirectoryCursor,
}

impl<D: BlockDevice> OwnedDirectory<'_, D> {
    pub fn next_entry(&mut self) -> Result<Option<Entry>, Error<D::Error>> {
        loop {
            match self.volume.poll_dir(&mut self.cursor)? {
                DirectoryStep::Entry(entry) => return Ok(Some(entry)),
                DirectoryStep::Pending => {}
                DirectoryStep::End => return Ok(None),
            }
        }
    }

    pub fn long_name(&self) -> Option<&str> {
        self.cursor.long_name()
    }
}

pub type File<'v, 'a, D> = OwnedFile<'v, &'a mut D>;

/// A validated chain borrowing a volume. Backward seeks restart at the head.
pub struct OwnedFile<'v, D> {
    volume: &'v mut OwnedFat32<D>,
    entry: Entry,
    cluster: u32,
    ordinal: u32,
}

impl<D: BlockDevice> ReadAt for OwnedFile<'_, D> {
    type Error = Error<D::Error>;

    fn byte_len(&self) -> u64 {
        u64::from(self.entry.size)
    }

    fn read_at(&mut self, offset: u64, dst: &mut [u8]) -> Result<usize, Self::Error> {
        let count = self.byte_len().saturating_sub(offset).min(dst.len() as u64) as usize;
        let spc = self.volume.layout.sectors_per_cluster;
        let mut copied = 0;
        while copied < count {
            // offset + copied is strictly below the 32-bit directory size.
            let pos = (offset + copied as u64) as u32;
            let sector = pos / 512;
            let target = sector / spc;
            if target < self.ordinal {
                self.cluster = self.entry.first;
                self.ordinal = 0;
            }
            while self.ordinal < target {
                self.cluster = self.volume.next(self.cluster)?.ok_or(Error::ChainLength)?;
                self.ordinal += 1;
            }
            let lba = self.volume.layout.lba(self.cluster, sector % spc)?;
            let buf = self.volume.load_sector(lba)?;
            let from = (pos % 512) as usize;
            let n = (512 - from).min(count - copied);
            dst[copied..copied + n].copy_from_slice(&buf[from..from + n]);
            copied += n;
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::{self, WavReader};

    const START: u64 = 2048;
    const FAT_SIZE: u32 = 550;
    const OVERHEAD: u32 = 32 + 2 * FAT_SIZE;
    const TOTAL: u32 = OVERHEAD + 70000 * 2 + 1; // One unusable trailing sector.
    const ROOT: u32 = 5;
    const FILE: u32 = 65538;
    const EOC: u32 = 0x0fff_fff8;

    fn put16(b: &mut [u8], i: usize, x: u16) {
        b[i..i + 2].copy_from_slice(&x.to_le_bytes());
    }

    fn put32(b: &mut [u8], i: usize, x: u32) {
        b[i..i + 4].copy_from_slice(&x.to_le_bytes());
    }

    // Sparse, stack-only disk. Accessing even one unspecified sector fails
    // the test, including reads of the inactive FAT or adjacent file slack.
    struct Disk {
        start: u64,
        capacity: u64,
        blocks: [(u64, Sector); 20],
        fail: Option<u64>,
        removed: bool,
        reads: usize,
    }

    impl BlockDevice for Disk {
        type Error = u64;
        fn sectors(&self) -> u64 {
            self.capacity
        }
        fn check_media(&mut self) -> Result<(), Self::Error> {
            if self.removed { Err(u64::MAX) } else { Ok(()) }
        }
        fn read_sector(&mut self, lba: u64, out: &mut Sector) -> Result<(), Self::Error> {
            assert!(lba < self.capacity);
            self.reads += 1;
            self.check_media()?;
            if self.fail == Some(lba) {
                self.fail = None;
                out.fill(0);
                return Err(lba);
            }
            *out = self
                .blocks
                .iter()
                .find(|b| b.0 == lba)
                .unwrap_or_else(|| panic!("unexpected read at {lba}"))
                .1;
            Ok(())
        }
    }

    impl Disk {
        fn block(&mut self, lba: u64) -> &mut Sector {
            let block = self
                .blocks
                .iter_mut()
                .find(|b| b.0 == lba || b.0 == u64::MAX)
                .unwrap();
            block.0 = lba;
            &mut block.1
        }

        fn fat(&self, cluster: u32) -> u64 {
            self.start + 32 + u64::from(FAT_SIZE + cluster / 128)
        }

        fn link(&mut self, cluster: u32, next: u32) {
            put32(
                self.block(self.fat(cluster)),
                (cluster % 128) as usize * 4,
                next,
            );
        }

        fn data(&self, cluster: u32) -> u64 {
            self.start + u64::from(OVERHEAD + (cluster - 2) * 2)
        }

        fn slot(
            &mut self,
            cluster: u32,
            index: usize,
            name: &[u8; 11],
            attr: u8,
            first: u32,
            size: u32,
        ) {
            let sector = self.block(self.data(cluster));
            let b = &mut sector[index * 32..][..32];
            b[..11].copy_from_slice(name);
            b[11] = attr;
            put16(b, 20, (first >> 16) as u16);
            put16(b, 26, first as u16);
            put32(b, 28, size);
        }

        fn new(start: u64) -> Self {
            let mut d = Self {
                start,
                capacity: start + u64::from(TOTAL),
                blocks: [(u64::MAX, [0; 512]); 20],
                fail: None,
                removed: false,
                reads: 0,
            };
            if start != 0 {
                let m = d.block(0);
                put16(m, 510, 0xaa55);
                m[450] = 0x83;
                m[462] = 0x80;
                m[466] = 0x0c;
                put32(m, 470, start as u32);
                put32(m, 474, TOTAL);
            }
            let b = d.block(start);
            b[..3].copy_from_slice(&[0xeb, 0x58, 0x90]);
            put16(b, 11, 512);
            b[13] = 2;
            put16(b, 14, 32);
            b[16] = 2;
            put32(b, 32, TOTAL);
            put32(b, 36, FAT_SIZE);
            put16(b, 40, 0x81);
            put32(b, 44, ROOT);
            put16(b, 510, 0xaa55);
            d.link(ROOT, 0xf000_0083); // Upper four bits are ignored.
            d.link(131, EOC);
            d.link(3, u32::MAX);
            d.link(FILE, 4);
            d.link(4, 137);
            d.link(137, EOC);
            for i in 0..2 {
                d.block(d.data(ROOT) + i).fill(0xe5);
            }
            d.slot(ROOT, 0, b"LABEL      ", 8, 0, 0);
            d.slot(ROOT, 1, b"LONGNAMEEXT", 15, 0, 0);
            d.slot(ROOT, 2, b".          ", 16, ROOT, 0);
            d.slot(ROOT, 3, b"..         ", 16, 0, 0);
            d.slot(ROOT, 4, b"BAD NAMEWAV", 0, 0, 0);
            d.slot(ROOT, 5, b"EMPTY      ", 0, 0, 0);
            d.slot(131, 0, b"MUSIC      ", 16, 3, 0);
            d.slot(131, 2, b"GHOST   WAV", 0, 0, 0); // After end marker.
            d.slot(3, 0, b"TRACK~1 WAV", 0x21, FILE, 2444);
            d
        }

        fn audio(&mut self) {
            let mut wav = [0u8; 2444];
            wav[..4].copy_from_slice(b"RIFF");
            put32(&mut wav, 4, 2436);
            wav[8..16].copy_from_slice(b"WAVEfmt ");
            put32(&mut wav, 16, 16);
            put16(&mut wav, 20, 1);
            put16(&mut wav, 22, 2);
            put32(&mut wav, 24, 48000);
            put32(&mut wav, 28, 192000);
            put16(&mut wav, 32, 4);
            put16(&mut wav, 34, 16);
            wav[36..40].copy_from_slice(b"data");
            put32(&mut wav, 40, 2400);
            for i in 0..600 {
                put16(&mut wav, 44 + 4 * i, i as u16);
                put16(&mut wav, 46 + 4 * i, !(i as u16));
            }
            for (i, chunk) in wav.chunks(512).enumerate() {
                let lba = self.data([FILE, 4, 137][i / 2]) + (i % 2) as u64;
                self.block(lba)[..chunk.len()].copy_from_slice(chunk);
            }
        }
    }

    const TRACK: &str = "/Music/Track~1.wav";

    #[test]
    fn owned_mount_moves_with_independent_directory_and_file_positions() {
        let mut disk = Disk::new(START);
        disk.audio();
        let mut fs = OwnedFat32::mount(disk).unwrap();
        let mut directory = fs.root_cursor();
        assert!(matches!(
            fs.poll_dir(&mut directory),
            Ok(DirectoryStep::Entry(entry)) if entry.name == ShortName::parse("EMPTY").unwrap()
        ));
        let entry = fs.lookup(3, "TRACK~1.WAV").unwrap();
        let mut file = fs.file_cursor(entry).unwrap();

        // Storing the volume in firmware state moves the device with it.
        let mut slot = Some(fs);
        let fs = slot.as_mut().unwrap();
        let mut first_frame = [0; 4];
        let mut playlist = None;
        let mut first_read = false;
        for _ in 0..12 {
            let reads = fs.disk.reads;
            if playlist.is_none() {
                match fs.poll_dir(&mut directory).unwrap() {
                    DirectoryStep::Entry(entry) => playlist = Some(entry.name),
                    DirectoryStep::Pending => {}
                    DirectoryStep::End => panic!("missing MUSIC directory"),
                }
            }
            assert!(fs.disk.reads - reads <= 1);
            let reads = fs.disk.reads;
            if !first_read {
                first_read = match fs.poll_file(&mut file, 44, &mut first_frame).unwrap() {
                    FileStep::Pending => false,
                    FileStep::Read(4) => true,
                    other => panic!("unexpected file step {other:?}"),
                };
            }
            assert!(fs.disk.reads - reads <= 1);
            if playlist.is_some() && first_read {
                break;
            }
        }
        assert_eq!(playlist, ShortName::parse("MUSIC"));
        assert!(first_read);
        assert_eq!(first_frame, [0, 0, 255, 255]);

        fs.disk.removed = true;
        assert_eq!(fs.check_media(), Err(Error::Device(u64::MAX)));
        assert_eq!(
            fs.poll_file(&mut file, 44, &mut first_frame),
            Err(Error::Device(u64::MAX))
        );
        assert_eq!(fs.poll_dir(&mut directory), Err(Error::Device(u64::MAX)));
        assert!(slot.take().unwrap().into_device().removed);
    }

    #[test]
    fn failed_owned_mount_can_return_the_device() {
        let mut disk = Disk::new(0);
        disk.fail = Some(0);
        let Err((Error::Device(0), disk)) = OwnedFat32::try_mount(disk) else {
            panic!("expected the transient read error and retained device");
        };
        assert!(OwnedFat32::mount(disk).is_ok());
    }

    fn lfn_slots(name: &str, alias: &[u8; 11]) -> [[u8; 32]; 20] {
        let mut units = [0xffff; 260];
        let len = name.encode_utf16().count();
        for (dst, src) in units.iter_mut().zip(name.encode_utf16()) {
            *dst = src;
        }
        units[len] = 0;
        let count = len.div_ceil(13);
        let mut slots = [[0; 32]; 20];
        for (index, slot) in slots[..count].iter_mut().enumerate() {
            let order = count - index;
            slot[0] = order as u8 | if index == 0 { 0x40 } else { 0 };
            slot[11] = 0x0f;
            slot[13] = long_name::checksum(alias);
            let offsets = (1..11).chain(14..26).chain(28..32).step_by(2);
            for (unit, offset) in units[(order - 1) * 13..][..13].iter().zip(offsets) {
                put16(slot, offset, *unit);
            }
        }
        slots
    }

    const EQ: u32 = 143;
    const EQ_TAIL: u32 = 141;
    const PRESET: u32 = 150;
    const PRESET_TAIL: u32 = 220;
    const SETTINGS: &[u8] = b"Preamp: -3.0 dB\nFilter 1: ON PK Fc 65 Hz Gain 5.0 dB Q 0.77\n";
    const EQ_NAME: &str = "Long headphone profile with a discriminating suffix 🎵 [A].txt";
    const EQ_ALIAS: &[u8; 11] = b"PROFILE1TXT";

    fn eq_disk(serial: u32) -> Disk {
        let mut disk = Disk::new(0);
        put32(disk.block(0), 67, serial);
        disk.slot(131, 1, b"EQ         ", 16, EQ, 0);
        disk.link(EQ, EQ_TAIL);
        disk.link(EQ_TAIL, EOC);
        disk.block(disk.data(EQ)).fill(0xe5);
        let middle = disk.data(EQ) + 1;
        disk.block(middle).fill(0xe5);
        let slots = lfn_slots(EQ_NAME, EQ_ALIAS);
        let count = usize::from(slots[0][0] & 31);
        disk.block(middle)[480..].copy_from_slice(&slots[0]);
        for (index, slot) in slots[1..count].iter().enumerate() {
            disk.block(disk.data(EQ_TAIL))[index * 32..][..32].copy_from_slice(slot);
        }
        disk.slot(
            EQ_TAIL,
            count - 1,
            EQ_ALIAS,
            0x20,
            PRESET,
            1024 + SETTINGS.len() as u32,
        );
        disk.link(PRESET, PRESET_TAIL);
        disk.link(PRESET_TAIL, EOC);
        for sector in 0..2 {
            for line in disk.block(disk.data(PRESET) + sector).chunks_exact_mut(2) {
                line.copy_from_slice(b"#\n");
            }
        }
        disk.block(disk.data(PRESET_TAIL))[..SETTINGS.len()].copy_from_slice(SETTINGS);
        disk
    }

    fn peq_step(
        job: &mut peq::Discovery,
        mount: peq::Mount,
        fs: &mut OwnedFat32<Disk>,
        bytes: &mut [u8; peq::MAX_BYTES],
    ) -> Result<peq::Step, peq::Failure<u64>> {
        let before = fs.disk.reads;
        let step = job.poll(mount, fs, bytes);
        assert!(fs.disk.reads - before <= 1);
        step
    }

    #[test]
    fn peq_discovery_retries_fragmented_lfn_and_file_then_revalidates_selected_bytes() {
        let mut disk = eq_disk(17);
        let retry = disk.data(EQ_TAIL);
        disk.fail = Some(retry);
        let mut fs = OwnedFat32::mount(disk).unwrap();
        let mount = peq::Mount {
            source: peq::Source::Sd,
            generation: 1,
        };
        let mut job = peq::Discovery::new();
        let mut bytes = [0; peq::MAX_BYTES];
        job.scan(mount, &mut fs).unwrap();
        let mut found = None;
        let mut complete = false;
        let mut retries = 0;
        for _ in 0..60 {
            match peq_step(&mut job, mount, &mut fs, &mut bytes) {
                Ok(peq::Step::Pending) => {}
                Err(peq::Failure::Fat(Error::Device(lba))) if lba == retry => retries += 1,
                Ok(peq::Step::Row(row)) => {
                    assert_eq!(found, None);
                    assert_eq!(job.name(), peq::Name::Long(EQ_NAME));
                    found = Some(row.result.unwrap());
                }
                Ok(peq::Step::Done) => {
                    complete = true;
                    break;
                }
                other => panic!("{other:?}"),
            }
        }
        assert!(complete);
        assert_eq!(retries, 1);
        let original = found.unwrap();
        assert_eq!(original.location.serial, 17);
        assert_eq!(&bytes[1024..original.bytes as usize], SETTINGS);

        job.import(mount, &mut fs, original, 48_000).unwrap();
        let result = (0..60).find_map(|_| match peq_step(&mut job, mount, &mut fs, &mut bytes) {
            Ok(peq::Step::Pending) => None,
            other => Some(other),
        });
        let Some(Ok(peq::Step::Imported(opendac::peq::import::Import::Ready(profile)))) = result
        else {
            panic!("{result:?}");
        };
        assert_eq!(profile.preamp, -30);
        assert_eq!(profile.bands[0].hz, 65);

        // Same path, same length and still syntactically valid.
        fs.disk.block(fs.disk.data(PRESET_TAIL))[9] = b'4';
        job.import(mount, &mut fs, original, 48_000).unwrap();
        let result = (0..60).find_map(|_| match peq_step(&mut job, mount, &mut fs, &mut bytes) {
            Ok(peq::Step::Pending) => None,
            other => Some(other),
        });
        assert_eq!(result, Some(Err(peq::Failure::Changed)));

        let mut other = OwnedFat32::mount(eq_disk(18)).unwrap();
        let internal = peq::Mount {
            source: peq::Source::Internal,
            generation: 1,
        };
        assert_eq!(
            job.import(internal, &mut other, original, 48_000),
            Err(peq::Failure::Missing),
        );
        job.scan(internal, &mut other).unwrap();
        let row = (0..60)
            .find_map(
                |_| match peq_step(&mut job, internal, &mut other, &mut bytes) {
                    Ok(peq::Step::Pending) => None,
                    Ok(peq::Step::Row(row)) => Some(row),
                    unexpected => panic!("{unexpected:?}"),
                },
            )
            .unwrap();
        assert_eq!(row.location.source, peq::Source::Internal);
        assert_eq!(row.location.path, original.location.path);
        assert_eq!(row.result.unwrap().content, original.content);
    }

    #[test]
    fn peq_import_rejects_a_second_match_before_reading_contents() {
        let mut fs = OwnedFat32::mount(eq_disk(17)).unwrap();
        let mount = peq::Mount {
            source: peq::Source::Sd,
            generation: 1,
        };
        let mut job = peq::Discovery::new();
        let mut bytes = [0; peq::MAX_BYTES];
        job.scan(mount, &mut fs).unwrap();
        let original = (0..60)
            .find_map(|_| match peq_step(&mut job, mount, &mut fs, &mut bytes) {
                Ok(peq::Step::Pending) => None,
                Ok(peq::Step::Row(row)) => Some(row.result.unwrap()),
                other => panic!("{other:?}"),
            })
            .unwrap();

        let alias = b"PROFILE2TXT";
        let slots = lfn_slots(EQ_NAME, alias);
        let count = usize::from(slots[0][0] & 31);
        for (index, slot) in slots[..count].iter().enumerate() {
            fs.disk.block(fs.disk.data(EQ_TAIL))[(count + index) * 32..][..32]
                .copy_from_slice(slot);
        }
        fs.disk
            .slot(EQ_TAIL, count * 2, alias, 0x20, PRESET, original.bytes);
        fs.disk.fail = Some(fs.disk.data(PRESET));
        job.import(mount, &mut fs, original, 48_000).unwrap();

        let result = (0..60).find_map(|_| match peq_step(&mut job, mount, &mut fs, &mut bytes) {
            Ok(peq::Step::Pending) => None,
            other => Some(other),
        });
        assert_eq!(result, Some(Err(peq::Failure::AmbiguousPath)));
        assert_eq!(fs.disk.fail, Some(fs.disk.data(PRESET)));
    }

    #[test]
    fn peq_discovery_rejects_ambiguous_root_and_obsolete_mount() {
        let mut disk = eq_disk(17);
        // Case-insensitive long name shadows the short /EQ/ directory.
        let alias = b"OTHER      ";
        let lfn = lfn_slots("Eq", alias);
        disk.block(disk.data(131))[64..96].copy_from_slice(&lfn[0]);
        disk.slot(131, 3, alias, 16, 167, 0);
        let mut fs = OwnedFat32::mount(disk).unwrap();
        let mount = peq::Mount {
            source: peq::Source::Sd,
            generation: 1,
        };
        let mut job = peq::Discovery::new();
        let mut bytes = [0; peq::MAX_BYTES];
        job.scan(mount, &mut fs).unwrap();
        let result = (0..60).find_map(|_| match peq_step(&mut job, mount, &mut fs, &mut bytes) {
            Ok(peq::Step::Pending) => None,
            other => Some(other),
        });
        assert_eq!(result, Some(Err(peq::Failure::AmbiguousPath)));

        job.scan(mount, &mut fs).unwrap();
        assert_eq!(
            peq_step(
                &mut job,
                peq::Mount {
                    generation: 2,
                    ..mount
                },
                &mut fs,
                &mut bytes
            ),
            Err(peq::Failure::StaleMount),
        );
        job.scan(mount, &mut fs).unwrap();
        fs.disk.removed = true;
        assert_eq!(
            peq_step(&mut job, mount, &mut fs, &mut bytes),
            Err(peq::Failure::Fat(Error::Device(u64::MAX))),
        );
    }

    #[test]
    fn peq_discovery_skips_appledouble_sidecars() {
        const SIDECAR_ALIAS: &[u8; 11] = b"_QP73T~1TXT";
        const DOT_PRESET: &str = ".Studio.TxT";
        const DOT_ALIAS: &[u8; 11] = b"STUDIO~1TXT";
        const SHORT_PRESET: &[u8; 11] = b"_STUDIO TXT";

        let mut disk = eq_disk(17);
        let first = disk.data(EQ);
        disk.block(first).fill(0);
        disk.block(first)[..32].copy_from_slice(&lfn_slots("._QP73T00.TXT", SIDECAR_ALIAS)[0]);
        disk.slot(EQ, 1, SIDECAR_ALIAS, 0x26, 0, 0);
        // The FAT reader already rejects a literal dot in the short basename.
        disk.slot(EQ, 2, b"._QP73T0TXT", 0x20, 0, 0);
        disk.block(first)[96..128].copy_from_slice(&lfn_slots(DOT_PRESET, DOT_ALIAS)[0]);
        let size = SETTINGS.len() as u32;
        disk.slot(EQ, 4, DOT_ALIAS, 0x26, PRESET_TAIL, size);
        disk.slot(EQ, 5, SHORT_PRESET, 0x20, PRESET_TAIL, size);

        let mut fs = OwnedFat32::mount(disk).unwrap();
        let mount = peq::Mount {
            source: peq::Source::Internal,
            generation: 1,
        };
        let mut job = peq::Discovery::new();
        let mut bytes = [0; peq::MAX_BYTES];
        let expected = [
            peq::Name::Long(DOT_PRESET),
            peq::Name::Short(ShortName(*SHORT_PRESET)),
        ];
        let mut expected = expected.into_iter();
        job.scan(mount, &mut fs).unwrap();
        for _ in 0..60 {
            match peq_step(&mut job, mount, &mut fs, &mut bytes).unwrap() {
                peq::Step::Pending => {}
                peq::Step::Row(row) => {
                    assert_eq!(Some(job.name()), expected.next());
                    assert!(row.result.is_ok());
                }
                peq::Step::Done => {
                    assert_eq!(expected.next(), None);
                    return;
                }
                other => panic!("{other:?}"),
            }
        }
        panic!("discovery did not finish");
    }

    #[test]
    fn peq_discovery_rejects_bad_chain_oversize_and_bad_text_then_continues() {
        let mut disk = eq_disk(17);
        let index = EQ_NAME.encode_utf16().count().div_ceil(13) - 1;
        let first = disk.data(EQ_TAIL);
        disk.slot(EQ_TAIL, index, EQ_ALIAS, 0x20, PRESET, 2049);
        disk.slot(EQ_TAIL, index + 1, b"CHAIN   TXT", 0x20, PRESET, 12);
        disk.slot(
            EQ_TAIL,
            index + 2,
            b"TEXT    TXT",
            0x20,
            PRESET_TAIL,
            SETTINGS.len() as u32,
        );
        disk.slot(EQ_TAIL, index + 3, b"EMPTY   TXT", 0x20, 0, 0);
        disk.slot(EQ_TAIL, index + 4, b"FOLDER  TXT", 0x10, 167, 0);
        disk.block(first)[(index + 5) * 32] = 0;
        disk.block(disk.data(PRESET_TAIL))[0] = b'X';
        let mut fs = OwnedFat32::mount(disk).unwrap();
        let mount = peq::Mount {
            source: peq::Source::Internal,
            generation: 1,
        };
        let mut job = peq::Discovery::new();
        let mut bytes = [0; peq::MAX_BYTES];
        job.scan(mount, &mut fs).unwrap();
        let mut rows = core::iter::from_fn(|| {
            for _ in 0..60 {
                match peq_step(&mut job, mount, &mut fs, &mut bytes).unwrap() {
                    peq::Step::Pending => {}
                    peq::Step::Row(row) => return Some(row.result),
                    peq::Step::Done => return None,
                    other => panic!("{other:?}"),
                }
            }
            panic!("discovery did not finish");
        });
        assert_eq!(rows.next(), Some(Err(peq::Rejection::TooLarge)));
        assert_eq!(rows.next(), Some(Err(peq::Rejection::Chain)));
        assert_eq!(
            rows.next(),
            Some(Err(peq::Rejection::Text {
                line: Some(1),
                slot: None,
                reason: opendac::peq::import::Reason::UnknownCommand,
            })),
        );
        assert_eq!(rows.next(), Some(Err(peq::Rejection::Empty)));
        assert_eq!(rows.next(), None);
    }

    #[test]
    fn long_name_survives_fragmented_directory_boundary_and_failed_transfer() {
        const NAME: &str = "abcdefghijkl🎶 Live.WAV";
        let alias = b"LIVE~1  WAV";
        let slots = lfn_slots(NAME, alias);
        let mut disk = Disk::new(0);
        let tail = disk.data(ROOT) + 1;
        let head = disk.data(131);
        disk.block(disk.data(ROOT)).fill(0xe5);
        disk.block(tail).fill(0xe5);
        disk.block(tail)[15 * 32..].copy_from_slice(&slots[0]);
        disk.block(head).fill(0);
        disk.block(head)[..32].copy_from_slice(&slots[1]);
        disk.slot(131, 1, alias, 0x20, FILE, 2444);
        disk.fail = Some(head);
        let mut fs = Fat32::mount(&mut disk).unwrap();
        let mut cursor = fs.root_cursor();
        for _ in 0..5 {
            assert_eq!(fs.poll_dir(&mut cursor), Ok(DirectoryStep::Pending));
        }
        assert_eq!(fs.poll_dir(&mut cursor), Err(Error::Device(head)));
        let DirectoryStep::Entry(entry) = fs.poll_dir(&mut cursor).unwrap() else {
            panic!("missing long-name entry");
        };
        assert_eq!(entry.long_name(), Some(NAME));
        assert_eq!(cursor.long_name(), Some(NAME));
        assert_eq!(fs.poll_dir(&mut cursor), Ok(DirectoryStep::End));
        assert_eq!(cursor.long_name(), None);
    }

    #[test]
    fn long_name_limits_and_bad_records_fall_back_to_alias() {
        let name = "界".repeat(255);
        let alias = b"LONG~1  WAV";
        let slots = lfn_slots(&name, alias);
        let mut disk = Disk::new(0);
        let head = disk.data(ROOT);
        for (i, slot) in slots.iter().enumerate() {
            let sector = disk.block(head + (i / 16) as u64);
            sector[(i % 16) * 32..][..32].copy_from_slice(slot);
        }
        let slot = &mut disk.block(head + 1)[4 * 32..][..32];
        slot[..11].copy_from_slice(alias);
        slot[11] = 0x20;
        let mut fs = Fat32::mount(&mut disk).unwrap();
        let mut cursor = fs.root_cursor();
        assert_eq!(fs.poll_dir(&mut cursor), Ok(DirectoryStep::Pending));
        let DirectoryStep::Entry(entry) = fs.poll_dir(&mut cursor).unwrap() else {
            panic!("missing max-length entry");
        };
        assert_eq!(cursor.long_name(), Some(name.as_str()));
        assert_eq!(entry.long_name(), Some(&name[..96]));

        let mut short = [0; 32];
        short[..11].copy_from_slice(alias);
        short[11] = 0x20;
        for (offset, value) in [(0, 0x42), (12, 1), (13, 0), (26, 2), (1, 0xff)] {
            let mut malformed = lfn_slots("Album.wav", alias)[0];
            malformed[offset] = value;
            if offset == 1 {
                malformed[2] = 0xff;
            }
            let mut cursor = DirectoryCursor::new(ROOT, true);
            assert!(
                cursor
                    .slots
                    .consume(&malformed, Some(&mut cursor.names))
                    .is_none()
            );
            let entry = cursor
                .slots
                .consume(&short, Some(&mut cursor.names))
                .unwrap();
            assert_eq!(entry.name.as_bytes(), alias);
            assert_eq!(entry.long_name(), None);
        }
    }

    #[test]
    fn lists_fragmented_root_and_nested_aliases() {
        for start in [0, START] {
            let mut disk = Disk::new(start);
            let mut fs = Fat32::mount(&mut disk).unwrap();
            let mut dir = fs.read_dir("/").unwrap();
            let empty = dir.next_entry().unwrap().unwrap();
            assert!(!empty.is_dir());
            assert_eq!(empty.name.as_bytes(), b"EMPTY      ");
            let music = dir.next_entry().unwrap().unwrap();
            assert_eq!(music.name.as_bytes(), b"MUSIC      ");
            assert!(music.is_dir());
            assert_eq!(dir.next_entry(), Ok(None));
            assert_eq!(dir.next_entry(), Ok(None));
            let mut dir = fs.read_dir("music").unwrap();
            let song = dir.next_entry().unwrap().unwrap();
            assert_eq!(song.name.as_bytes(), b"TRACK~1 WAV");
            assert_eq!(song.size, 2444);
            assert_eq!(song.attributes, 0x21);
            assert_eq!(dir.next_entry(), Ok(None));
            assert_eq!(fs.open("ghost.wav").err(), Some(Error::NotFound));
            assert_eq!(fs.open("music").err(), Some(Error::IsDirectory));
            assert_eq!(fs.read_dir("empty").err(), Some(Error::NotDirectory));
            let mut f = fs.open("empty").unwrap();
            assert_eq!(f.byte_len(), 0);
            assert_eq!(f.read_at(0, &mut [0]), Ok(0));
        }
    }

    #[test]
    fn rejects_ambiguous_or_invalid_paths() {
        let mut disk = Disk::new(0);
        let mut fs = Fat32::mount(&mut disk).unwrap();
        for name in [
            "",
            "/",
            ".",
            "..",
            "//empty",
            "music/",
            "music//a",
            "a.b.c",
            "a.",
            ".a",
            "a bc",
            "x?",
            "a\\b",
            "é",
            "123456789",
            "a.1234",
        ] {
            assert_eq!(fs.open(name).err(), Some(Error::InvalidName), "{name}");
        }
    }

    #[test]
    fn random_reads_cross_boundaries_and_leave_the_tail_alone() {
        let mut disk = Disk::new(START);
        disk.audio();
        let mut fs = Fat32::mount(&mut disk).unwrap();
        let mut file = fs.open(TRACK).unwrap();
        let mut buf = [0x55; 12];
        assert_eq!(file.read_at(2440, &mut buf), Ok(4));
        assert_eq!(&buf[4..], &[0x55; 8]);
        assert_eq!(word(&buf, 0), 599);
        assert_eq!(file.read_at(1023, &mut buf), Ok(12));
        assert_eq!(word(&buf, 1), 245);
        assert_eq!(file.read_at(510, &mut buf), Ok(12));
        assert_eq!(word(&buf, 2), 117);
        assert_eq!(file.read_at(0, &mut buf), Ok(12));
        assert_eq!(&buf[..4], b"RIFF");
        assert_eq!(file.read_at(2444, &mut buf), Ok(0));
        assert_eq!(file.read_at(u64::MAX, &mut buf), Ok(0));
        assert_eq!(file.read_at(500, &mut []), Ok(0));
    }

    #[test]
    fn adjacent_reads_share_a_sector_and_failed_eviction_invalidates_it() {
        let mut disk = Disk::new(0);
        disk.audio();
        let mut fs = Fat32::mount(&mut disk).unwrap();
        let mut file = fs.open(TRACK).unwrap();
        let before = file.volume.disk.reads;
        let mut header = [0; 4];
        file.read_at(0, &mut header).unwrap();
        file.read_at(8, &mut header).unwrap();
        assert_eq!(&header, b"WAVE");
        assert_eq!(file.volume.disk.reads, before + 1);
        file.volume.disk.fail = Some(file.volume.cached.unwrap() + 1);
        assert!(file.read_at(512, &mut header).is_err());
        file.read_at(0, &mut header).unwrap();
        assert_eq!(&header, b"RIFF");
        assert_eq!(file.volume.disk.reads, before + 3);
    }

    #[test]
    fn cached_file_read_rejects_removed_media() {
        let mut disk = Disk::new(0);
        disk.audio();
        let mut fs = Fat32::mount(&mut disk).unwrap();
        let mut file = fs.open(TRACK).unwrap();
        let mut header = [0; 4];
        assert_eq!(file.read_at(0, &mut header), Ok(4));
        assert_eq!(&header, b"RIFF");
        let reads = file.volume.disk.reads;
        file.volume.disk.removed = true;
        assert_eq!(file.read_at(8, &mut header), Err(Error::Device(u64::MAX)));
        assert_eq!(&header, b"RIFF");
        assert_eq!(file.volume.disk.reads, reads);
        assert_eq!(file.volume.cached, None);
    }

    #[test]
    fn cached_directory_read_rejects_removed_media() {
        let mut disk = Disk::new(0);
        disk.slot(3, 1, b"OTHER   WAV", 0, FILE, 2444);
        let mut fs = Fat32::mount(&mut disk).unwrap();
        let mut dir = fs.read_dir("music").unwrap();
        assert!(dir.next_entry().unwrap().is_some());
        let reads = dir.volume.disk.reads;
        dir.volume.disk.removed = true;
        assert_eq!(dir.next_entry(), Err(Error::Device(u64::MAX)));
        assert_eq!(dir.volume.disk.reads, reads);
        assert_eq!(dir.volume.cached, None);
    }

    #[test]
    fn wav_through_fragmented_file_retries_after_io_failure() {
        let mut disk = Disk::new(0);
        disk.audio();
        let failed = disk.data(4);
        disk.fail = Some(failed);
        let mut fs = Fat32::mount(&mut disk).unwrap();
        let mut file = fs.open(TRACK).unwrap();
        let mut reader = WavReader::open(&mut file).unwrap();
        let mut frames = [[0; 2]; 600];
        assert_eq!(
            reader.read_frames(&mut frames),
            Err(wav::Error::Source(Error::Device(failed)))
        );
        assert_eq!(reader.remaining_frames(), 600);
        assert_eq!(reader.read_frames(&mut frames), Ok(600));
        for (i, &frame) in frames.iter().enumerate() {
            assert_eq!(frame, [i as i16, !(i as i16)]);
        }
        assert_eq!(reader.read_frames(&mut frames), Ok(0));
    }

    #[test]
    fn malformed_partition_or_boot_stops_before_data() {
        for (i, value) in [(510, 0), (462, 1), (466, 0), (470 + 1, 0), (474 + 3, 0xff)] {
            let mut d = Disk::new(START);
            d.block(0)[i] = value;
            assert!(Fat32::mount(&mut d).is_err());
            assert_eq!(d.reads, 1);
        }
        let mut d = Disk::new(START);
        put32(d.block(0), 474, TOTAL - 1);
        assert_eq!(Fat32::mount(&mut d).err(), Some(Error::OutOfBounds));
        for (i, value) in [
            (12, 4),
            (13, 0),
            (13, 3),
            (13, 4),
            (14, 0),
            (16, 0),
            (16, 3),
            (17, 1),
            (19, 1),
            (22, 1),
            (35, 255),
            (37, 0),
            (40, 0x82),
            (42, 1),
            (44, 1),
            (47, 0x10),
            (511, 0),
        ] {
            let mut d = Disk::new(START);
            d.block(START)[i] = value;
            assert!(Fat32::mount(&mut d).is_err(), "offset {i}");
            assert_eq!(d.reads, 2);
        }
        let mut d = Disk::new(0);
        d.capacity = 0;
        assert_eq!(Fat32::mount(&mut d).err(), Some(Error::OutOfBounds));
        assert_eq!(d.reads, 0);
    }

    #[test]
    fn high_partition_lbas_and_last_complete_cluster() {
        let start = u64::from(u32::MAX - 10);
        let mut d = Disk::new(start);
        d.block(0)[466] = 0x0b;
        d.slot(3, 0, b"TRACK~1 WAV", 0, 70001, 1024);
        d.link(70001, EOC);
        d.block(d.data(70001) + 1)[511] = 42;
        let mut fs = Fat32::mount(&mut d).unwrap();
        let mut file = fs.open(TRACK).unwrap();
        let mut byte = [0];
        assert_eq!(file.read_at(1023, &mut byte), Ok(1));
        assert_eq!(byte, [42]);
    }

    #[test]
    fn invalid_links_and_lengths_fail_before_reading_audio() {
        for bad in [0, 1, 70002, 0x0fff_fff0, 0x0fff_fff6, 0x0fff_fff7] {
            let mut d = Disk::new(0);
            d.link(4, bad);
            let mut fs = Fat32::mount(&mut d).unwrap();
            assert_eq!(fs.open(TRACK).err(), Some(Error::InvalidCluster));
        }
        for (first, size) in [(FILE, 0), (FILE, 1024), (FILE, 3073), (FILE, u32::MAX)] {
            let mut d = Disk::new(0);
            d.slot(3, 0, b"TRACK~1 WAV", 0, first, size);
            let mut fs = Fat32::mount(&mut d).unwrap();
            assert_eq!(fs.open(TRACK).err(), Some(Error::ChainLength));
        }
        let mut d = Disk::new(0);
        d.slot(3, 0, b"TRACK~1 WAV", 0, 0, 1);
        let mut fs = Fat32::mount(&mut d).unwrap();
        assert_eq!(fs.open(TRACK).err(), Some(Error::InvalidCluster));
    }

    #[test]
    fn cycles_never_yield_duplicate_audio_or_entries() {
        for link in [FILE, 4, 137] {
            let mut d = Disk::new(0);
            d.link(137, link);
            let mut fs = Fat32::mount(&mut d).unwrap();
            assert!(matches!(
                fs.open(TRACK).err(),
                Some(Error::Cycle | Error::ChainLength)
            ));
        }
        let mut d = Disk::new(0);
        d.link(131, 6);
        d.link(6, 7);
        d.link(7, 8);
        d.link(8, 6);
        let mut fs = Fat32::mount(&mut d).unwrap();
        assert_eq!(fs.read_dir("").err(), Some(Error::Cycle));
        assert!(d.reads < 12);
    }

    #[test]
    fn failed_fat_transfer_invalidates_cache_and_directory_can_retry() {
        let mut d = Disk::new(0);
        d.fail = Some(d.fat(131));
        let mut fs = Fat32::mount(&mut d).unwrap();
        assert!(matches!(fs.read_dir("").err(), Some(Error::Device(_))));
        let failed = fs.disk.data(131);
        fs.disk.fail = Some(failed);
        let mut dir = fs.read_dir("").unwrap();
        assert!(dir.next_entry().unwrap().is_some());
        assert_eq!(dir.next_entry(), Err(Error::Device(failed)));
        assert!(dir.next_entry().unwrap().unwrap().is_dir());
    }

    #[test]
    fn full_directory_ends_at_eoc_and_oversized_directory_is_rejected() {
        let mut d = Disk::new(0);
        d.block(d.data(131)).fill(0xe5);
        d.block(d.data(131) + 1).fill(0xe5);
        let mut fs = Fat32::mount(&mut d).unwrap();
        let mut dir = fs.read_dir("").unwrap();
        assert!(dir.next_entry().unwrap().is_some());
        assert_eq!(dir.next_entry(), Ok(None));

        // A 64 KiB cluster holds 2048 slots, so 32 clusters fill the limit.
        d.capacity = u64::from(OVERHEAD + 70000 * 128);
        let b = d.block(0);
        b[13] = 128;
        put32(b, 32, OVERHEAD + 70000 * 128);
        for c in ROOT..ROOT + 32 {
            d.link(c, c + 1);
        }
        let mut fs = Fat32::mount(&mut d).unwrap();
        assert_eq!(fs.read_dir("").err(), Some(Error::DirectoryTooLarge));
    }

    #[test]
    fn minimal_fat32_geometry_and_ambiguous_sector_zero() {
        let mut d = Disk::new(0);
        let b = d.block(0);
        b[13] = 1;
        b[16] = 1;
        put16(b, 40, 0);
        put32(b, 36, 512);
        put32(b, 32, 32 + 512 + 65525);
        b[450] = 0x0b;
        assert!(Fat32::mount(&mut d).is_ok());
        put32(d.block(0), 454, 12);
        put32(d.block(0), 458, 90000);
        assert_eq!(Fat32::mount(&mut d).err(), Some(Error::InvalidPartition));
        d.block(0)[450] = 0;
        put32(d.block(0), 32, 32 + 512 + 65524);
        assert_eq!(Fat32::mount(&mut d).err(), Some(Error::InvalidBootSector));
        put32(d.block(0), 32, 32 + 512 + 65535);
        // The FAT needs two extra entries, even though 65535 < 512 * 128.
        assert_eq!(Fat32::mount(&mut d).err(), Some(Error::InvalidBootSector));
    }

    #[test]
    fn maximum_file_size_with_one_fat_and_large_clusters() {
        // Generate the FAT on demand. Cluster 2 is the root, followed by a
        // 65536-cluster file with exactly one byte of slack at its end.
        struct LargeDisk(usize);
        const DATA: u64 = 32 + 513;
        impl BlockDevice for LargeDisk {
            type Error = ();
            fn sectors(&self) -> u64 {
                DATA + 65537 * 128
            }
            fn read_sector(&mut self, lba: u64, b: &mut Sector) -> Result<(), ()> {
                self.0 += 1;
                b.fill(0);
                match lba {
                    0 => {
                        put16(b, 510, 0xaa55);
                        put16(b, 11, 512);
                        b[13] = 128;
                        put16(b, 14, 32);
                        b[16] = 1;
                        put32(b, 32, self.sectors() as u32);
                        put32(b, 36, 513);
                        put32(b, 44, 2);
                    }
                    32..DATA => {
                        for i in 0..128 {
                            let c = (lba as u32 - 32) * 128 + i;
                            put32(
                                b,
                                i as usize * 4,
                                if c == 2 || c == 65538 { EOC } else { c + 1 },
                            );
                        }
                    }
                    DATA => {
                        b[..11].copy_from_slice(b"LARGE   BIN");
                        put16(b, 26, 3);
                        put32(b, 28, u32::MAX);
                    }
                    _ => {
                        assert_eq!(lba, self.sectors() - 1);
                        b[510] = 99;
                    }
                }
                Ok(())
            }
        }
        let mut disk = LargeDisk(0);
        let mut fs = Fat32::mount(&mut disk).unwrap();
        let mut file = fs.open("large.bin").unwrap();
        let mut tail = [1; 2];
        assert_eq!(file.read_at(u64::from(u32::MAX) - 1, &mut tail), Ok(1));
        assert_eq!(tail, [99, 1]);
        // Two file FAT walks plus boot, root FAT, root data and final data.
        assert_eq!(disk.0, 2 * 513 + 4);
    }
}
