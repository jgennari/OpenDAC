//! Folder-first scheduler for the integrated RX64 image.
use super::*;
use opendac::ui::Event;

use super::compact::{AliasStem, HINT_BYTES, HintNames, alias_stem};

// Keep the 64 KiB WAV diagnostic image on its original single catalog.
// The integrated Nano player and host tests stream additional windows.
pub(super) const PAGED: bool = cfg!(any(feature = "player", not(target_os = "none")));

#[derive(Clone, Copy)]
pub struct FolderPlaceSnapshot {
    cluster: u32,
    name: Option<fat::ShortName>,
    page: u16,
    row: u8,
}

impl From<FolderPlace> for FolderPlaceSnapshot {
    fn from(place: FolderPlace) -> Self {
        Self {
            cluster: place.dir.map_or(0, |d| d.0),
            name: place.dir.map(|d| d.1),
            page: place.page,
            row: place.selected as u8,
        }
    }
}

impl From<FolderPlaceSnapshot> for FolderPlace {
    fn from(place: FolderPlaceSnapshot) -> Self {
        Self {
            dir: place.name.map(|name| (place.cluster, name)),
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
    // One 255-byte catalog title, the longest hint and a separating space.
    pub const LABEL_BYTES: usize = 255 + HINT_BYTES + 1;

    pub const EMPTY: Self = Self {
        origin: [FolderPlaceSnapshot {
            cluster: 0,
            name: None,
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
        self.catalog_origin = None;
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

    pub fn folder_name(&self) -> Name {
        self.page
            .path
            .place
            .dir
            .map_or(Name::EMPTY, |(_, name)| Name::new(name))
    }

    pub fn snapshot_origin(&mut self) {
        self.index.unpin();
        self.catalog_origin = None;
        if self.metadata {
            if PAGED {
                self.scan.origin = self.scan.page;
            }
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
            self.index.unpin();
            if PAGED && (self.scan.origin != self.scan.page || self.scan.target.is_some()) {
                self.scan.reset();
                self.scan.replay = self.scan.origin;
                self.scan.restore = slot;
                self.scan.target = Some(0);
                self.work.owner = DirectoryOwner::Idle;
                self.index.next_page();
                self.index.open(LibraryView::AllTracks);
                self.show_index(ui, 0);
                return;
            }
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

    // A non-playable status row uses the FIFO-serviced label renderer.
    // The empty-directory retry screen draws both lines without servicing TX.
    pub fn status_row(&self, ui: &Ui) -> Option<&'static str> {
        if !PAGED {
            return None;
        }
        let playing = ui.music_playing_index().is_some();
        if self.metadata {
            if self.scan.target.is_some() || self.index.rows() == 0 && !self.scan.progress.complete
            {
                return Some("Loading");
            }
            if playing && self.index.rows() == 0 {
                return Some("Empty list");
            }
        } else if self.page.len == 0 {
            if self.page.status == Directory::Unreadable {
                return playing.then_some("Cannot read");
            }
            if !self.page.end {
                return Some("Loading");
            }
            return playing.then_some("Empty folder");
        }
        None
    }

    fn listing(&self, ui: &Ui, directory: Directory) -> Directory {
        if self.status_row(ui).is_some() {
            Directory::Loaded {
                folders: 1,
                tracks: 0,
            }
        } else {
            directory
        }
    }

    fn show_index(&self, ui: &mut Ui, at: usize) {
        ui.set_music_directory(
            self.listing(ui, self.index.directory()),
            self.index.nested(),
            at,
            self.index.list(),
        );
    }
    fn publish(&self, ui: &mut Ui) {
        let path = &self.page.path;
        ui.set_music_directory(
            self.listing(ui, self.page.status),
            path.depth != 0,
            path.place.selected,
            path.place.list,
        );
    }
    pub fn entry(&self, index: usize) -> Option<Entry> {
        if self.metadata {
            (!PAGED || self.scan.target.is_none())
                .then(|| self.index.entry(index))
                .flatten()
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
            if let Some(status) = self.status_row(ui) {
                status
            } else {
                self.row_title(i)
            }
        } else {
            ""
        }
    }

    pub fn row_title(&self, index: usize) -> &str {
        if self.metadata {
            self.index.title(index)
        } else {
            self.page.title(index)
        }
    }

    /// Read adjacent names from the published window without advancing the scan.
    pub fn row_labels(&self, selected: usize, service: &mut dyn FnMut()) -> [&str; 4] {
        let mut rows = [""; 4];
        if self.visible {
            let base = selected & !3;
            for (row, title) in rows.iter_mut().enumerate() {
                service();
                *title = self.row_title(base + row);
            }
        }
        rows
    }
    pub fn display_row<'a>(
        &'a self,
        index: usize,
        buffer: &'a mut [u8; Self::LABEL_BYTES],
    ) -> &'a str {
        let title = self.row_title(index);
        if !self.metadata {
            return title;
        }
        let len = self.index.hint(index, buffer.first_chunk_mut().unwrap());
        if len == 0 {
            return title;
        }
        buffer[len] = b' ';
        buffer[len + 1..][..title.len()].copy_from_slice(title.as_bytes());
        core::str::from_utf8(&buffer[..len + 1 + title.len()]).unwrap_or(title)
    }

    pub fn input(&mut self, ui: &mut Ui, event: Event) -> Service {
        self.input_serviced(ui, event, &mut || {})
    }

    pub fn input_serviced(
        &mut self,
        ui: &mut Ui,
        event: Event,
        service: &mut dyn FnMut(),
    ) -> Service {
        let old = ui.music_index();
        let awake = !ui.asleep();
        let browsing = !ui.music_now_playing();
        ui.input(event);
        if !awake {
            return Service::Idle;
        }
        self.restore_first = 0;
        if self.visible && browsing && !ui.music_now_playing() {
            let len = if self.metadata {
                self.index.rows()
            } else {
                self.page.len as i32
            };
            let movement = match event {
                Event::Rotate(n) if PAGED => n,
                Event::Next if old as i32 + 1 == len => 1,
                Event::Previous if old == 0 => -1,
                _ => ui.music_index() as i32 - old as i32,
            };
            if event == Event::Back {
                let nested = if self.metadata {
                    self.index.nested()
                } else {
                    self.page.path.depth != 0
                };
                self.scan.restore = 0;
                if !nested {
                    self.visible = false;
                    self.metadata = false;
                }
            } else if movement != 0 {
                if self.metadata {
                    if PAGED && !self.index.nested() {
                        self.move_catalog(ui, old as i32, movement, service);
                    }
                } else if !self.page.depth_limit {
                    let at = if PAGED {
                        (self.page.path.place.selected as i32).saturating_add(movement)
                    } else {
                        old as i32 + movement
                    };
                    self.move_folder(ui, at);
                }
            }
        }
        match ui.take_library() {
            Some(LibraryCommand::Retry)
                if PAGED
                    && self.visible
                    && (if self.metadata {
                        !self.scan.progress.complete
                    } else {
                        !self.page.end
                    }) => {}
            Some(LibraryCommand::Retry) => return Service::Remount,
            Some(LibraryCommand::Open(LibraryView::Folders)) => {
                self.visible = true;
                self.metadata = false;
                self.publish(ui);
            }
            Some(LibraryCommand::Open(view)) => {
                self.visible = true;
                self.metadata = true;
                if PAGED && let Some(target) = &mut self.scan.target {
                    *target = 0;
                }
                self.index.open_serviced(view, service);
                self.show_index(ui, 0);
            }
            _ => {}
        }
        let status = self.visible && self.status_row(ui).is_some();
        let path = &mut self.page.path;
        match ui.take_music() {
            Some(MusicCommand::Enter(_)) if status => {}
            Some(MusicCommand::Enter(i)) if self.metadata => {
                self.index.enter_serviced(i, service);
                self.show_index(ui, 0);
            }
            Some(MusicCommand::Up) if self.metadata => {
                let pos = self.index.up_serviced(service).unwrap_or(0);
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
                    dir: self.page.entries[i].map(|e| (e.first_cluster(), e.name)),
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
                core::mem::swap(&mut path.place, &mut path.parents[path.depth]);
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
    fn move_folder(&mut self, ui: &mut Ui, at: i32) {
        let f = &mut self.page;
        let width = PAGE_ENTRIES as i32;
        if !PAGED && at < 0 && f.path.place.page > 0 {
            f.path.place.page -= 1;
            f.path.place.selected = 0;
            self.rewind();
        } else if PAGED && at < 0 && f.path.place.page > 0 {
            let absolute = (i32::from(f.path.place.page) * width + at).max(0);
            f.path.place.page = (absolute / width) as u16;
            f.path.place.selected = (absolute % width) as usize;
            self.rewind();
        } else {
            let mut row = at.max(0) as usize;
            if row >= PAGE_ENTRIES
                && let Some(first) = f.next
            {
                f.path.place.page += 1;
                row -= PAGE_ENTRIES;
                f.clear_page();
                f.insert(first);
                // Catalog work may have borrowed the shared cursor since lookahead.
                if PAGED {
                    self.work
                        .cursor
                        .as_mut()
                        .unwrap()
                        .resume(self.scan.after_next);
                    self.work.owner = DirectoryOwner::Folder;
                    f.skip = 0;
                }
            }
            f.path.place.selected = if PAGED && f.end {
                row.min(f.len.saturating_sub(1))
            } else {
                row
            };
        }
        self.publish(ui);
    }

    // Every window has its own sorted groups. A negative target counts from
    // the end of the previous window, whose row count isn't known yet.
    fn move_catalog(&mut self, ui: &mut Ui, old: i32, movement: i32, service: &mut dyn FnMut()) {
        let scan = &mut self.scan;
        let target = scan.target.unwrap_or(old).saturating_add(movement);
        if scan.target.is_some() {
            scan.target = Some(target);
            return;
        }
        if target < 0 && scan.page > 0 {
            let previous = scan.page - 1;
            scan.reset();
            scan.replay = previous;
            self.work.owner = DirectoryOwner::Idle;
            scan.target = Some(target);
        } else if target >= self.index.rows() && !scan.progress.complete && !scan.progress.full {
            // The wheel can outrun the first prefix reads. Resolve the requested
            // row once this window's ordering and group count are known.
            scan.target = Some(target);
            self.show_index(ui, 0);
            return;
        } else if target >= self.index.rows() && scan.progress.full {
            scan.target = Some(target - self.index.rows());
            scan.advance();
        } else {
            return;
        }
        if ui.music_playing_index().is_some() && self.catalog_origin.is_some() {
            self.index.pin(service);
        }
        self.index.next_page();
        self.show_index(ui, 0);
    }

    pub fn poll<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        ui: &mut Ui,
        stage: &mut [u8; 512],
    ) -> Result<bool, fat::Error<D::Error>> {
        if ui.music_playing_index().is_some() {
            return Ok(self.poll_browse(volume, ui, stage, &mut || {}));
        }
        if !self.metadata && self.visible && !self.page.end && self.page.next.is_none() {
            return self.read_page(volume, ui, self.page.len, self.page.folders);
        }
        self.poll_catalog(volume, ui, stage, &mut || {})
    }

    #[cfg_attr(feature = "player", inline(never))]
    #[cfg_attr(not(feature = "player"), inline(always))]
    fn poll_catalog<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        ui: &mut Ui,
        stage: &mut [u8; 512],
        service: &mut dyn FnMut(),
    ) -> Result<bool, fat::Error<D::Error>> {
        let finished = self.scan.progress.complete;
        let selected = self.index.selection(ui.music_index());
        let inserted = self
            .scan
            .poll(volume, &mut self.work, &mut self.index, stage, service)?;
        if PAGED && let Some(target) = self.scan.target {
            if !self.scan.progress.full && !self.scan.progress.complete {
                return Ok(false);
            }
            let rows = self.index.rows();
            if self.scan.progress.full
                && (self.scan.replay > 0 || (self.metadata && target >= rows))
            {
                if self.scan.replay > 0 {
                    self.scan.replay -= 1;
                } else {
                    self.scan.target = Some(target - rows);
                }
                if ui.music_playing_index().is_some() && self.catalog_origin.is_some() {
                    self.index.pin(service);
                }
                self.scan.advance();
                self.index.next_page();
                return Ok(false);
            }
            self.scan.target = None;
            if self.scan.restore != 0 {
                let slot = core::mem::take(&mut self.scan.restore);
                self.restore_catalog(ui, slot);
                return Ok(true);
            }
            if self.metadata {
                let at = if target < 0 {
                    (rows + target).max(0)
                } else {
                    target
                };
                self.show_index(ui, at as usize);
                return Ok(true);
            }
        } else if self.metadata && (inserted || PAGED && !finished && self.scan.progress.complete) {
            let at = selected
                .and_then(|slot| self.index.position(slot))
                .unwrap_or(0);
            self.show_index(ui, at);
            return Ok(true);
        }
        Ok(false)
    }
    #[inline(never)]
    pub fn poll_browse<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        ui: &mut Ui,
        stage: &mut [u8; 512],
        service: &mut dyn FnMut(),
    ) -> bool {
        self.poll_browse_with(volume, ui, stage, service, |_| false)
            .unwrap_or(false)
    }

    pub fn poll_browse_with<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        ui: &mut Ui,
        stage: &mut [u8; 512],
        service: &mut dyn FnMut(),
        pending: impl Fn(&fat::Error<D::Error>) -> bool,
    ) -> Result<bool, fat::Error<D::Error>> {
        self.poll_browse_shared(volume, ui, stage, service, &pending)
    }

    #[inline(never)]
    fn poll_browse_shared<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        ui: &mut Ui,
        stage: &mut [u8; 512],
        service: &mut dyn FnMut(),
        pending: &dyn Fn(&fat::Error<D::Error>) -> bool,
    ) -> Result<bool, fat::Error<D::Error>> {
        if PAGED && self.visible && self.metadata && !ui.music_now_playing() {
            return match self.poll_catalog(volume, ui, stage, service) {
                Ok(dirty) => Ok(dirty),
                Err(e) if pending(&e) => Err(e),
                Err(_) => {
                    ui.set_music_directory(Directory::Unreadable, false, 0, 0);
                    self.scan.progress.complete = true;
                    self.scan.target = None;
                    Ok(true)
                }
            };
        }
        if !self.visible
            || self.metadata
            || ui.music_now_playing()
            || self.page.next.is_some()
            || self.page.end
        {
            return Ok(false);
        }
        match self.read_page(volume, ui, self.page.len, self.page.folders) {
            Ok(dirty) => Ok(dirty),
            Err(e) if pending(&e) => Err(e),
            Err(_) => {
                self.page.status = Directory::Unreadable;
                self.publish(ui);
                Ok(true)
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
            .poll(volume, &mut self.work, cfg!(feature = "player"))?;
        if PAGED && self.page.next.is_some() {
            self.scan.after_next = self.work.cursor.as_ref().unwrap().position();
        }
        if PAGED && !self.page.depth_limit && (self.page.next.is_some() || self.page.end) {
            let row = self.page.path.place.selected;
            if row >= self.page.len {
                self.move_folder(ui, row as i32);
                return Ok(true);
            }
        }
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
    after_next: DirectoryPosition,
    page: u32,
    origin: u32,
    restore: u8,
    replay: u32,
    target: Option<i32>,
    positions: [DirectoryPosition; MAX_DEPTH + 1],
    depth: usize,
    // Root has an empty stem. Traversal and catalog replay refill deeper
    // breadcrumbs before visiting the files that refer to them.
    folders: [AliasStem; if PAGED { MAX_DEPTH + 1 } else { 0 }],
    pending: Option<Entry>,
    file: Option<FileCursor>,
    progress: IndexProgress,
}

impl CatalogScan {
    pub const EMPTY: Self = Self {
        after_next: DirectoryPosition::EMPTY,
        page: 0,
        origin: 0,
        restore: 0,
        replay: 0,
        target: None,
        positions: [DirectoryPosition::EMPTY; MAX_DEPTH + 1],
        depth: 0,
        folders: [[0; 8]; if PAGED { MAX_DEPTH + 1 } else { 0 }],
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

    fn advance(&mut self) {
        self.progress.full = false;
        self.page += 1;
    }

    fn reset(&mut self) {
        self.page = 0;
        self.restore = 0;
        self.replay = 0;
        self.target = None;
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
        service: &mut dyn FnMut(),
    ) -> Result<bool, fat::Error<D::Error>> {
        if self.progress.complete || self.progress.full {
            return Ok(false);
        }
        if let Some(file) = self.file.as_mut() {
            let n = match volume.poll_file(file, 0, stage) {
                Ok(FileStep::Pending) => return Ok(false),
                Ok(FileStep::Read(n)) => n,
                Err(e @ fat::Error::Device(_)) => return Err(e),
                Err(_) => 0,
            };
            return Ok(self.parse(index, &stage[..n], service));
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
                self.visit(volume, work, &entry);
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

    #[inline(never)]
    fn visit<D: BlockDevice>(
        &mut self,
        volume: &OwnedFat32<D>,
        work: &mut DirectoryWork,
        entry: &Entry,
    ) {
        let entry = *entry;
        self.positions[self.depth] = work.cursor.as_ref().unwrap().position();
        if !visible_entry(entry, cfg!(feature = "player")) {
            return;
        }
        if entry.is_dir() {
            if self.depth < MAX_DEPTH
                && volume
                    .begin_directory(&mut work.cursor, Some(entry))
                    .is_ok()
            {
                self.depth += 1;
                if PAGED {
                    self.folders[self.depth] = alias_stem(entry.name);
                }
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
    // Keep tag parser temporaries off the stack throughout the SD poll.
    #[inline(never)]
    fn parse(&mut self, index: &mut Compact, stage: &[u8], service: &mut dyn FnMut()) -> bool {
        let entry = self.pending.as_ref().unwrap();
        if PAGED {
            service();
        }
        let alias = Name::new(entry.name);
        let mut inserted = false;
        let tags = match entry {
            #[cfg(feature = "player")]
            entry if mp3_entry(*entry) => crate::mp3::index_prefix(stage, entry.size),
            #[cfg(feature = "player")]
            entry if flac_entry(*entry) => crate::flac::index_prefix(stage, entry.size),
            _ => Tags::checked_wave_prefix(stage, entry.size),
        };
        if let Some(tags) = tags {
            let title = entry.long_name().unwrap_or_else(|| alias.text());
            if PAGED {
                service();
            }
            let names = if PAGED {
                HintNames {
                    filename: alias_stem(entry.name),
                    folder: self.folders[self.depth],
                    top_folder: if self.depth == 0 {
                        [0; 8]
                    } else {
                        self.folders[1]
                    },
                }
            } else {
                HintNames::EMPTY
            };
            inserted = index.insert_serviced(entry.file_key(), tags, title, names, service);
            self.progress.tracks += usize::from(inserted);
            if !inserted {
                // Keep the first file of the next window. The shared sector
                // may be overwritten by playback before the next request.
                self.progress.full = true;
                return false;
            }
        } else {
            self.progress.skipped += 1;
        }
        self.pending = None;
        self.file = None;
        inserted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_follow_the_published_folder_window() {
        let mut player = Folders::EMPTY;
        player.visible = true;
        for (i, name) in [
            *b"ALBUM\0\0\0\0\0\0\0",
            *b"FIRST.WAV\0\0\0",
            *b"SECOND.WAV\0\0",
            *b"THIRD.WAV\0\0\0",
            *b"FOURTH.WAV\0\0",
        ]
        .into_iter()
        .enumerate()
        {
            let entry = if i == 0 {
                Entry::from_directory(2)
            } else {
                Entry::from_file(i as u32 + 2, 100)
            };
            player.page.insert(entry);
            player.page.aliases[i] = Name(name);
        }
        assert_eq!(
            player.row_labels(3, &mut || {}),
            ["ALBUM", "FIRST.WAV", "SECOND.WAV", "THIRD.WAV"]
        );
        assert_eq!(player.row_labels(4, &mut || {}), ["FOURTH.WAV", "", "", ""]);
        player.visible = false;
        assert_eq!(player.row_labels(4, &mut || {}), [""; 4]);
    }

    #[test]
    fn labels_follow_catalog_group_and_track_order() {
        let mut player = Folders::EMPTY;
        player.visible = true;
        player.metadata = true;
        for (i, artist, album, title) in [
            (2, "B", "Records", "Later"),
            (1, "A", "Album", "First"),
            (3, "A", "Album", "Second"),
        ] {
            player.index.insert_serviced(
                Entry::from_file(i, 100).file_key(),
                Tags {
                    artist,
                    album,
                    title,
                    ..Tags::default()
                },
                "TRACK.WAV",
                HintNames::EMPTY,
                &mut || {},
            );
        }
        player.index.open(LibraryView::Artists);
        assert_eq!(player.row_labels(1, &mut || {}), ["A", "B", "", ""]);
        player.index.enter(0);
        assert_eq!(player.row_labels(0, &mut || {}), ["Album", "", "", ""]);
        player.index.enter(0);
        assert_eq!(
            player.row_labels(1, &mut || {}),
            ["First", "Second", "", ""]
        );
    }
}
