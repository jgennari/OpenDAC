//! Local file catalog and playback ordering for the shared Music UI.
mod output;
#[cfg(not(target_arch = "wasm32"))]
mod scan;
#[cfg(target_arch = "wasm32")]
#[path = "library/web_scan.rs"]
mod scan;
#[cfg(target_arch = "wasm32")]
mod web_output;

#[cfg(not(target_arch = "wasm32"))]
pub use output::DesktopOutput;
pub use output::{MusicOutput, Preview};
#[cfg(target_arch = "wasm32")]
pub use scan::{web_pick, web_root};
#[cfg(target_arch = "wasm32")]
pub use web_output::DesktopOutput;

use echolab::{
    metadata::{Index, PathId, Tags, Track},
    ui::{Directory, LibraryCommand, LibraryView, MusicCommand, Transport, Ui},
};
use scan::{FolderUpdate, IndexUpdate, Mount, Worker};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, mpsc::TryRecvError},
};

const MAX_DIRECTORY: usize = 4096;
const MAX_INDEX_ENTRIES: usize = 2048;
const EMPTY: Directory = Directory::Loaded {
    folders: 0,
    tracks: 0,
};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Key {
    Folder(PathBuf),
    Track(PathBuf),
    Artists,
    Artist(String),
    Albums,
    Album { title: String, artist: String },
    AllTracks,
}

#[derive(Clone)]
struct Entry {
    key: Key,
    title: String,
    sort_name: String,
}

impl Entry {
    fn new(key: Key, title: String) -> Self {
        let sort_name = title.to_lowercase();
        Self {
            key,
            title,
            sort_name,
        }
    }

    fn path(path: PathBuf, folder: bool) -> Self {
        let title = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let key = if folder {
            Key::Folder(path)
        } else {
            Key::Track(path)
        };
        Self::new(key, title)
    }

    fn is_group(&self) -> bool {
        !matches!(self.key, Key::Track(_))
    }
}

#[derive(Clone)]
struct Parent {
    target: Key,
    cursor: Key,
}

#[derive(Clone)]
struct Listing {
    id: u32,
    target: Key,
    parents: Vec<Parent>,
    rows: Arc<Vec<Entry>>,
    directory: Directory,
}

#[derive(Default)]
struct Catalog {
    index: Index<MAX_INDEX_ENTRIES, 65_535>,
    paths: HashMap<PathId, PathBuf>,
    visited: usize,
    limited: bool,
}

impl Catalog {
    fn insert(&mut self, path: PathBuf, tags: Tags<'_>, root: &Path) -> bool {
        let relative = path.strip_prefix(root).unwrap_or(&path);
        let mut id = PathId::from_bytes(relative.as_os_str().as_encoded_bytes());
        while let Some(existing) = self.paths.get(&id) {
            if existing == &path {
                return true;
            }
            id.0 = id.0.wrapping_add(1);
        }
        let filename = path.file_name().unwrap_or_default().to_string_lossy();
        if self.index.insert(id, &filename, tags).is_err() {
            return false;
        }
        self.paths.insert(id, path);
        true
    }

    fn rows(&self, target: &Key, root: &Path) -> Vec<Entry> {
        use echolab::metadata::Album;
        let album_entry = |album: Album<'_>| {
            Entry::new(
                Key::Album {
                    title: album.title.into(),
                    artist: album.artist.into(),
                },
                format!("{} / {}", album.title, album.artist),
            )
        };
        match target {
            Key::Artists => self
                .index
                .artists()
                .map(|artist| Entry::new(Key::Artist(artist.into()), artist.into()))
                .collect(),
            Key::Albums => self.index.albums().map(album_entry).collect(),
            Key::Artist(artist) => self.index.artist_albums(artist).map(album_entry).collect(),
            Key::Album { title, artist } => {
                self.track_rows(self.index.album_tracks(Album { title, artist }), root)
            }
            Key::AllTracks => self.track_rows(self.index.tracks(), root),
            _ => Vec::new(),
        }
    }

    fn track_rows<'a>(&self, tracks: impl Iterator<Item = Track<'a>>, root: &Path) -> Vec<Entry> {
        let tracks: Vec<_> = tracks.collect();
        let mut titles = HashSet::new();
        let mut duplicates = HashSet::new();
        for track in &tracks {
            if !titles.insert(track.title) {
                duplicates.insert(track.title);
            }
        }
        tracks
            .into_iter()
            .map(|track| {
                let path = &self.paths[&track.id];
                let title = if duplicates.contains(track.title) {
                    format!(
                        "{} / {}",
                        track.title,
                        path.strip_prefix(root).unwrap_or(path).display()
                    )
                } else {
                    track.title.into()
                };
                Entry::new(Key::Track(path.clone()), title)
            })
            .collect()
    }
}

#[derive(Default)]
pub struct Library {
    root: Option<PathBuf>,
    mount_status: Option<Result<Mount, Directory>>,
    monitor: Option<Worker<Result<Mount, Directory>>>,
    catalog: Option<Box<Catalog>>,
    index_scan: Option<Worker<IndexUpdate>>,
    folder_scan: Option<Worker<FolderUpdate>>,
    folder_seen: usize,
    folder_limited: bool,
    next_id: u32,
    listing: Option<Listing>,
    captured: Option<Listing>,
    restore_cursor: Option<Key>,
    visible: bool,
}

impl Library {
    pub fn load(&mut self, folder: PathBuf, ui: &mut Ui) {
        *self = Self::default();
        self.monitor = Some(scan::monitor(folder.clone()));
        self.root = Some(folder);
        ui.set_card_status(Directory::Missing);
    }

    pub fn poll_interval_ms(&self) -> Option<u64> {
        self.monitor.as_ref()?;
        #[cfg(target_arch = "wasm32")]
        if scan::mount_pending() {
            return Some(16);
        }
        Some(if self.scan_pending() || self.index_scan.is_some() {
            16
        } else {
            250
        })
    }

    pub fn scan_pending(&self) -> bool {
        self.monitor.is_some() && self.mount_status.is_none()
            || self.visible
                && (self.folder_scan.is_some()
                    || (self.index_scan.is_some()
                        && self
                            .listing
                            .as_ref()
                            .is_some_and(|listing| !matches!(listing.target, Key::Folder(_)))))
    }

    pub fn poll(&mut self, ui: &mut Ui) -> bool {
        let mut dirty = false;
        if let Some(Ok(status)) = self.monitor.as_ref().map(Worker::poll) {
            self.mount_status = Some(status);
            self.folder_scan = None;
            self.folder_limited = false;
            self.index_scan = None;
            self.catalog = None;
            self.listing = None;
            self.captured = None;
            self.visible = false;
            ui.set_card_status(Directory::Missing);
            match status {
                Ok(_) => {
                    ui.set_card_status(EMPTY);
                    self.begin_index();
                }
                Err(error) => ui.set_card_status(error),
            }
            dirty = true;
        }

        match self.folder_scan.as_ref().map(Worker::poll) {
            Some(Ok(FolderUpdate::Batch(batch, seen))) => {
                self.folder_seen = seen;
                if !batch.is_empty() {
                    let selected = self.selection(ui);
                    let listing = self.listing.as_mut().unwrap();
                    let rows = Arc::make_mut(&mut listing.rows);
                    rows.extend(batch);
                    rows.sort_unstable_by(|a, b| {
                        b.is_group()
                            .cmp(&a.is_group())
                            .then_with(|| a.sort_name.cmp(&b.sort_name))
                            .then_with(|| a.title.cmp(&b.title))
                            .then_with(|| match (&a.key, &b.key) {
                                (Key::Folder(a), Key::Folder(b))
                                | (Key::Track(a), Key::Track(b)) => a.cmp(b),
                                _ => std::cmp::Ordering::Equal,
                            })
                    });
                    let folders = rows.partition_point(Entry::is_group);
                    listing.directory = Directory::Loaded {
                        folders: folders as u16,
                        tracks: (rows.len() - folders) as u16,
                    };
                    self.next_id = self.next_id.wrapping_add(1);
                    listing.id = self.next_id;
                    let index = selected.and_then(|key| rows.iter().position(|row| row.key == key));
                    if index.is_some() {
                        self.restore_cursor = None;
                    }
                    self.publish(ui, index.unwrap_or_else(|| ui.music_index()));
                }
                dirty |= self.visible;
            }
            Some(Ok(FolderUpdate::Done(result))) => {
                self.folder_scan = None;
                self.restore_cursor = None;
                if let Err(error) = result {
                    self.folder_limited = error == Directory::TooLarge;
                    let listing = self.listing.as_mut().unwrap();
                    // Keep the bounded first results usable if the folder exceeds capacity.
                    if listing.rows.is_empty() || error != Directory::TooLarge {
                        listing.directory = error;
                        listing.rows = Arc::default();
                    }
                }
                self.publish(ui, ui.music_index());
                dirty |= self.visible;
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.folder_scan = None;
                self.listing.as_mut().unwrap().directory = Directory::Unreadable;
                self.publish(ui, 0);
                dirty |= self.visible;
            }
            _ => (),
        }

        // The bounded channel throttles the background walk while a folder is loading.
        if self.folder_scan.is_some() {
            return dirty;
        }
        let mut catalog_changed = false;
        match self.index_scan.as_ref().map(Worker::poll) {
            Some(Ok(IndexUpdate::Batch(batch, visited))) => {
                let catalog = self.catalog.as_mut().unwrap();
                catalog.visited = visited;
                for (path, info) in batch {
                    let tags = info.as_ref().map_or_else(Tags::default, |info| info.tags());
                    if !catalog.insert(path, tags, self.root.as_deref().unwrap()) {
                        catalog.limited = true;
                        self.index_scan = None;
                        break;
                    }
                    catalog_changed = true;
                }
                dirty = true;
            }
            Some(Ok(IndexUpdate::Done { visited, limited })) => {
                self.index_scan = None;
                let catalog = self.catalog.as_mut().unwrap();
                catalog.visited = visited;
                catalog.limited = limited;
                dirty = true;
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.index_scan = None;
                self.catalog.as_mut().unwrap().limited = true;
                dirty = true;
            }
            _ => (),
        }
        if catalog_changed && self.visible {
            self.refresh_catalog(ui);
        }
        dirty
    }

    fn begin_index(&mut self) {
        if let Some(root) = &self.root {
            self.catalog = Some(Box::default());
            self.index_scan = Some(scan::index(root.clone()));
        }
    }

    fn selection(&self, ui: &Ui) -> Option<Key> {
        self.restore_cursor.clone().or_else(|| {
            self.listing
                .as_ref()?
                .rows
                .get(ui.music_index())
                .map(|entry| entry.key.clone())
        })
    }

    fn set_rows(&mut self, rows: Vec<Entry>, selected: Option<Key>, ui: &mut Ui) {
        let folders = rows.partition_point(Entry::is_group);
        let index = selected
            .as_ref()
            .and_then(|key| rows.iter().position(|row| &row.key == key));
        if index.is_some() {
            self.restore_cursor = None;
        }
        if let Some(listing) = &mut self.listing {
            if !rows
                .iter()
                .map(|row| &row.key)
                .eq(listing.rows.iter().map(|row| &row.key))
            {
                self.next_id = self.next_id.wrapping_add(1);
                listing.id = self.next_id;
            }
            listing.directory = Directory::Loaded {
                folders: folders as u16,
                tracks: (rows.len() - folders) as u16,
            };
            listing.rows = Arc::new(rows);
        }
        self.publish(ui, index.unwrap_or_else(|| ui.music_index()));
    }

    fn refresh_catalog(&mut self, ui: &mut Ui) {
        let Some(listing) = &self.listing else { return };
        if let Some(catalog) = &self.catalog
            && !matches!(listing.target, Key::Folder(_))
        {
            let rows = catalog.rows(&listing.target, self.root.as_deref().unwrap());
            self.set_rows(rows, self.selection(ui), ui);
        }
    }

    fn publish(&self, ui: &mut Ui, index: usize) {
        if self.visible
            && let Some(listing) = &self.listing
        {
            ui.set_music_directory(
                listing.directory,
                !listing.parents.is_empty(),
                index,
                listing.id,
            );
            self.update_alias(ui);
        }
    }

    fn active(&self, ui: &Ui) -> Option<&Entry> {
        self.captured.as_ref()?.rows.get(ui.music_playing_index()?)
    }

    fn update_alias(&self, ui: &mut Ui) {
        let index = self.active(ui).and_then(|active| {
            self.listing
                .as_ref()?
                .rows
                .iter()
                .position(|row| row.key == active.key)
        });
        ui.set_music_active_index(index);
    }

    pub fn title(&self, ui: &Ui) -> Cow<'_, str> {
        if ui.music_now_playing()
            && let Some(track) = self.active(ui)
        {
            return Cow::Borrowed(&track.title);
        }
        self.listing
            .as_ref()
            .and_then(|listing| listing.rows.get(ui.music_index()))
            .map_or(Cow::Borrowed(""), |entry| Cow::Borrowed(&entry.title))
    }

    pub fn host_status(&self) -> Option<String> {
        if self.visible && self.folder_scan.is_some() {
            return Some(format!("Reading folder · {} entries", self.folder_seen));
        }
        if self.visible && self.folder_limited {
            return Some(format!("Folder limit · {} entries", self.folder_seen));
        }
        let catalog = self.catalog.as_ref()?;
        if self.index_scan.is_some() {
            Some(format!(
                "Indexing · {} tracks · {} entries",
                catalog.index.len(),
                catalog.visited
            ))
        } else if catalog.limited {
            Some(format!("Index limit · {} tracks", catalog.index.len()))
        } else {
            None
        }
    }

    pub fn before_input(&mut self, event: echolab::ui::Event, ui: &Ui) {
        if ui.asleep() || !ui.music_selected() || ui.music_now_playing() {
            return;
        }
        if event == echolab::ui::Event::Back
            && self.visible
            && self
                .listing
                .as_ref()
                .is_some_and(|listing| listing.parents.is_empty())
        {
            self.visible = false;
            self.folder_scan = None;
        }
        if matches!(
            event,
            echolab::ui::Event::Rotate(_) | echolab::ui::Event::Next | echolab::ui::Event::Previous
        ) {
            self.restore_cursor = None;
        }
    }

    fn open(&mut self, target: Key, parents: Vec<Parent>, selected: Option<Key>, ui: &mut Ui) {
        self.folder_scan = None;
        self.folder_seen = 0;
        self.folder_limited = false;
        self.visible = true;
        self.restore_cursor = selected;
        self.next_id = self.next_id.wrapping_add(1);
        self.listing = Some(Listing {
            id: self.next_id,
            target: target.clone(),
            parents,
            rows: Arc::default(),
            directory: EMPTY,
        });
        self.publish(ui, 0);
        match target {
            Key::Folder(path) => self.folder_scan = Some(scan::folder(path)),
            _ => self.refresh_catalog(ui),
        }
    }

    pub fn navigate(&mut self, command: LibraryCommand, ui: &mut Ui) {
        match command {
            LibraryCommand::Open(view) => {
                let Some(root) = self.root.clone() else {
                    return;
                };
                if self.mount_status.is_none_or(|status| status.is_err()) {
                    return;
                }
                let target = match view {
                    LibraryView::Folders => Key::Folder(root),
                    LibraryView::Artists => Key::Artists,
                    LibraryView::Albums => Key::Albums,
                    LibraryView::AllTracks => Key::AllTracks,
                };
                self.open(target, Vec::new(), None, ui);
            }
            LibraryCommand::Retry => {
                if self.visible
                    && let Some(listing) = self.listing.clone()
                {
                    if !self.scan_pending() {
                        self.open(listing.target, listing.parents, self.selection(ui), ui);
                    }
                } else if let Some(root) = self.root.clone() {
                    self.load(root, ui);
                }
            }
            LibraryCommand::Restore(list, index) => {
                if let Some(capture) = self.captured.take().filter(|capture| capture.id == list) {
                    self.folder_scan = None;
                    self.listing = Some(capture);
                    self.visible = true;
                    self.publish(ui, index);
                }
            }
        }
    }

    pub fn execute<M: MusicOutput>(
        &mut self,
        command: MusicCommand,
        audio: &mut Option<M>,
        ui: &mut Ui,
    ) {
        use MusicCommand::*;
        let result = match command {
            Enter(index) => {
                if let Some(listing) = &self.listing
                    && let Some(row) = listing.rows.get(index).filter(|row| row.is_group())
                {
                    let mut parents = listing.parents.clone();
                    parents.push(Parent {
                        target: listing.target.clone(),
                        cursor: row.key.clone(),
                    });
                    self.open(row.key.clone(), parents, None, ui);
                }
                return;
            }
            Up => {
                if let Some(listing) = &self.listing {
                    let mut parents = listing.parents.clone();
                    if let Some(parent) = parents.pop() {
                        self.open(parent.target, parents, Some(parent.cursor), ui);
                    }
                }
                return;
            }
            Start(index) => {
                if ui.music_start_from_browser() {
                    self.captured = self.listing.clone();
                }
                *audio = None;
                self.captured
                    .as_ref()
                    .and_then(|list| list.rows.get(index))
                    .and_then(|row| match &row.key {
                        Key::Track(path) => Some(path),
                        _ => None,
                    })
                    .ok_or_else(|| "Track unavailable".to_owned())
                    .and_then(|path| M::open(path, ui.music_volume()))
                    .map(|output| *audio = Some(output))
            }
            Stop => {
                *audio = None;
                self.update_alias(ui);
                return;
            }
            Pause => audio
                .as_mut()
                .ok_or_else(|| "Track is closed".to_owned())
                .and_then(M::pause)
                .map(|paused| {
                    if !paused {
                        *audio = None;
                        ui.music_status(Transport::Finished);
                    }
                }),
            Resume => audio
                .as_mut()
                .ok_or_else(|| "Track is closed".to_owned())
                .and_then(M::resume),
        };
        if let Err(error) = result {
            eprintln!("Cannot play {}: {error}", self.title(ui));
            *audio = None;
            ui.music_status(Transport::Failed);
        }
        self.update_alias(ui);
    }
}

fn supported(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        ["wav", "flac", "mp3"]
            .iter()
            .any(|s| ext.eq_ignore_ascii_case(s))
    })
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
