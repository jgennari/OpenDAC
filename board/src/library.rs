//! Fixed-size FAT music browser and streaming host for the shared UI.
//! See docs/firmware/board-library.md for the event loop and memory limits.

use crate::{
    fat::{self, BlockDevice, Fat32, File, ShortName},
    wav::{self, WavReader},
};
use opendac::ui::{Directory, MusicCommand, Transport, Ui};

pub const MAX_ENTRIES: usize = 64;
pub const MAX_DEPTH: usize = 8;

#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    Fat(fat::Error<E>),
    Wav(wav::Error<fat::Error<E>>),
    StreamMissing,
}

// NUL padding sorts prefixes before longer names. FAT accepts ASCII only.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Name([u8; 12]);

impl Name {
    pub const EMPTY: Self = Self([0; 12]);
    fn new(name: ShortName) -> Self {
        let raw = name.as_bytes();
        let mut bytes = [0; 12];
        let base = raw[..8].iter().take_while(|&&b| b != b' ').count();
        bytes[..base].copy_from_slice(&raw[..base]);
        let ext = raw[8..].iter().take_while(|&&b| b != b' ').count();
        if ext > 0 {
            bytes[base] = b'.';
            bytes[base + 1..base + 1 + ext].copy_from_slice(&raw[8..8 + ext]);
        }
        Self(bytes)
    }

    pub fn text(&self) -> &str {
        core::str::from_utf8(&self.0)
            .unwrap()
            .trim_end_matches('\0')
    }
}

pub struct Library {
    names: [Name; MAX_ENTRIES],
    len: usize,
    // Each component includes its leading slash. Reserve one extra for a track.
    path: [u8; 13 * (MAX_DEPTH + 1)],
    end: usize,
    parents: [(u8, u8); MAX_DEPTH + 1],
    depth: usize,
}

impl Library {
    pub const EMPTY: Self = Self {
        names: [Name([0; 12]); MAX_ENTRIES],
        len: 0,
        path: [0; 13 * (MAX_DEPTH + 1)],
        end: 0,
        parents: [(0, 0); MAX_DEPTH + 1],
        depth: 0,
    };

    /// Open the root silently. A failed mount must be handled by the caller.
    pub fn open<D: BlockDevice>(
        volume: &mut Fat32<'_, D>,
        ui: &mut Ui,
    ) -> Result<Self, Error<D::Error>> {
        let mut library = Self::EMPTY;
        library.open_root(volume, ui)?;
        Ok(library)
    }

    /// Reuse caller-owned browser memory, including on media change. Only
    /// populated entries, path components and parent indices may be read.
    pub fn open_root<D: BlockDevice>(
        &mut self,
        volume: &mut Fat32<'_, D>,
        ui: &mut Ui,
    ) -> Result<(), Error<D::Error>> {
        self.depth = 0;
        self.end = 0;
        ui.open_music(Directory::Missing);
        self.load(volume, ui, 0)
    }

    pub fn title(&self, ui: &Ui) -> &str {
        self.names[..self.len]
            .get(ui.music_index())
            .map_or("", Name::text)
    }

    fn append(&mut self, index: usize) -> usize {
        let name = self.names[index].text().as_bytes();
        let end = self.end + 1 + name.len();
        self.path[self.end] = b'/';
        self.path[self.end + 1..end].copy_from_slice(name);
        end
    }

    fn scan<D: BlockDevice>(
        &mut self,
        volume: &mut Fat32<'_, D>,
    ) -> Result<Directory, fat::Error<D::Error>> {
        let path = core::str::from_utf8(&self.path[..self.end]).unwrap();
        let mut folders = 0;
        volume.visit_short_dir(path, |entry| {
            if !entry.is_dir() && &entry.name.as_bytes()[8..] != b"WAV" {
                return Ok(true);
            }
            if self.len == MAX_ENTRIES {
                return Err(fat::Error::DirectoryTooLarge);
            }
            self.names[self.len] = Name::new(entry.name);
            if entry.is_dir() {
                self.names.swap(folders, self.len);
                folders += 1;
            }
            self.len += 1;
            Ok(true)
        })?;
        self.names[..folders].sort_unstable();
        self.names[folders..self.len].sort_unstable();
        Ok(Directory::Loaded {
            folders: folders as u16,
            tracks: (self.len - folders) as u16,
        })
    }

    fn load<D: BlockDevice>(
        &mut self,
        volume: &mut Fat32<'_, D>,
        ui: &mut Ui,
        cursor: usize,
    ) -> Result<(), Error<D::Error>> {
        self.len = 0;
        let nested = self.depth != 0;
        match self.scan(volume) {
            Ok(directory) => ui.set_directory(directory, nested, cursor),
            Err(e) => {
                self.len = 0;
                if matches!(e, fat::Error::DirectoryTooLarge) {
                    ui.set_directory(Directory::TooLarge, nested, 0);
                } else {
                    ui.set_directory(Directory::Unreadable, nested, 0);
                    return Err(Error::Fat(e));
                }
            }
        }
        Ok(())
    }

    /// Consume one UI command when there is no active stream.
    pub fn handle<'v, 'a, D: BlockDevice>(
        &mut self,
        volume: &'v mut Fat32<'a, D>,
        ui: &mut Ui,
    ) -> Result<Option<Stream<'v, 'a, D>>, Error<D::Error>> {
        use MusicCommand::*;
        match ui.take_music() {
            Some(Enter(i)) if i < self.len => {
                self.parents[self.depth] = (self.end as u8, i as u8);
                self.depth += 1;
                if self.depth > MAX_DEPTH {
                    // The extra cursor lets Back recover from the limit screen.
                    self.len = 0;
                    ui.set_directory(Directory::TooLarge, true, 0);
                } else {
                    self.end = self.append(i);
                    self.load(volume, ui, 0)?;
                }
            }
            Some(Up) if self.depth > 0 => {
                self.depth -= 1;
                let (end, cursor) = self.parents[self.depth];
                self.end = usize::from(end);
                self.load(volume, ui, usize::from(cursor))?;
            }
            Some(Start(i)) if i < self.len => {
                let end = self.append(i);
                let path = core::str::from_utf8(&self.path[..end]).unwrap();
                let reader = volume
                    .open(path)
                    .map_err(Error::Fat)
                    .and_then(|file| WavReader::open(file).map_err(Error::Wav))
                    .inspect_err(|_| ui.music_status(Transport::Failed))?;
                return Ok(Some(Stream {
                    reader,
                    index: i,
                    active: true,
                }));
            }
            Some(Pause | Resume | Start(_)) => {
                ui.music_status(Transport::Failed);
                return Err(Error::StreamMissing);
            }
            _ => {}
        }
        Ok(None)
    }
}

/// Owns a forward FAT cursor borrowing the caller's mounted volume.
pub struct Stream<'v, 'a, D> {
    reader: WavReader<File<'v, 'a, D>>,
    index: usize,
    active: bool,
}

impl<D: BlockDevice> Stream<'_, '_, D> {
    /// False means release this stream and pass the pending command to Library.
    #[must_use]
    pub fn handle(&mut self, ui: &mut Ui) -> bool {
        if !self.active {
            return false;
        }
        if ui.asleep() {
            ui.music_status(Transport::Ready);
            self.active = false;
            return false;
        }
        if ui.music_index() != self.index
            || !matches!(ui.transport(), Some(Transport::Playing | Transport::Paused))
        {
            self.active = false;
            return false;
        }
        // Only Pause and Resume retain the same active track.
        ui.take_music();
        true
    }

    /// Return valid frames. Silence the entire block on error or inactivity.
    pub fn read_frames(
        &mut self,
        ui: &mut Ui,
        dst: &mut [[i16; 2]],
    ) -> Result<usize, Error<D::Error>> {
        if !self.handle(ui) || ui.transport() != Some(Transport::Playing) {
            dst.fill([0; 2]);
            return Ok(0);
        }
        match self.reader.read_frames(dst) {
            Ok(n) => {
                dst[n..].fill([0; 2]);
                if self.reader.remaining_frames() == 0 {
                    self.active = false;
                    ui.music_status(Transport::Finished);
                }
                Ok(n)
            }
            Err(e) => {
                self.active = false;
                dst.fill([0; 2]);
                ui.music_status(Transport::Failed);
                Err(Error::Wav(e))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opendac::ui::Event::*;

    // Sparse superfloppy. Root is cluster 2, folder 3, stereo file 4 -> 5.
    struct Disk {
        sectors: [[u8; 512]; 5],

        extra: usize,
    }

    fn slot(dst: &mut [u8], name: &[u8; 11], cluster: u16, size: u32) {
        dst[..11].copy_from_slice(name);
        dst[11] = if size == 0 { 16 } else { 32 };
        dst[26..28].copy_from_slice(&cluster.to_le_bytes());
        dst[28..32].copy_from_slice(&size.to_le_bytes());
    }

    impl Disk {
        fn new() -> Self {
            let mut sectors = [[0; 512]; 5];
            let [fat, root, folder, wave, tail] = &mut sectors;
            fat[8..24].fill(255);
            fat[16..20].copy_from_slice(&5u32.to_le_bytes());
            slot(root, b"Z       WAV", 4, 564);
            slot(&mut root[32..], b"M       TXT", 4, 564);
            slot(&mut root[64..], b"TWO     FOL", 3, 0);
            slot(&mut root[96..], b"ONE        ", 3, 0);
            slot(&mut root[128..], b"a       wav", 4, 564);
            slot(folder, b"LOOP       ", 3, 0);
            slot(&mut folder[32..], b"SONG    WAV", 4, 564);
            wave[..44].copy_from_slice(b"RIFF\x2c\x02\0\0WAVEfmt \x10\0\0\0\x01\0\x02\0\x80\xbb\0\0\0\xee\x02\0\x04\0\x10\0data\x08\x02\0\0");
            wave[44..52].copy_from_slice(&[1, 0, 2, 0, 3, 0, 4, 0]);
            tail[48..52].copy_from_slice(&[5, 0, 6, 0]);
            Self { sectors, extra: 0 }
        }
    }

    impl BlockDevice for Disk {
        type Error = ();
        fn sectors(&self) -> u64 {
            66038
        }
        fn read_sector(&mut self, lba: u64, out: &mut [u8; 512]) -> Result<(), ()> {
            out.fill(0);
            match lba {
                0 => {
                    out[11..17].copy_from_slice(&[0, 2, 1, 1, 0, 1]);
                    out[32..36].copy_from_slice(&(self.sectors() as u32).to_le_bytes());
                    out[36..40].copy_from_slice(&512u32.to_le_bytes());
                    out[44] = 2;
                    out[510..].copy_from_slice(&[85, 170]);
                }
                1 => *out = self.sectors[0],
                513..=516 if self.extra == 0 => *out = self.sectors[(lba - 512) as usize],
                513..=517 if self.extra != 0 => {
                    for (i, dst) in out.chunks_exact_mut(32).enumerate() {
                        let n = (lba - 513) as usize * 16 + i;
                        if n >= self.extra {
                            break;
                        }
                        slot(dst, b"A00     WAV", 4, 564);
                        dst[1] += (n / 10) as u8;
                        dst[2] += (n % 10) as u8;
                    }
                }
                _ => return Err(()),
            }
            Ok(())
        }
    }

    #[test]
    fn sorted_filtered_and_restores_cursor_even_at_depth_limit() {
        assert!(core::mem::size_of::<Library>() <= 1024);
        let mut disk = Disk::new();
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let mut ui = Ui::default();
        let mut lib = Library::open(&mut volume, &mut ui).unwrap();
        for title in ["ONE", "TWO.FOL", "A.WAV", "Z.WAV", "Z.WAV"] {
            assert_eq!(lib.title(&ui), title);
            ui.input(Next);
        }
        ui.input(Rotate(-2));
        for _ in 0..MAX_DEPTH {
            ui.input(Select);
            lib.handle(&mut volume, &mut ui).unwrap();
            assert_eq!(lib.title(&ui), "LOOP");
        }
        ui.input(Select);
        lib.handle(&mut volume, &mut ui).unwrap();
        assert_eq!(lib.title(&ui), "");
        for _ in 0..=MAX_DEPTH {
            ui.input(Back);
            lib.handle(&mut volume, &mut ui).unwrap();
        }
        assert_eq!(lib.title(&ui), "TWO.FOL");
        assert_eq!(ui.music_index(), 1);
    }

    #[test]
    fn directory_capacity_is_all_or_nothing() {
        for count in [MAX_ENTRIES, MAX_ENTRIES + 1] {
            let mut disk = Disk::new();
            disk.extra = count;
            for i in 2..6 {
                disk.sectors[0][4 * i..4 * i + 4].copy_from_slice(&(i as u32 + 1).to_le_bytes());
            }
            disk.sectors[0][24..28].fill(255);
            let mut volume = Fat32::mount(&mut disk).unwrap();
            let mut ui = Ui::default();
            let lib = Library::open(&mut volume, &mut ui).unwrap();
            ui.input(Rotate(100));
            assert_eq!(
                lib.title(&ui),
                if count == MAX_ENTRIES { "A63.WAV" } else { "" }
            );
        }
    }

    #[test]
    fn pause_resume_finish_replay_switch_stop() {
        let mut disk = Disk::new();
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let mut ui = Ui::default();
        let mut lib = Library::open(&mut volume, &mut ui).unwrap();
        ui.input(Rotate(2));
        ui.input(Play);
        let mut stream = lib.handle(&mut volume, &mut ui).unwrap().unwrap();
        let mut frames = [[-1; 2]; 131];
        assert_eq!(stream.read_frames(&mut ui, &mut frames[..1]), Ok(1));
        assert_eq!(frames[0], [1, 2]);
        ui.input(Play);
        assert!(stream.handle(&mut ui));
        assert_eq!(stream.read_frames(&mut ui, &mut frames), Ok(0));
        assert_eq!(frames, [[0; 2]; 131]);
        ui.input(Play);
        assert!(stream.handle(&mut ui));
        frames.fill([-1; 2]);
        assert_eq!(stream.read_frames(&mut ui, &mut frames), Ok(129));
        assert_eq!(frames[0], [3, 4]);
        assert_eq!(frames[128..], [[5, 6], [0, 0], [0, 0]]);
        assert_eq!(ui.transport(), Some(Transport::Finished));
        ui.input(Play);
        assert!(!stream.handle(&mut ui));
        let mut stream = lib.handle(&mut volume, &mut ui).unwrap().unwrap();
        ui.input(Next);
        assert!(!stream.handle(&mut ui));
        assert_eq!(lib.title(&ui), "Z.WAV");
        let mut stream = lib.handle(&mut volume, &mut ui).unwrap().unwrap();
        ui.input(Back);
        assert!(!stream.handle(&mut ui));
        assert_eq!(stream.read_frames(&mut ui, &mut frames), Ok(0));
        assert_eq!(frames, [[0; 2]; 131]);
        assert!(lib.handle(&mut volume, &mut ui).unwrap().is_none());
        assert_eq!(ui.transport(), None);
    }

    #[test]
    fn failed_directory_and_bad_header_leave_no_stale_selection_or_audio() {
        let mut disk = Disk::new();
        disk.sectors[1][26 + 96] = 0;
        disk.sectors[3][0] = 0;
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let mut ui = Ui::default();
        let mut lib = Library::open(&mut volume, &mut ui).unwrap();
        ui.input(Select);
        assert!(matches!(
            lib.handle(&mut volume, &mut ui),
            Err(Error::Fat(fat::Error::InvalidCluster))
        ));
        assert_eq!(lib.title(&ui), "");
        ui.input(Back);
        lib.handle(&mut volume, &mut ui).unwrap();
        ui.input(Rotate(2));
        ui.input(Play);
        assert!(matches!(
            lib.handle(&mut volume, &mut ui),
            Err(Error::Wav(wav::Error::InvalidRiff))
        ));
        assert_eq!(ui.transport(), Some(Transport::Failed));
    }

    #[test]
    fn failed_second_chunk_erases_decoded_prefix() {
        let mut disk = Disk::new();
        // Extend A.WAV into a missing third sector. The first 128 frames
        // decode successfully before the next request reaches LBA 517.
        let [fat, root, _, wave, _] = &mut disk.sectors;
        fat[20..24].copy_from_slice(&6u32.to_le_bytes());
        fat[24..28].fill(255);
        slot(&mut root[128..], b"A       WAV", 4, 1068);
        wave[4..8].copy_from_slice(&1060u32.to_le_bytes());
        wave[40..44].copy_from_slice(&1024u32.to_le_bytes());
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let mut ui = Ui::default();
        let mut lib = Library::open(&mut volume, &mut ui).unwrap();
        ui.input(Rotate(2));
        ui.input(Play);
        let mut stream = lib.handle(&mut volume, &mut ui).unwrap().unwrap();
        let mut frames = [[-1; 2]; 256];
        assert!(stream.read_frames(&mut ui, &mut frames).is_err());
        assert_eq!(frames, [[0; 2]; 256]);
        assert_eq!(ui.transport(), Some(Transport::Failed));
    }
}

mod player;
pub mod highram;
pub use player::{
    Background, CatalogScan, CatalogView, Compact, DirectoryOwner, DirectoryWork, Folder,
    FolderPath, FolderPlace, Folders, INDEX_TEXT_BYTES, INDEX_TRACKS, IndexProgress, PAGE_ENTRIES,
    Player, Refill, Service,
};

#[cfg(feature = "player")]
pub use player::Storage as CatalogStorage;
