use opendac::{
    metadata::{Album, Index, IndexError, InfoReader, PathId, Tags, Track},
    ui::{Directory, LibraryCommand, LibraryView, MusicCommand, Transport, Ui},
};

use crate::{
    fat::{
        self, BlockDevice, DirectoryCursor, DirectoryStep, Entry, FileCursor, FileStep, OwnedFat32,
    },
    wav::{self, Header, PcmRange, WavReader},
};

use super::{Error, MAX_DEPTH, Name};

pub const PAGE_ENTRIES: usize = 8;
pub const INDEX_TRACKS: usize = 32;
pub const INDEX_TEXT_BYTES: usize = 2048;
const ROOT: PathId = PathId(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Idle,
    /// Drop queued output on Stop, replacement, or media failure.
    Flush,
    /// Drop the volume and attempt a new mount.
    Remount,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refill {
    /// No PCM is ready. The caller must not queue this buffer.
    Pending,
    /// The zero-padded block is ready. The last block must drain before EOF.
    Frames { count: usize, last: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Background {
    Idle,
    Browser,
    Index,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IndexProgress {
    pub tracks: usize,
    pub folders: u32,
    pub complete: bool,
    pub full: bool,
    pub skipped: u32,
}

#[derive(Clone, Copy)]
struct Source {
    id: PathId,
    entry: Entry,
}

impl Source {
    fn new(parent: PathId, entry: Entry) -> Self {
        let mut identity = [0; 19];
        identity[..8].copy_from_slice(&parent.0.to_le_bytes());
        identity[8..].copy_from_slice(entry.name.as_bytes());
        Self {
            id: PathId::from_bytes(&identity),
            entry,
        }
    }

    fn title<'a>(&'a self, alias: &'a Name) -> &'a str {
        self.entry.long_name().unwrap_or_else(|| alias.text())
    }
}

fn visible_entry(entry: Entry, flac: bool) -> bool {
    let music = entry.is_dir() || playable(entry) || flac && flac_entry(entry);
    #[cfg(feature = "player")]
    let music = music || flac && mp3_entry(entry);
    music && entry.attributes & 6 == 0 && !entry.long_name().is_some_and(|s| s.starts_with('.'))
}

fn flac_entry(entry: Entry) -> bool {
    !entry.is_dir()
        && (&entry.name.as_bytes()[8..] == b"FLA"
            || entry.long_name().is_some_and(|name| {
                name.rsplit_once('.')
                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("flac"))
            }))
}

#[cfg(feature = "player")]
fn mp3_entry(entry: Entry) -> bool {
    !entry.is_dir()
        && (&entry.name.as_bytes()[8..] == b"MP3"
            || entry.long_name().is_some_and(|name| {
                name.rsplit_once('.')
                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("mp3"))
            }))
}

fn playable(entry: Entry) -> bool {
    &entry.name.as_bytes()[8..] == b"WAV" && !entry.is_dir()
}

#[derive(Clone, Copy)]
pub struct FolderPlace {
    // A breadcrumb needs only the cluster and the short alias for path IDs.
    // Avoid retaining a full long-name buffer at every depth.
    dir: Option<(u32, fat::ShortName)>,
    page: u16,
    selected: usize,
    list: u32,
}

impl FolderPlace {
    pub const ROOT: Self = Self {
        dir: None,
        page: 0,
        selected: 0,
        list: 0,
    };

    fn directory(self) -> Option<Entry> {
        self.dir.map(|(first, name)| {
            let mut entry = Entry::from_directory(first);
            entry.name = name;
            entry
        })
    }

    fn cursor<D: BlockDevice>(
        self,
        volume: &OwnedFat32<D>,
    ) -> Result<DirectoryCursor, fat::Error<D::Error>> {
        self.directory().map_or_else(
            || Ok(volume.root_cursor()),
            |entry| volume.directory_cursor(entry),
        )
    }
}

#[derive(Clone, Copy)]
pub struct FolderPath {
    pub place: FolderPlace,
    pub parents: [FolderPlace; MAX_DEPTH],
    pub depth: usize,
}

impl FolderPath {
    pub const ROOT: Self = Self {
        place: FolderPlace::ROOT,
        parents: [FolderPlace::ROOT; MAX_DEPTH],
        depth: 0,
    };

    fn id(&self) -> PathId {
        self.parents[..self.depth]
            .iter()
            .chain(core::iter::once(&self.place))
            .filter_map(|place| place.directory())
            .fold(ROOT, |parent, entry| Source::new(parent, entry).id)
    }
}

pub struct Folder {
    pub path: FolderPath,
    pub skip: usize,
    pub entries: [Option<Entry>; PAGE_ENTRIES],
    pub aliases: [Name; PAGE_ENTRIES],
    #[cfg(feature = "player")]
    pub captions: [[u8; 41]; PAGE_ENTRIES],
    pub len: usize,
    pub folders: usize,
    pub next: Option<Entry>,
    pub end: bool,
    pub depth_limit: bool,
    pub status: Directory,
}

impl Folder {
    const EMPTY: Self = Self {
        path: FolderPath::ROOT,
        skip: 0,
        entries: [None; PAGE_ENTRIES],
        aliases: [Name([0; 12]); PAGE_ENTRIES],
        #[cfg(feature = "player")]
        captions: [[0; 41]; PAGE_ENTRIES],
        len: 0,
        folders: 0,
        next: None,
        end: false,
        depth_limit: false,
        status: Directory::Missing,
    };

    fn clear_page(&mut self) {
        self.entries = [None; PAGE_ENTRIES];
        self.len = 0;
        self.folders = 0;
        self.next = None;
        self.end = false;
        self.depth_limit = false;
        self.status = Directory::Loaded {
            folders: 0,
            tracks: 0,
        };
    }

    fn insert(&mut self, entry: Entry) {
        // Maintain the UI's folders-first layout without reordering the
        // already discovered folders or tracks inside their groups.
        let index = if entry.is_dir() {
            self.folders
        } else {
            self.len
        };
        // The page has at most eight entries. Shifting one pair at a time
        // keeps the small firmware from linking a general overlapping move.
        for row in (index..self.len).rev() {
            self.entries[row + 1] = self.entries[row];
            self.aliases[row + 1] = self.aliases[row];
        }
        self.entries[index] = Some(entry);
        self.aliases[index] = Name::new(entry.name);
        self.len += 1;
        self.folders += usize::from(entry.is_dir());
        self.status = Directory::Loaded {
            folders: self.folders as u16,
            tracks: (self.len - self.folders) as u16,
        };
    }

    fn poll<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        work: &mut DirectoryWork,
        flac: bool,
    ) -> Result<bool, fat::Error<D::Error>> {
        if self.end || self.next.is_some() || !matches!(self.status, Directory::Loaded { .. }) {
            return Ok(false);
        }
        if work.owner != DirectoryOwner::Folder {
            volume.begin_directory(&mut work.cursor, self.path.place.directory())?;
            work.owner = DirectoryOwner::Folder;
            self.skip = usize::from(self.path.place.page) * PAGE_ENTRIES + self.len;
        }
        let Some(cursor) = &mut work.cursor else {
            return Ok(false);
        };
        match volume.poll_dir(cursor)? {
            DirectoryStep::Entry(entry) if visible_entry(entry, flac) => {
                if self.skip > 0 {
                    self.skip -= 1;
                } else if self.len == PAGE_ENTRIES {
                    self.next = Some(entry);
                } else {
                    self.insert(entry);
                }
            }
            DirectoryStep::End => self.end = true,
            _ => {}
        }
        Ok(true)
    }

    fn source(&self, index: usize) -> Option<Entry> {
        self.entries.get(index).copied().flatten()
    }

    fn title(&self, index: usize) -> &str {
        self.entries
            .get(index)
            .and_then(Option::as_ref)
            .map_or("", |entry| {
                entry
                    .long_name()
                    .unwrap_or_else(|| self.aliases[index].text())
            })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DirectoryOwner {
    Idle,
    Folder,
    Catalog,
    Prefetch,
    Back,
}

pub struct DirectoryWork {
    pub owner: DirectoryOwner,
    pub cursor: Option<DirectoryCursor>,
}

impl DirectoryWork {
    const EMPTY: Self = Self {
        owner: DirectoryOwner::Idle,
        cursor: None,
    };
}

#[derive(Clone, Copy)]
struct FolderScan {
    id: PathId,
    seen: u32,
}

struct TagScan {
    source: Source,
    file: FileCursor,
    reader: InfoReader,
}

struct Catalog {
    index: Index<INDEX_TRACKS, INDEX_TEXT_BYTES>,
    files: [Option<FileCursor>; INDEX_TRACKS],
    ids: [PathId; INDEX_TRACKS],
    folders: [FolderScan; MAX_DEPTH + 1],
    replay_depth: usize,
    skip: u32,
    depth: usize,
    tag: Option<TagScan>,
    progress: IndexProgress,
}

impl Catalog {
    const EMPTY: Self = Self {
        index: Index::new(),
        files: [const { None }; INDEX_TRACKS],
        ids: [ROOT; INDEX_TRACKS],
        folders: [FolderScan { id: ROOT, seen: 0 }; MAX_DEPTH + 1],
        replay_depth: 0,
        skip: 0,
        depth: 0,
        tag: None,
        progress: IndexProgress {
            tracks: 0,
            folders: 0,
            complete: false,
            full: false,
            skipped: 0,
        },
    };

    fn slot(&self, id: PathId) -> Option<usize> {
        self.ids[..self.index.len()]
            .iter()
            .position(|&stored| stored == id)
    }

    fn insert(&mut self, source: Source, file: FileCursor, tags: Tags<'_>) {
        let alias = Name::new(source.entry.name);
        let index = self.index.len();
        match self.index.insert(source.id, source.title(&alias), tags) {
            Ok(()) => {
                self.ids[index] = source.id;
                self.files[index] = Some(file);
                self.progress.tracks += 1;
            }
            Err(IndexError::Full | IndexError::TextFull) => self.progress.full = true,
            Err(IndexError::DuplicatePath) => self.progress.skipped += 1,
        }
    }

    fn poll<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        work: &mut DirectoryWork,
    ) -> Result<bool, fat::Error<D::Error>> {
        if self.progress.complete || self.progress.full {
            return Ok(false);
        }
        if let Some(mut tag) = self.tag.take() {
            // The INFO parser's callback is invoked at most once per step.
            // A FAT link can require a retry at the same parser offset.
            enum TagError<E> {
                Pending,
                Fat(fat::Error<E>),
            }
            let result = tag.reader.step(|offset, bytes| {
                match volume.poll_file(&mut tag.file, offset, bytes) {
                    Ok(FileStep::Pending) => Err(TagError::Pending),
                    Ok(FileStep::Read(n)) => Ok(n),
                    Err(error) => Err(TagError::Fat(error)),
                }
            });
            match result {
                Ok(false) | Err(opendac::metadata::InfoError::Source(TagError::Pending)) => {
                    self.tag = Some(tag);
                }
                Ok(true) => {
                    let tags = tag
                        .reader
                        .info()
                        .map(|info| info.tags())
                        .unwrap_or_default();
                    self.insert(tag.source, tag.file, tags);
                }
                Err(opendac::metadata::InfoError::Source(TagError::Fat(
                    error @ fat::Error::Device(_),
                ))) => return Err(error),
                Err(_) => {
                    self.insert(tag.source, tag.file, Tags::default());
                    self.progress.skipped += 1;
                }
            }
            return Ok(true);
        }
        if work.owner != DirectoryOwner::Catalog {
            self.replay_from_root(volume, work);
        }
        let cursor = work.cursor.as_mut().ok_or(fat::Error::NotFound)?;
        let step = volume.poll_dir(cursor);
        if self.replay_depth < self.depth {
            let seen = self.folders[self.replay_depth].seen;
            match step? {
                DirectoryStep::Entry(entry) => {
                    self.skip += 1;
                    if self.skip == seen {
                        let child = Source::new(self.folders[self.replay_depth].id, entry);
                        if child.id != self.folders[self.replay_depth + 1].id {
                            return Err(fat::Error::NotFound);
                        }
                        work.cursor = Some(volume.directory_cursor(entry)?);
                        self.replay_depth += 1;
                        self.skip = if self.replay_depth == self.depth {
                            self.folders[self.depth].seen
                        } else {
                            0
                        };
                    }
                }
                DirectoryStep::Pending => {}
                DirectoryStep::End => return Err(fat::Error::NotFound),
            }
            return Ok(true);
        }
        let folder = &mut self.folders[self.depth];
        match step {
            Ok(DirectoryStep::Entry(_)) if self.skip > 0 => self.skip -= 1,
            Ok(DirectoryStep::Entry(entry)) => {
                folder.seen += 1;
                let source = Source::new(folder.id, entry);
                if entry.is_dir() {
                    if self.depth < MAX_DEPTH
                        && let Ok(cursor) = volume.directory_cursor(entry)
                    {
                        self.depth += 1;
                        self.folders[self.depth] = FolderScan {
                            id: source.id,
                            seen: 0,
                        };
                        work.cursor = Some(cursor);
                        self.replay_depth = self.depth;
                        self.progress.folders += 1;
                    } else {
                        self.progress.skipped += 1;
                    }
                } else if playable(entry) && self.index.len() == INDEX_TRACKS {
                    self.progress.full = true;
                } else if playable(entry) {
                    match volume.file_cursor(entry) {
                        Ok(file) => {
                            self.tag = Some(TagScan {
                                source,
                                file,
                                reader: InfoReader::new(entry.size.into()),
                            });
                        }
                        Err(_) => self.progress.skipped += 1,
                    }
                }
            }
            Ok(DirectoryStep::Pending) => {}
            Err(error @ fat::Error::Device(_)) => return Err(error),
            result => {
                if result.is_err() {
                    self.progress.skipped += 1;
                }
                if self.depth > 0 {
                    self.depth -= 1;
                    // Rebuild the parent cursor one poll at a time from the
                    // ordinal of each child directory in its parent.
                    self.replay_from_root(volume, work);
                } else {
                    *work = DirectoryWork::EMPTY;
                    self.progress.complete = true;
                }
            }
        }
        Ok(true)
    }

    fn replay_from_root<D: BlockDevice>(
        &mut self,
        volume: &OwnedFat32<D>,
        work: &mut DirectoryWork,
    ) {
        work.cursor = Some(volume.root_cursor());
        work.owner = DirectoryOwner::Catalog;
        self.replay_depth = 0;
        self.skip = if self.depth == 0 {
            self.folders[0].seen
        } else {
            0
        };
    }
}

#[derive(Clone, Copy)]
enum MetaList {
    Artists,
    ArtistAlbums(PathId),
    Albums,
    AlbumTracks { album: PathId, from_artist: bool },
    Tracks,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Row<'a> {
    Artist(&'a str),
    Album(Album<'a>),
    Track(Track<'a>),
}

impl MetaList {
    fn nested(self) -> bool {
        matches!(self, Self::ArtistAlbums(_) | Self::AlbumTracks { .. })
    }

    fn visit<'a>(self, catalog: &'a Catalog, mut visit: impl FnMut(Row<'a>) -> bool) {
        let index = &catalog.index;
        match self {
            Self::Artists => index
                .artists()
                .find(|artist| visit(Row::Artist(artist)))
                .is_some(),
            Self::ArtistAlbums(id) => index.track(id).is_some_and(|track| {
                index
                    .artist_albums(track.album.artist)
                    .any(|album| visit(Row::Album(album)))
            }),
            Self::Albums => index.albums().any(|album| visit(Row::Album(album))),
            Self::AlbumTracks { album, .. } => index.track(album).is_some_and(|track| {
                index
                    .album_tracks(track.album)
                    .any(|track| visit(Row::Track(track)))
            }),
            Self::Tracks => index.tracks().any(|track| visit(Row::Track(track))),
        };
    }

    fn row(self, catalog: &Catalog, n: usize) -> Option<Row<'_>> {
        let mut row = None;
        let mut position = 0;
        self.visit(catalog, |candidate| {
            position += 1;
            if position - 1 == n {
                row = Some(candidate);
            }
            row.is_some()
        });
        row
    }

    fn position(self, catalog: &Catalog, identity: Row<'_>) -> Option<usize> {
        let mut position = 0;
        let mut result = None;
        self.visit(catalog, |candidate| {
            if candidate == identity {
                result = Some(position);
            }
            position += 1;
            result.is_some()
        });
        result
    }

    fn enter(self, catalog: &Catalog, n: usize) -> Option<Self> {
        match self.row(catalog, n)? {
            Row::Artist(artist) => {
                let id = catalog
                    .index
                    .tracks()
                    .find(|track| track.album.artist == artist)?
                    .id;
                Some(Self::ArtistAlbums(id))
            }
            Row::Album(album) => {
                let id = catalog.index.album_tracks(album).next()?.id;
                Some(Self::AlbumTracks {
                    album: id,
                    from_artist: matches!(self, Self::ArtistAlbums(_)),
                })
            }
            Row::Track(_) => None,
        }
    }

    fn up(self, catalog: &Catalog) -> Option<(Self, usize)> {
        let (parent, row) = match self {
            Self::ArtistAlbums(id) => (
                Self::Artists,
                Row::Artist(catalog.index.track(id)?.album.artist),
            ),
            Self::AlbumTracks { album, from_artist } => (
                if from_artist {
                    Self::ArtistAlbums(album)
                } else {
                    Self::Albums
                },
                Row::Album(catalog.index.track(album)?.album),
            ),
            _ => return None,
        };
        Some((parent, parent.position(catalog, row)?))
    }
}

#[derive(Clone, Copy)]
enum Location {
    Root,
    Folder,
    Metadata(MetaList),
}

// The playback snapshot lives in fixed caller storage on a target without a heap.
#[allow(clippy::large_enum_variant)]
enum Origin {
    Folder {
        path: FolderPath,
        entries: [Option<Entry>; PAGE_ENTRIES],
        aliases: [Name; PAGE_ENTRIES],
    },
    Metadata {
        list: MetaList,
        ids: [Option<PathId>; INDEX_TRACKS],
    },
}

impl Origin {
    fn id(&self, index: usize) -> Option<PathId> {
        match self {
            Self::Folder { path, entries, .. } => {
                Some(Source::new(path.id(), (*entries.get(index)?)?).id)
            }
            Self::Metadata { ids, .. } => ids.get(index).copied().flatten(),
        }
    }

    fn title<'a>(&'a self, catalog: &'a Catalog, index: usize) -> &'a str {
        match self {
            Self::Folder {
                entries, aliases, ..
            } => entries
                .get(index)
                .and_then(Option::as_ref)
                .map_or("", |entry| {
                    entry.long_name().unwrap_or_else(|| aliases[index].text())
                }),
            Self::Metadata { ids, .. } => ids
                .get(index)
                .copied()
                .flatten()
                .and_then(|id| catalog.index.track(id))
                .map_or("", |track| track.title),
        }
    }
}

enum PlaybackFile {
    Folder(FileCursor),
    Catalog(usize),
}

impl PlaybackFile {
    fn cursor<'a>(&'a mut self, catalog: &'a mut Catalog) -> Option<&'a mut FileCursor> {
        match self {
            Self::Folder(file) => Some(file),
            Self::Catalog(slot) => catalog.files[*slot].as_mut(),
        }
    }
}

struct Playing {
    file: PlaybackFile,
    header: Header,
    pcm: Option<PcmRange>,
}

#[derive(Default)]
struct Gain {
    current: i32,
    target: i32,
    initial: i32,
    elapsed: i32,
}

impl Gain {
    const SCALE: i32 = 32_768;
    const RAMP: i32 = opendac::SAMPLE_RATE as i32 / 100;
    const SILENT: Self = Self {
        current: 0,
        target: 0,
        initial: 0,
        elapsed: Self::RAMP,
    };

    fn apply(&mut self, percent: u8, frames: &mut [[i16; 2]]) {
        let target = i32::from(percent.min(100)) * Self::SCALE / 100;
        if self.target != target {
            self.initial = self.current;
            self.target = target;
            self.elapsed = 0;
        }
        for frame in frames {
            if self.elapsed < Self::RAMP {
                self.elapsed += 1;
                self.current =
                    self.initial + (self.target - self.initial) * self.elapsed / Self::RAMP;
            }
            for sample in frame {
                *sample = (i32::from(*sample) * self.current / Self::SCALE) as i16;
            }
        }
    }
}

/// Caller-owned standalone player. A mount and both DMA and UI stay outside it.
pub struct Player {
    directory: DirectoryWork,
    folder: Folder,
    catalog: Catalog,
    location: Location,
    list: u32,
    metadata_id: u32,
    origin: Option<Origin>,
    playing: Option<Playing>,
    mounted: bool,
    drained: bool,
    gain: Gain,
}

impl Player {
    pub const EMPTY: Self = Self {
        directory: DirectoryWork::EMPTY,
        folder: Folder::EMPTY,
        catalog: Catalog::EMPTY,
        location: Location::Root,
        list: 0,
        metadata_id: 0,
        origin: None,
        playing: None,
        mounted: false,
        drained: false,
        gain: Gain::SILENT,
    };

    pub fn mount<D: BlockDevice>(&mut self, _volume: &OwnedFat32<D>, ui: &mut Ui) -> Service {
        self.removed(ui, Directory::Missing);
        self.mounted = true;
        self.catalog.folders[0] = FolderScan { id: ROOT, seen: 0 };
        self.catalog.progress.folders = 1;
        ui.set_card_status(Directory::Loaded {
            folders: 0,
            tracks: 0,
        });
        Service::Flush
    }

    /// Forget every media-scoped cursor and locator. Also abort the output queue.
    pub fn removed(&mut self, ui: &mut Ui, status: Directory) -> Service {
        self.mounted = false;
        self.directory = DirectoryWork::EMPTY;
        self.folder.path = FolderPath::ROOT;
        self.folder.clear_page();
        self.folder.status = Directory::Missing;
        self.catalog.tag = None;
        self.catalog.depth = 0;
        self.catalog.replay_depth = 0;
        self.catalog.skip = 0;
        self.catalog.index.clear();
        self.catalog.files.fill_with(|| None);
        self.catalog.progress = IndexProgress::default();
        self.location = Location::Root;
        self.origin = None;
        self.playing = None;
        self.gain = Gain::SILENT;
        self.drained = false;
        self.metadata_id = 0;
        ui.set_card_status(status);
        Service::Flush
    }

    pub fn index_progress(&self) -> IndexProgress {
        self.catalog.progress
    }

    pub fn folder_page(&self) -> Option<u16> {
        matches!(self.location, Location::Folder).then_some(self.folder.path.place.page)
    }

    pub fn title(&self, ui: &Ui) -> &str {
        if ui.music_now_playing() {
            return ui
                .music_playing_index()
                .and_then(|index| {
                    self.origin
                        .as_ref()
                        .map(|origin| origin.title(&self.catalog, index))
                })
                .unwrap_or("");
        }
        match self.location {
            Location::Root => "",
            Location::Folder if matches!(self.folder.status, Directory::Loaded { .. }) => {
                self.folder.title(ui.music_index())
            }
            Location::Folder => "",
            Location::Metadata(list) => match list.row(&self.catalog, ui.music_index()) {
                Some(Row::Artist(artist)) => artist,
                Some(Row::Album(album)) => album.title,
                Some(Row::Track(track)) => track.title,
                None => "",
            },
        }
    }

    /// Album names can repeat across album artists. Use this as a secondary label.
    pub fn subtitle(&self, ui: &Ui) -> &str {
        if !ui.music_now_playing()
            && let Location::Metadata(list) = self.location
            && let Some(Row::Album(album)) = list.row(&self.catalog, ui.music_index())
        {
            return album.artist;
        }
        ""
    }

    fn next_list(&mut self) -> u32 {
        self.list = self.list.wrapping_add(1);
        self.list
    }

    fn publish(&self, ui: &mut Ui, index: usize) {
        let (directory, nested, id) = match self.location {
            Location::Root => return,
            Location::Folder => (
                self.folder.status,
                self.folder.path.depth > 0,
                self.folder.path.place.list,
            ),
            Location::Metadata(list) => {
                let mut folders = 0;
                let mut tracks = 0;
                list.visit(&self.catalog, |row| {
                    match row {
                        Row::Track(_) => tracks += 1,
                        _ => folders += 1,
                    }
                    false
                });
                (
                    Directory::Loaded { folders, tracks },
                    list.nested(),
                    self.metadata_id,
                )
            }
        };
        ui.set_music_directory(directory, nested, index, id);
        self.publish_active(ui);
    }

    fn publish_active(&self, ui: &mut Ui) {
        let active = ui
            .music_playing_index()
            .and_then(|i| self.origin.as_ref()?.id(i));
        let visible = active.and_then(|source| match self.location {
            Location::Root => None,
            Location::Folder => self.folder.entries[..self.folder.len].iter().position(|e| {
                e.is_some_and(|entry| Source::new(self.folder.path.id(), entry).id == source)
            }),
            Location::Metadata(list) => self
                .catalog
                .index
                .track(source)
                .and_then(|track| list.position(&self.catalog, Row::Track(track))),
        });
        ui.set_music_active_index(visible);
    }

    fn reopen_folder<D: BlockDevice>(
        &mut self,
        volume: &OwnedFat32<D>,
    ) -> Result<(), Error<D::Error>> {
        self.directory = DirectoryWork::EMPTY;
        self.folder.clear_page();
        if let Err(error) = self.folder.path.place.cursor(volume) {
            self.folder.status = if matches!(error, fat::Error::DirectoryTooLarge) {
                Directory::TooLarge
            } else {
                Directory::Unreadable
            };
            return Err(Error::Fat(error));
        }
        if let Some(Origin::Folder { path, entries, .. }) = &self.origin
            && path.place.list == self.folder.path.place.list
            && path.place.list != 0
        {
            for entry in entries.iter().flatten() {
                self.folder.insert(*entry);
            }
        }
        Ok(())
    }

    /// Route both physical and USB control music events here so page-edge and Back
    /// handling stay in sync with the UI. Works with no mounted card.
    pub fn input<D: BlockDevice>(
        &mut self,
        volume: Option<&mut OwnedFat32<D>>,
        ui: &mut Ui,
        event: opendac::ui::Event,
    ) -> Result<Service, Error<D::Error>> {
        use opendac::ui::Event;
        let browsing = !ui.asleep() && !ui.music_now_playing();
        let index = ui.music_index();
        ui.input(event);
        if browsing && event == Event::Back {
            let at_top = match self.location {
                Location::Root => false,
                Location::Folder => self.folder.path.depth == 0,
                Location::Metadata(list) => !list.nested(),
            };
            if at_top {
                if matches!(self.location, Location::Folder) {
                    self.folder.path.place.selected = index;
                }
                self.location = Location::Root;
            }
        }
        if browsing
            && matches!(self.location, Location::Folder)
            && self.playing.is_none()
            && ui.transport().is_none()
            && let Some(volume) = volume.as_deref()
        {
            let next = event == Event::Next && index + 1 == self.folder.len;
            let previous = event == Event::Previous && index == 0;
            if next && let Some(first) = self.folder.next {
                self.folder.path.place.page += 1;
                self.folder.path.place.list = self.next_list();
                self.folder.path.place.selected = 0;
                self.folder.clear_page();
                self.folder.insert(first);
                self.publish(ui, 0);
            } else if previous && self.folder.path.place.page > 0 {
                self.folder.path.place.page -= 1;
                self.folder.path.place.list = self.next_list();
                self.folder.path.place.selected = 0;
                self.reopen_folder(volume)?;
                self.publish(ui, 0);
            }
        }
        if browsing
            && matches!(self.location, Location::Folder)
            && matches!(event, Event::Rotate(_) | Event::Previous | Event::Next)
            && ui.music_index() != index
        {
            self.folder.path.place.selected = ui.music_index();
        }
        self.service(volume, ui)
    }

    /// Consume UI requests before refilling or polling background I/O.
    /// An error from this method also instructs the caller to flush output.
    pub fn service<D: BlockDevice>(
        &mut self,
        volume: Option<&mut OwnedFat32<D>>,
        ui: &mut Ui,
    ) -> Result<Service, Error<D::Error>> {
        let music = ui.take_music();
        let library = ui.take_library();
        let mut output = Service::Idle;
        if music == Some(MusicCommand::Stop) || (ui.asleep() && self.playing.is_some()) {
            self.playing = None;
            if ui.music_playing_index().is_none() || ui.asleep() {
                self.gain = Gain::SILENT;
            }
            self.drained = false;
            output = Service::Flush;
            if ui.asleep() {
                ui.music_status(Transport::Ready);
            }
        }
        let Some(volume) = volume.filter(|_| self.mounted) else {
            return Ok(if library.is_some() {
                Service::Remount
            } else {
                output
            });
        };
        let mut publish = None;
        match library {
            Some(LibraryCommand::Open(view)) => match view {
                LibraryView::Folders => {
                    self.location = Location::Folder;
                    if self.folder.path.place.list == 0 {
                        self.folder.path.place.list = self.next_list();
                        let result = self.reopen_folder(volume);
                        self.publish(ui, 0);
                        result?;
                    }
                    publish = Some(self.folder.path.place.selected);
                }
                _ => {
                    self.location = Location::Metadata(match view {
                        LibraryView::Artists => MetaList::Artists,
                        LibraryView::Albums => MetaList::Albums,
                        _ => MetaList::Tracks,
                    });
                    self.metadata_id = self.next_list();
                    publish = Some(0);
                }
            },
            Some(LibraryCommand::Retry) => match self.location {
                Location::Root => return Ok(Service::Remount),
                Location::Folder
                    if matches!(
                        self.folder.status,
                        Directory::TooLarge | Directory::Unreadable
                    ) =>
                {
                    let result = self.reopen_folder(volume);
                    self.publish(ui, 0);
                    result?;
                }
                _ => {}
            },
            Some(LibraryCommand::Restore(id, index)) => {
                match self.origin.as_ref() {
                    Some(Origin::Folder { path, .. }) => {
                        let restored = *path;
                        if self.folder.path.place.list != restored.place.list {
                            self.folder.path = restored;
                            self.reopen_folder(volume)?;
                        }
                        self.location = Location::Folder;
                        self.folder.path.place.selected = index;
                    }
                    Some(Origin::Metadata { list, .. }) => {
                        self.location = Location::Metadata(*list);
                        self.metadata_id = id;
                    }
                    None => {}
                }
                publish = Some(index);
            }
            None => {}
        }
        match music {
            Some(MusicCommand::Enter(index)) => match self.location {
                Location::Root => {}
                Location::Folder => {
                    if let Some(entry) = self.folder.source(index) {
                        let path = &mut self.folder.path;
                        if path.depth == MAX_DEPTH {
                            path.place.selected = index;
                            self.folder.depth_limit = true;
                            self.folder.status = Directory::TooLarge;
                        } else {
                            path.place.selected = index;
                            path.parents[path.depth] = path.place;
                            path.depth += 1;
                            path.place = FolderPlace {
                                dir: Some((entry.first_cluster(), entry.name)),
                                ..FolderPlace::ROOT
                            };
                            self.folder.path.place.list = self.next_list();
                            let result = self.reopen_folder(volume);
                            self.publish(ui, 0);
                            result?;
                        }
                        publish = Some(0);
                    }
                }
                Location::Metadata(list) => {
                    if let Some(child) = list.enter(&self.catalog, index) {
                        self.location = Location::Metadata(child);
                        self.metadata_id = self.next_list();
                        publish = Some(0);
                    }
                }
            },
            Some(MusicCommand::Up) => match self.location {
                Location::Folder if self.folder.depth_limit => {
                    self.folder.depth_limit = false;
                    self.folder.status = Directory::Loaded {
                        folders: self.folder.folders as u16,
                        tracks: (self.folder.len - self.folder.folders) as u16,
                    };
                    publish = Some(self.folder.path.place.selected);
                }
                Location::Folder if self.folder.path.depth > 0 => {
                    let path = &mut self.folder.path;
                    path.depth -= 1;
                    path.place = path.parents[path.depth];
                    let result = self.reopen_folder(volume);
                    self.publish(ui, path_selection(&self.folder));
                    result?;
                    publish = Some(path_selection(&self.folder));
                }
                Location::Metadata(list) => {
                    if let Some((parent, index)) = list.up(&self.catalog) {
                        self.location = Location::Metadata(parent);
                        self.metadata_id = self.next_list();
                        publish = Some(index);
                    }
                }
                _ => {}
            },
            Some(MusicCommand::Start(index)) => {
                let automatic = core::mem::take(&mut self.drained);
                if !automatic {
                    output = Service::Flush;
                }
                self.playing = None;
                if ui.music_start_from_browser() {
                    self.origin = self.capture();
                }
                let result = self.start(volume, index);
                if result.is_err() {
                    ui.music_status(Transport::Failed);
                }
                self.publish_active(ui);
                result?;
            }
            Some(MusicCommand::Pause | MusicCommand::Resume) | None => {}
            Some(MusicCommand::Stop) if ui.music_playing_index().is_none() => {
                self.origin = None;
                self.publish_active(ui);
            }
            Some(MusicCommand::Stop) => {}
        }
        if let Some(index) = publish {
            self.publish(ui, index);
        }
        Ok(output)
    }

    fn capture(&self) -> Option<Origin> {
        match self.location {
            Location::Root => None,
            Location::Folder => Some(Origin::Folder {
                path: self.folder.path,
                entries: self.folder.entries,
                aliases: self.folder.aliases,
            }),
            Location::Metadata(list) => {
                let mut ids = [None; INDEX_TRACKS];
                let mut len = 0;
                list.visit(&self.catalog, |row| {
                    if let Row::Track(track) = row {
                        ids[len] = Some(track.id);
                        len += 1;
                    }
                    false
                });
                Some(Origin::Metadata { list, ids })
            }
        }
    }

    fn start<D: BlockDevice>(
        &mut self,
        volume: &OwnedFat32<D>,
        index: usize,
    ) -> Result<(), Error<D::Error>> {
        let origin = self.origin.as_ref().ok_or(Error::StreamMissing)?;
        let file = match origin {
            Origin::Folder { entries, .. } => {
                let entry = entries
                    .get(index)
                    .copied()
                    .flatten()
                    .ok_or(Error::StreamMissing)?;
                PlaybackFile::Folder(volume.file_cursor(entry).map_err(Error::Fat)?)
            }
            Origin::Metadata { .. } => {
                let slot = origin
                    .id(index)
                    .and_then(|id| self.catalog.slot(id))
                    .ok_or(Error::StreamMissing)?;
                PlaybackFile::Catalog(slot)
            }
        };
        self.playing = Some(Playing {
            file,
            header: Header::new(),
            pcm: None,
        });
        Ok(())
    }

    /// Perform at most one directory or tag read when there is no session.
    /// Schedule this after input and any output work. A device error requires
    /// the caller to drop the volume and abort queued audio.
    pub fn poll_background<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        ui: &mut Ui,
    ) -> Result<Background, Error<D::Error>> {
        if !self.mounted
            || ui.asleep()
            || self.playing.is_some()
            || ui.music_playing_index().is_some()
        {
            return Ok(Background::Idle);
        }

        let visible_folder = matches!(self.location, Location::Folder);
        let old_len = self.folder.len;
        let old = self.folder.source(ui.music_index());
        let desired = self.folder.path.place.selected;
        let folder_work = matches!(self.location, Location::Folder | Location::Root)
            && self.folder.status != Directory::TooLarge;
        match if folder_work {
            self.folder.poll(volume, &mut self.directory, false)
        } else {
            Ok(false)
        } {
            Ok(true) => {
                if visible_folder && old_len != self.folder.len {
                    let index = if desired >= old_len {
                        desired
                    } else {
                        old.and_then(|old| {
                            self.folder
                                .entries
                                .iter()
                                .position(|e| e.is_some_and(|entry| entry.name == old.name))
                        })
                        .unwrap_or(ui.music_index())
                    };
                    self.publish(ui, index);
                }
                return Ok(Background::Browser);
            }
            Ok(false) => {}
            Err(error) => {
                if matches!(error, fat::Error::Device(_)) {
                    self.removed(ui, Directory::Missing);
                } else {
                    self.directory = DirectoryWork::EMPTY;
                    self.folder.clear_page();
                    self.folder.status = if matches!(error, fat::Error::DirectoryTooLarge) {
                        Directory::TooLarge
                    } else {
                        Directory::Unreadable
                    };
                    if visible_folder {
                        self.publish(ui, ui.music_index());
                    }
                }
                return Err(Error::Fat(error));
            }
        }

        let metadata_selection = match self.location {
            Location::Metadata(list) => list.row(&self.catalog, ui.music_index()).and_then(|row| {
                let id = match row {
                    Row::Track(track) => track.id,
                    Row::Artist(artist) => {
                        self.catalog
                            .index
                            .tracks()
                            .find(|t| t.album.artist == artist)?
                            .id
                    }
                    Row::Album(album) => self.catalog.index.album_tracks(album).next()?.id,
                };
                Some((
                    id,
                    matches!(row, Row::Artist(_)),
                    matches!(row, Row::Album(_)),
                ))
            }),
            _ => None,
        };
        let tracks = self.catalog.index.len();
        match self.catalog.poll(volume, &mut self.directory) {
            Ok(true) => {
                if self.catalog.index.len() != tracks
                    && let Location::Metadata(list) = self.location
                {
                    let index = metadata_selection
                        .and_then(|(id, artist, album)| {
                            let track = self.catalog.index.track(id)?;
                            let row = if artist {
                                Row::Artist(track.album.artist)
                            } else if album {
                                Row::Album(track.album)
                            } else {
                                Row::Track(track)
                            };
                            list.position(&self.catalog, row)
                        })
                        .unwrap_or(ui.music_index());
                    self.publish(ui, index);
                }
                Ok(Background::Index)
            }
            Ok(false) => Ok(Background::Idle),
            Err(error) => {
                self.removed(ui, Directory::Missing);
                Err(Error::Fat(error))
            }
        }
    }

    /// Poll the selected WAV header. One FAT sector or cache access per poll.
    /// Returns true when the first PCM refill can run.
    pub fn poll_start<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        ui: &mut Ui,
    ) -> Result<bool, Error<D::Error>> {
        if ui.transport() != Some(Transport::Playing) || ui.asleep() {
            return Ok(false);
        }
        let Some(playing) = &mut self.playing else {
            return Ok(false);
        };
        if playing.pcm.is_none() {
            let file = playing
                .file
                .cursor(&mut self.catalog)
                .ok_or(Error::StreamMissing)?;
            let result = playing.header.poll(file.byte_len(), |offset, dst| {
                match volume.poll_file(file, offset, dst)? {
                    FileStep::Pending => Ok(None),
                    FileStep::Read(n) => Ok(Some(n)),
                }
            });
            match result {
                Ok(range) => playing.pcm = range,
                Err(error) => {
                    self.fail(ui, &error);
                    return Err(Error::Wav(error));
                }
            }
        }
        Ok(playing.pcm.is_some())
    }

    /// Feed the objective 4 PCM16 refill callback only after poll_start is ready.
    /// At most one 10 ms output interval is decoded. A failure clears the entire
    /// block and requires an output abort. A paused session consumes no PCM.
    pub fn refill<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        ui: &mut Ui,
        dst: &mut [[i16; 2]],
    ) -> Result<Refill, Error<D::Error>> {
        dst.fill([0; 2]);
        if ui.transport() != Some(Transport::Playing) || ui.asleep() || dst.is_empty() {
            return Ok(Refill::Pending);
        }
        let Some(playing) = &mut self.playing else {
            return Ok(Refill::Pending);
        };
        let Some(range) = playing.pcm else {
            return Ok(Refill::Pending);
        };
        if range.frames == 0 {
            return Ok(Refill::Frames {
                count: 0,
                last: true,
            });
        }
        let file = playing
            .file
            .cursor(&mut self.catalog)
            .ok_or(Error::StreamMissing)?;
        let mut reader = WavReader::from_range(volume.bind_file(file), range);
        let count = dst.len().min(crate::audio::BUFFER_FRAMES);
        match reader.read_frames(&mut dst[..count]) {
            Ok(count) => {
                let range = reader.range();
                playing.pcm = Some(range);
                self.gain.apply(ui.music_volume(), &mut dst[..count]);
                Ok(Refill::Frames {
                    count,
                    last: range.frames == 0,
                })
            }
            Err(error) => {
                dst.fill([0; 2]);
                self.fail(ui, &error);
                Err(Error::Wav(error))
            }
        }
    }

    /// Call once when the last PCM block and hardware FIFO have drained.
    /// Then service the UI's automatic Start or final Stop immediately.
    pub fn finish(&mut self, ui: &mut Ui) {
        if self
            .playing
            .as_ref()
            .and_then(|p| p.pcm)
            .is_some_and(|pcm| pcm.frames == 0)
        {
            self.playing = None;
            self.drained = true;
            ui.music_status(Transport::Finished);
        }
    }

    fn fail<E>(&mut self, ui: &mut Ui, error: &wav::Error<fat::Error<E>>) {
        if matches!(error, wav::Error::Source(fat::Error::Device(_))) {
            self.removed(ui, Directory::Missing);
        } else {
            self.playing = None;
            self.gain = Gain::SILENT;
            ui.music_status(Transport::Failed);
        }
    }
}

fn path_selection(folder: &Folder) -> usize {
    folder.path.place.selected
}

mod compact;
pub use compact::{CatalogView, Compact};
mod folders;
pub use folders::{CatalogScan, Folders};

#[cfg(feature = "mount-index")]
mod checkpoints;
#[cfg(feature = "mount-index")]
mod mount;
#[cfg(feature = "mount-index")]
pub use folders::Mounted;
