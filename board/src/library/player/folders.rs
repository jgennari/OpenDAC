//! Folder-first scheduler for the integrated RX64 image.
use super::*;
use echolab::ui::Event;

#[derive(Clone, Copy)]
pub struct FolderPlaceSnapshot {
    cluster: u32,
    page: u16,
    row: u8,
}

impl From<FolderPlace> for FolderPlaceSnapshot {
    fn from(place: FolderPlace) -> Self {
        Self {
            cluster: place.dir.map_or(0, Entry::first_cluster),
            page: place.page,
            row: place.selected as u8,
        }
    }
}

impl From<FolderPlaceSnapshot> for FolderPlace {
    fn from(place: FolderPlaceSnapshot) -> Self {
        Self {
            dir: (place.cluster != 0).then(|| Entry::from_directory(place.cluster)),
            page: place.page,
            selected: usize::from(place.row),
            ..Self::ROOT
        }
    }
}

pub struct Folders {
    pub origin: [FolderPlaceSnapshot; MAX_DEPTH + 1],
    pub origin_depth: usize,
    pub catalog_origin: Option<CatalogView>,
    pub restore_first: u32,
    pub index: Compact,
    pub metadata: bool,
    pub scan: CatalogScan,
    pub page: Folder,
    pub work: DirectoryWork,
    pub visible: bool,
    pub request: Option<MusicCommand>,
}
impl Folders {
    pub const EMPTY: Self = Self {
        origin: [FolderPlaceSnapshot {
            cluster: 0,
            page: 0,
            row: 0,
        }; MAX_DEPTH + 1],
        origin_depth: 0,
        catalog_origin: None,
        restore_first: 0,
        index: Compact::EMPTY,
        metadata: false,
        scan: CatalogScan::EMPTY,
        page: Folder::EMPTY,
        work: DirectoryWork::EMPTY,
        visible: false,
        request: None,
    };

    pub fn reset(&mut self, ui: &mut Ui, status: Directory) {
        self.visible = false;
        self.restore_first = 0;
        self.request = None;
        self.metadata = false;
        self.page.path.place = FolderPlace::ROOT;
        self.page.path.depth = 0;
        self.rewind();
        self.scan.reset();
        self.index.clear();
        ui.set_card_status(status);
    }
    pub fn folder_title(&self, index: usize) -> &str {
        self.page.title(index)
    }

    pub fn snapshot_origin(&mut self) {
        if self.metadata {
            self.catalog_origin = Some(self.index.view_state());
        } else {
            let path = &self.page.path;
            self.origin_depth = path.depth;
            for i in 0..path.depth {
                self.origin[i] = path.parents[i].into();
            }
            self.origin[path.depth] = path.place.into();
        }
    }

    pub fn restore_catalog(&mut self, ui: &mut Ui, slot: u8) {
        if let Some(view) = self.catalog_origin {
            self.visible = true;
            self.metadata = true;
            self.index.restore_view(view);
            self.show_index(ui, self.index.position(slot).unwrap_or(0));
        }
    }

    pub fn restore_folder(&mut self, ui: &mut Ui, first: u32) {
        self.visible = true;
        self.metadata = false;
        let current = FolderPlaceSnapshot::from(self.page.path.place);
        let restored = self.origin[self.origin_depth];
        if current.cluster != restored.cluster
            || current.page != restored.page
            || self.page.depth_limit
        {
            let path = &mut self.page.path;
            path.depth = self.origin_depth;
            for i in 0..path.depth {
                path.parents[i] = self.origin[i].into();
            }
            path.place = restored.into();
            self.rewind();
        }
        self.restore_first = first;
        self.select_restored();
        self.publish(ui);
    }

    fn select_restored(&mut self) {
        if self.restore_first != 0
            && let Some(i) = (self.page.folders..self.page.len).find(|&i| {
                self.page
                    .source(i)
                    .is_some_and(|entry| entry.first_cluster() == self.restore_first)
            })
        {
            self.page.path.place.selected = i;
            self.restore_first = 0;
        }
    }

    fn rewind(&mut self) {
        self.work.owner = DirectoryOwner::Idle;
        self.page.clear_page();
    }

    pub fn progress(&self) -> IndexProgress {
        self.scan.progress
    }

    fn show_index(&self, ui: &mut Ui, at: usize) {
        ui.set_music_directory(
            self.index.directory(),
            self.index.nested(),
            at,
            self.index.list(),
        );
    }
    fn publish(&self, ui: &mut Ui) {
        let path = &self.page.path;
        ui.set_music_directory(
            self.page.status,
            path.depth != 0,
            path.place.selected,
            path.place.list,
        );
    }
    pub fn entry(&self, index: usize) -> Option<Entry> {
        if self.metadata {
            self.index.entry(index)
        } else {
            self.page.source(index)
        }
    }
    pub fn title(&self, ui: &Ui) -> &str {
        if self.visible {
            let i = if ui.music_now_playing() {
                ui.music_playing_index().unwrap_or(0)
            } else {
                ui.music_index()
            };
            if self.metadata {
                self.index.title(i)
            } else {
                self.page.title(i)
            }
        } else {
            ""
        }
    }
    pub fn input(&mut self, ui: &mut Ui, event: Event) -> Service {
        let old = ui.music_index();
        let awake = !ui.asleep();
        let browsing = !ui.music_now_playing();
        ui.input(event);
        if !awake {
            return Service::Idle;
        }
        self.restore_first = 0;
        let f = &mut self.page;
        if self.visible && browsing && !ui.music_now_playing() {
            if self.metadata {
                if event == Event::Back && !self.index.nested() {
                    self.visible = false;
                    self.metadata = false;
                }
            } else if event == Event::Back && f.path.depth == 0 {
                self.visible = false;
            } else if event == Event::Next
                && old + 1 == f.len
                && let Some(first) = f.next
            {
                f.path.place.page += 1;
                f.path.place.selected = 0;
                f.clear_page();
                f.insert(first);

                self.publish(ui);
            } else if event == Event::Previous && old == 0 && f.path.place.page > 0 {
                f.path.place.page -= 1;
                f.path.place.selected = 0;
                self.rewind();
                self.publish(ui);
            } else if matches!(event, Event::Rotate(_) | Event::Previous | Event::Next) {
                f.path.place.selected = ui.music_index();
            }
        }
        match ui.take_library() {
            Some(LibraryCommand::Retry) => return Service::Remount,
            Some(LibraryCommand::Open(LibraryView::Folders)) => {
                self.visible = true;
                self.metadata = false;
                self.publish(ui);
            }
            Some(LibraryCommand::Open(view)) => {
                self.visible = true;
                self.metadata = true;
                self.index.open(view);
                self.show_index(ui, 0);
            }
            _ => {}
        }
        let path = &mut self.page.path;
        match ui.take_music() {
            Some(MusicCommand::Enter(i)) if self.metadata => {
                self.index.enter(i);
                self.show_index(ui, 0);
            }
            Some(MusicCommand::Up) if self.metadata => {
                let pos = self.index.up().unwrap_or(0);
                self.show_index(ui, pos);
            }
            Some(MusicCommand::Enter(i)) if self.visible => {
                if path.depth == MAX_DEPTH {
                    ui.set_music_directory(Directory::TooLarge, true, 0, 0);
                    self.page.depth_limit = true;
                    return Service::Idle;
                }
                path.parents[path.depth] = path.place;
                path.depth += 1;
                path.place = FolderPlace {
                    dir: self.page.entries[i],
                    ..FolderPlace::ROOT
                };
                self.rewind();
                self.publish(ui);
            }
            Some(MusicCommand::Up) if self.page.depth_limit => {
                self.page.depth_limit = false;
                self.publish(ui);
            }
            Some(MusicCommand::Up) if path.depth > 0 => {
                path.depth -= 1;
                path.place = path.parents[path.depth];
                self.rewind();
                self.publish(ui);
            }
            Some(cmd @ (MusicCommand::Start(_) | MusicCommand::Stop)) => {
                self.request = Some(cmd);
                return Service::Flush;
            }
            _ => {}
        }
        Service::Idle
    }
    pub fn poll<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        ui: &mut Ui,
        stage: &mut [u8; 512],
    ) -> Result<bool, fat::Error<D::Error>> {
        if !self.metadata && self.visible && !self.page.end && self.page.next.is_none() {
            return self.read_page(volume, ui, self.page.len, self.page.folders);
        }
        let selected = self.index.selection(ui.music_index());
        let inserted = self
            .scan
            .poll(volume, &mut self.work, &mut self.index, stage)?;
        if inserted && self.metadata {
            let at = selected
                .and_then(|slot| self.index.position(slot))
                .unwrap_or(0);
            self.show_index(ui, at);
            return Ok(true);
        }
        Ok(false)
    }
    #[inline(never)]
    pub fn poll_browse<D: BlockDevice>(&mut self, volume: &mut OwnedFat32<D>, ui: &mut Ui) -> bool {
        if !self.visible || self.metadata || ui.music_now_playing() {
            return false;
        }
        match self.read_page(volume, ui, self.page.len, self.page.folders) {
            Ok(dirty) => dirty,
            Err(_) => {
                self.page.status = Directory::Unreadable;
                self.publish(ui);
                true
            }
        }
    }

    #[inline(never)]
    fn read_page<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        ui: &mut Ui,
        old: usize,
        folders: usize,
    ) -> Result<bool, fat::Error<D::Error>> {
        self.page
            .poll(volume, &mut self.work, cfg!(feature = "live-flac"))?;
        if !self.visible || self.page.depth_limit || old == self.page.len {
            return Ok(false);
        }
        let selected = &mut self.page.path.place.selected;
        if *selected < old && *selected >= folders && self.page.folders > folders {
            *selected += 1;
        }
        self.select_restored();
        self.publish(ui);
        Ok(true)
    }
}

use crate::fat::DirectoryPosition;

/// A single large directory cursor is shared with the foreground browser.
/// Saved positions sit at entry boundaries, so a partially read long name
/// can be safely reread after the visible browser preempts the catalog.
pub struct CatalogScan {
    positions: [DirectoryPosition; MAX_DEPTH + 1],
    depth: usize,
    pending: Option<Entry>,
    file: Option<FileCursor>,
    progress: IndexProgress,
}

impl CatalogScan {
    pub const EMPTY: Self = Self {
        positions: [DirectoryPosition::EMPTY; MAX_DEPTH + 1],
        depth: 0,
        pending: None,
        file: None,
        progress: IndexProgress {
            tracks: 0,
            folders: 0,
            complete: false,
            full: false,
            skipped: 0,
        },
    };

    fn reset(&mut self) {
        self.depth = 0;
        self.pending = None;
        self.file = None;
        self.progress = IndexProgress::default();
    }

    #[inline(never)]
    fn poll<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        work: &mut DirectoryWork,
        index: &mut Compact,
        stage: &mut [u8; 512],
    ) -> Result<bool, fat::Error<D::Error>> {
        if self.progress.complete || self.progress.full {
            return Ok(false);
        }
        if let (Some(entry), Some(file)) = (self.pending.as_ref(), self.file.as_mut()) {
            let n = match volume.poll_file(file, 0, stage) {
                Ok(FileStep::Pending) => return Ok(false),
                Ok(FileStep::Read(n)) => n,
                Err(e @ fat::Error::Device(_)) => return Err(e),
                Err(_) => 0,
            };
            let alias = Name::new(entry.name);
            let mut inserted = false;
            let tags = Tags::checked_wave_prefix(&stage[..n], entry.size);
            #[cfg(feature = "live-flac")]
            let tags = if flac_entry(*entry) {
                crate::flac::index_prefix(&stage[..n], entry.size)
            } else {
                tags
            };
            #[cfg(feature = "live-player")]
            let tags = if mp3_entry(*entry) {
                crate::mp3::index_prefix(&stage[..n], entry.size)
            } else {
                tags
            };
            if let Some(tags) = tags {
                let title = entry.long_name().unwrap_or_else(|| alias.text());
                inserted = index.insert(entry.file_key(), tags, title);
                self.progress.tracks += usize::from(inserted);
                self.progress.full = !inserted;
            } else {
                self.progress.skipped += 1;
            }
            self.pending = None;
            self.file = None;
            return Ok(inserted);
        }
        if work.owner != DirectoryOwner::Catalog {
            if self.progress.folders == 0 {
                volume.begin_directory(&mut work.cursor, None)?;
                self.positions[0] = work.cursor.as_ref().unwrap().position();
                self.progress.folders = 1;
            } else {
                work.cursor
                    .as_mut()
                    .unwrap()
                    .resume(self.positions[self.depth]);
            }
            work.owner = DirectoryOwner::Catalog;
        }
        let cursor = work.cursor.as_mut().unwrap();
        match volume.poll_dir(cursor) {
            Ok(DirectoryStep::Pending) => {}
            Ok(DirectoryStep::Entry(entry)) => {
                self.positions[self.depth] = cursor.position();
                if !visible_entry(entry, cfg!(feature = "live-flac")) {
                    return Ok(false);
                }
                if entry.is_dir() {
                    if self.depth < MAX_DEPTH
                        && volume
                            .begin_directory(&mut work.cursor, Some(entry))
                            .is_ok()
                    {
                        self.depth += 1;
                        self.positions[self.depth] = work.cursor.as_ref().unwrap().position();
                        self.progress.folders += 1;
                    } else {
                        self.progress.skipped += 1;
                    }
                } else if let Ok(file) = volume.file_cursor(entry) {
                    self.pending = Some(entry);
                    self.file = Some(file);
                } else {
                    self.progress.skipped += 1;
                }
            }
            Err(e @ fat::Error::Device(_)) => return Err(e),
            result => {
                self.progress.skipped += u32::from(result.is_err());
                if self.depth == 0 {
                    self.progress.complete = true;
                } else {
                    self.depth -= 1;
                    cursor.resume(self.positions[self.depth]);
                }
            }
        }
        Ok(false)
    }
}
