//! Folder-first scheduler for the integrated RX64 image.
use super::*;
mod fallback;
use opendac::ui::{Event, MusicRow};

use super::compact::{
    AliasStem, GroupCutoff, HINT_BYTES, HintNames, alias_stem, fallback, group_order,
};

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

#[derive(Clone, Copy)]
struct EdgeRow {
    title: [u8; 40],
    len: u8,
    kind: MusicRow,
    key: (u32, u32),
}

impl EdgeRow {
    const EMPTY: Self = Self {
        title: [0; 40],
        len: 0,
        kind: MusicRow::Track,
        key: (0, 0),
    };
}

/// Two labels from the window just left by the cursor.
pub struct BrowserEdge {
    rows: [EdgeRow; 2],
    previous: bool,
    pending: bool,
}

impl BrowserEdge {
    pub const EMPTY: Self = Self {
        rows: [EdgeRow::EMPTY; 2],
        previous: false,
        pending: false,
    };

    fn clear(&mut self) {
        self.rows[0].len = 0;
        self.rows[1].len = 0;
        self.pending = false;
    }
}

// Cleared as a unit on every mount. No borrowed volume data survives reset.
#[derive(Clone, Copy)]
#[repr(u8)]
// Fixed scratch slots have no allocator. Host fixtures omit the player captions.
#[cfg_attr(not(feature = "player"), allow(clippy::large_enum_variant))]
enum Listing {
    Empty,
    Files {
        child: u32,
        place: FolderPlace,
        rows: [Option<Entry>; PAGE_ENTRIES],
        next: Option<Entry>,
        position: DirectoryPosition,
        #[cfg(feature = "player")]
        captions: [[u8; 41]; PAGE_ENTRIES],
    },
    Tags(super::compact::Snapshot, IndexProgress),
}
#[derive(Clone, Copy)]
struct Slot {
    key: [u32; 3],
    listing: Listing,
    focus: u8,
}
pub struct Pages {
    slots: [Slot; 3],
    order: [u8; 3],
}
impl Pages {
    const EMPTY: Self = Self {
        slots: [Slot {
            key: [0; 3],
            listing: Listing::Empty,
            focus: 0,
        }; 3],
        order: [0; 3],
    };
    fn clear(&mut self) {
        self.order = [0; 3];
        for slot in &mut self.slots {
            slot.listing = Listing::Empty;
        }
    }
    fn find(&self, key: [u32; 3]) -> Option<usize> {
        self.slots
            .iter()
            .position(|s| s.key == key && !matches!(s.listing, Listing::Empty))
    }
    #[inline(never)]
    fn access(&mut self, key: [u32; 3], insert: bool) -> Option<&mut Slot> {
        let i = match self.find(key) {
            Some(i) => i,
            None if insert => self
                .order
                .iter()
                .position(|&n| n == 0)
                .unwrap_or_else(|| self.order.iter().position(|&n| n == 3).unwrap()),
            None => return None,
        };
        let old = self.order[i];
        for rank in &mut self.order {
            if *rank > 0 && (old == 0 || *rank < old) {
                *rank += 1;
            }
        }
        self.order[i] = 1;
        self.slots[i].key = key;
        Some(&mut self.slots[i])
    }
}

pub struct BrowserCache {
    prefetch: Option<(u32, u16)>,
    entry: Option<Entry>,
    position: DirectoryPosition,
    ready: bool,
    quiet: bool,
    quiet_at: u32,
}

impl BrowserCache {
    const EMPTY: Self = Self {
        prefetch: None,
        entry: None,
        position: DirectoryPosition::EMPTY,
        ready: false,
        quiet: false,
        quiet_at: 0,
    };
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FolderBack {
    Idle,
    Parent(u32),
    Grandparent(u32),
    Name(u32),
    Row(u32),
}

#[repr(C)]
pub struct Folders {
    pub origin: [FolderPlaceSnapshot; MAX_DEPTH + 1],
    pub origin_depth: usize,
    pub back: FolderBack,
    pub catalog_origin: Option<CatalogView>,
    pub restore_first: u32,
    pub index: Compact,
    pub metadata: bool,
    pub scan: CatalogScan,
    pub page: Folder,
    pub work: DirectoryWork,
    pub visible: bool,
    pub request: Option<MusicCommand>,
    pub edge: BrowserEdge,
    pub cache: [BrowserCache; PAGED as usize],
    pub pages: [Pages; PAGED as usize],
}
impl Folders {
    // One 255-byte catalog title, the longest hint and a separating space.
    pub const LABEL_BYTES: usize = 255 + HINT_BYTES + 1 + 6;

    pub const EMPTY_CACHE: [BrowserCache; PAGED as usize] = [BrowserCache::EMPTY; PAGED as usize];
    pub const EMPTY_EDGE: BrowserEdge = BrowserEdge::EMPTY;
    pub const EMPTY_BACK: FolderBack = FolderBack::Idle;

    pub const EMPTY: Self = Self {
        origin: [FolderPlaceSnapshot {
            cluster: 0,
            name: None,
            page: 0,
            row: 0,
        }; MAX_DEPTH + 1],
        origin_depth: 0,
        back: Self::EMPTY_BACK,
        catalog_origin: None,
        restore_first: 0,
        index: Compact::EMPTY,
        metadata: false,
        scan: CatalogScan::EMPTY,
        page: Folder::EMPTY,
        work: DirectoryWork::EMPTY,
        visible: false,
        request: None,
        edge: Self::EMPTY_EDGE,
        pages: [const { Pages::EMPTY }; PAGED as usize],
        cache: Self::EMPTY_CACHE,
    };

    pub fn reset(&mut self, ui: &mut Ui, status: Directory) {
        #[cfg(feature = "mount-index")]
        if let Some(m) = self.scan.mounted.as_deref_mut() {
            m.reset();
        }
        self.visible = false;
        self.cancel_prefetch();
        if let Some(cache) = self.cache.first_mut() {
            self.pages[0].clear();
            cache.quiet_at = 0;
            cache.quiet = false;
        }
        self.edge.clear();
        self.catalog_origin = None;
        self.restore_first = 0;
        self.back = FolderBack::Idle;
        self.request = None;
        self.metadata = false;
        self.page.path.place = FolderPlace::ROOT;
        self.page.path.depth = 0;
        self.rewind();
        self.scan.reset();
        self.scan.groups = Groups::EMPTY;
        self.index.clear();
        ui.set_card_status(status);
        // The owner already retired playback before resetting its listings.
        ui.take_music();
        if let Some(LibraryCommand::Open(view)) = ui.take_library() {
            self.open(ui, view, &mut || {});
        }
    }
    pub fn folder_title(&self, index: usize) -> &str {
        #[cfg(feature = "player")]
        if self.page.entries[index].is_some_and(|e| e.labeled) {
            let caption = &self.page.captions[index];
            if caption[0] != 0 {
                return core::str::from_utf8(&caption[1..][..caption[0] as usize]).unwrap_or("");
            }
        }
        self.page.title(index)
    }

    pub fn folder_name(&self) -> Name {
        self.page
            .path
            .place
            .dir
            .map_or(Name::EMPTY, |(_, name)| Name::new(name))
    }

    // Ungrouped records can rebuild either Albums or Artists. Scoped scans
    // use their representative clusters. FAT clusters occupy only 28 bits.
    fn catalog_key(&self, page: u32) -> [u32; 3] {
        let [a, b] = if self.scan.groups.active {
            self.scan.groups.keys
        } else {
            [u32::MAX - 1, 0]
        };
        [a, b, page]
    }

    #[inline(never)]
    fn save_tags(&mut self) {
        if PAGED
            && (self.scan.progress.full || self.scan.progress.complete)
            && self.scan.target.is_none()
            && self
                .index
                .cacheable(self.scan.groups.active && self.scan.groups.depth() < 2)
        {
            let key = self.catalog_key(self.scan.page);
            let slot = self.pages[0].access(key, true).unwrap();
            slot.listing = Listing::Tags(super::compact::Snapshot::EMPTY, self.scan.progress);
            if let Listing::Tags(saved, _) = &mut slot.listing {
                self.index.snapshot(saved);
            }
        }
    }

    #[inline(never)]
    fn load_tags(&mut self, page: u32, service: &mut dyn FnMut()) {
        let key = self.catalog_key(page);
        if PAGED
            && let Some(slot) = self.pages[0].access(key, false)
            && let Listing::Tags(saved, progress) = &slot.listing
        {
            self.scan.reset();
            self.work.owner = DirectoryOwner::Idle;
            self.index.recover(saved, service);
            self.scan.progress = *progress;
            self.scan.page = page;
        }
    }

    fn open_groups(&mut self, groups: Groups) {
        #[cfg(feature = "mount-index")]
        if let Some(m) = self.scan.mounted.as_deref_mut() {
            m.require_names = m.catalog.needs_names(groups.keys[1]);
        }
        if groups.standalone() {
            self.index.open(LibraryView::Albums);
        } else {
            self.index.open(LibraryView::Artists);
        }
        self.index.set_depth(groups.depth());
    }

    fn restart_groups(
        &mut self,
        ui: &mut Ui,
        groups: Groups,
        target: i32,
        page: u32,
        service: &mut dyn FnMut(),
    ) {
        if ui.music_playing_index().is_some() && self.catalog_origin.is_some() {
            self.index.pin(service);
        }
        self.edge.clear();
        self.save_tags();
        self.scan.reset();
        self.scan.groups = groups;
        self.scan.target = Some(target);
        self.scan.replay = page;
        self.work.owner = DirectoryOwner::Idle;
        self.index.next_page();
        self.open_groups(groups);
        self.load_tags(page, service);
        if self.scan.target.is_none() {
            self.show_index(ui, target.max(0) as usize);
            return;
        }
        self.show_index(ui, 0);
    }

    pub fn snapshot_origin(&mut self) {
        self.index.unpin();
        self.catalog_origin = None;
        if self.metadata {
            if PAGED {
                self.scan.origin = self.scan.page;
                self.scan.origin_groups = self.scan.groups;
            }
            self.catalog_origin = Some(self.index.view_state());
        } else {
            let path = &self.page.path;
            self.origin_depth = path.depth;
            // Beyond the cached ancestors, FAT supplies the path back.
            for i in 0..path.depth.min(MAX_DEPTH) {
                self.origin[i] = path.parents[i].into();
            }
            self.origin[path.depth.min(MAX_DEPTH)] = path.place.into();
        }
    }

    pub fn restore_catalog(&mut self, ui: &mut Ui, slot: u8) {
        self.edge.clear();
        if let Some(view) = self.catalog_origin {
            self.visible = true;
            self.metadata = true;
            self.index.unpin();
            if PAGED
                && (self.scan.groups != self.scan.origin_groups
                    || self.scan.origin != self.scan.page
                    || self.scan.target.is_some()
                    || self.index.rows() == 0 && !self.scan.progress.complete)
            {
                self.scan.reset();
                self.scan.groups = self.scan.origin_groups;
                self.scan.replay = self.scan.origin;
                self.scan.restore = slot;
                self.scan.target = Some(0);
                self.work.owner = DirectoryOwner::Idle;
                self.index.next_page();
                if self.scan.groups.active {
                    self.open_groups(self.scan.groups);
                } else {
                    self.index.open(LibraryView::AllTracks);
                }
                self.show_index(ui, 0);
                return;
            }
            self.index.restore_view(view);
            self.show_index(ui, self.index.position(slot).unwrap_or(0));
        }
    }

    pub fn restore_folder(&mut self, ui: &mut Ui, first: u32) {
        self.edge.clear();
        self.cancel_prefetch();
        self.visible = true;
        self.metadata = false;
        let current = FolderPlaceSnapshot::from(self.page.path.place);
        let restored = self.origin[self.origin_depth.min(MAX_DEPTH)];
        if current.cluster != restored.cluster
            || current.page != restored.page
            || self.page.depth_limit
            || self.back != FolderBack::Idle
            || self.page.path.depth != self.origin_depth
        {
            let path = &mut self.page.path;
            path.depth = self.origin_depth;
            for i in 0..path.depth.min(MAX_DEPTH) {
                path.parents[i] = self.origin[i].into();
            }
            path.place = restored.into();
            self.back = FolderBack::Idle;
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

    /// Use the player's monotonic microsecond clock. Arm only after real input.
    pub fn note_input_time(&mut self, now: u64, event: Event) {
        if let Some(cache) = self.cache.first_mut()
            && matches!(
                event,
                Event::Rotate(..)
                    | Event::Next
                    | Event::Previous
                    | Event::Select
                    | Event::Back
                    | Event::WheelClick
                    | Event::WheelHold
            )
            && event != Event::Rotate(0)
        {
            cache.quiet_at = (now as u32).wrapping_add(100_000).max(1);
            cache.quiet = false;
        }
    }

    pub fn set_poll_time(&mut self, now: u64) {
        if let Some(cache) = self.cache.first_mut() {
            cache.quiet =
                cache.quiet_at != 0 && (now as u32).wrapping_sub(cache.quiet_at) < (1 << 31);
        }
    }

    #[inline(never)]
    fn cancel_prefetch(&mut self) {
        if let Some(cache) = self.cache.first_mut() {
            cache.prefetch = None;
            if self.work.owner == DirectoryOwner::Prefetch {
                self.work.owner = DirectoryOwner::Idle;
            }
        }
    }

    fn file_key(&self) -> [u32; 3] {
        let place = &self.page.path.place;
        [
            u32::MAX,
            place.dir.map_or(0, |dir| dir.0),
            u32::from(place.page),
        ]
    }
    #[inline(never)]
    fn save_files(&mut self, focus: usize, entering: u32) -> Option<FolderPlace> {
        if !PAGED {
            return None;
        }
        let key = self.file_key();
        // Touch the immediate parent before every insertion, including Back.
        // A saved child link also locates the parent beyond the breadcrumb array.
        let pages = &mut self.pages[0];
        let mut parent = None;
        if key[1] != 0 {
            for slot in &pages.slots {
                if let Listing::Files { child, place, .. } = &slot.listing
                    && *child == key[1]
                {
                    parent = Some(*place);
                    pages.access(slot.key, false);
                    break;
                }
            }
        }
        if matches!(self.page.status, Directory::Loaded { .. })
            && (self.page.end || self.page.next.is_some())
        {
            let slot = pages.access(key, true).unwrap();
            slot.focus = focus.min(2) as u8;
            let mut place = self.page.path.place;
            place.selected = place.selected.min(PAGE_ENTRIES - 1);
            slot.listing = Listing::Files {
                child: entering,
                place,
                rows: self.page.entries,
                next: self.page.next,
                position: self.scan.after_next,
                #[cfg(feature = "player")]
                captions: self.page.captions,
            };
        }
        parent
    }
    #[inline(never)]
    fn load_files(&mut self, service: &mut dyn FnMut(), restore: bool) -> bool {
        let mut key = self.file_key();
        if PAGED && restore {
            let pages = &self.pages[0];
            let mut rank = 4;
            for (slot, &age) in pages.slots.iter().zip(&pages.order) {
                if age != 0 && age < rank && slot.key[0] == u32::MAX && slot.key[1] == key[1] {
                    key = slot.key;
                    rank = age;
                }
            }
        }
        if PAGED
            && let Some(slot) = self.pages[0].access(key, false)
            && let Listing::Files {
                place,
                child: _,
                rows,
                next,
                position,
                #[cfg(feature = "player")]
                captions,
            } = &slot.listing
        {
            self.page.clear_page();
            for entry in rows.iter().flatten() {
                service();
                self.page.insert(*entry);
            }
            self.page.next = *next;
            self.page.end = next.is_none();
            self.scan.after_next = *position;
            #[cfg(feature = "player")]
            {
                self.page.captions = *captions;
            }
            if restore {
                self.page.path.place = *place;
            }
            self.cancel_prefetch();
            return true;
        }
        false
    }

    fn publish_visit(&self, ui: &mut Ui) {
        self.publish(ui);
        if PAGED && let Some(i) = self.pages[0].find(self.file_key()) {
            let selected = self.page.path.place.selected;
            let min = (selected + 3).saturating_sub(self.page.len).min(selected);
            let focus = usize::from(self.pages[0].slots[i].focus).clamp(min, selected);
            ui.set_music_viewport_focus(focus);
        }
    }

    fn take_prefetch(&mut self) -> bool {
        let mut reordered = false;
        let place = self.page.path.place;
        if let Some(cache) = self.cache.first_mut()
            && cache.prefetch == Some((place.dir.map_or(0, |dir| dir.0), place.page))
            && cache.ready
            && let Some(entry) = cache.entry
        {
            reordered = entry.is_dir() && self.page.len > self.page.folders;
            self.page.insert(entry);
            self.work.cursor.as_mut().unwrap().resume(cache.position);
            self.work.owner = DirectoryOwner::Folder;
            self.page.skip = 0;
        }
        self.cancel_prefetch();
        reordered
    }

    // Only called after the active view has no work. The cursor owner is
    // separate from catalog and demand reads, whose checkpoints stay intact.
    #[inline(never)]
    fn prefetch<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        ui: &Ui,
    ) -> Result<bool, fat::Error<D::Error>> {
        let Some(cache) = self.cache.first_mut() else {
            return Ok(false);
        };
        if !cache.quiet
            || self.page.depth_limit
            || !matches!(self.page.status, Directory::Loaded { .. })
            || ui.asleep()
        {
            return Ok(false);
        }
        let path = &self.page.path;
        let child = self
            .page
            .source(path.place.selected)
            .filter(|e| e.is_dir() && (PAGED || path.depth < MAX_DEPTH));
        let target = if let Some(entry) = child {
            (entry.first_cluster(), 0)
        } else if self.page.next.is_some() {
            (path.place.dir.map_or(0, |dir| dir.0), path.place.page + 1)
        } else {
            return Ok(false);
        };
        if self.pages[0]
            .find([u32::MAX, target.0, u32::from(target.1)])
            .is_some()
            || cache.prefetch == Some(target) && cache.ready
        {
            return Ok(false);
        }
        if cache.prefetch != Some(target) || self.work.owner != DirectoryOwner::Prefetch {
            if child.is_some() {
                if volume
                    .begin_directory(&mut self.work.cursor, child)
                    .is_err()
                {
                    cache.prefetch = Some(target);
                    cache.entry = None;
                    cache.ready = true;
                    return Ok(false);
                }
            } else {
                self.work
                    .cursor
                    .as_mut()
                    .unwrap()
                    .resume(self.scan.after_next);
            }
            self.work.owner = DirectoryOwner::Prefetch;
            cache.prefetch = Some(target);
            cache.entry = None;
            cache.ready = false;
        }
        let cursor = self.work.cursor.as_mut().unwrap();
        match volume.poll_dir(cursor) {
            Ok(DirectoryStep::Entry(entry)) if visible_entry(entry, cfg!(feature = "player")) => {
                cache.entry = Some(entry);
                cache.position = cursor.position();
                cache.ready = true;
            }
            Ok(DirectoryStep::End) => cache.ready = true,
            Err(error @ fat::Error::Device(_)) => return Err(error),
            Err(_) => cache.ready = true,
            _ => {}
        }
        Ok(true)
    }

    pub fn progress(&self) -> IndexProgress {
        self.scan.progress
    }

    // A non-playable status row uses the FIFO-serviced label renderer.
    pub fn status_row(&self, _ui: &Ui) -> Option<&'static str> {
        if !PAGED {
            return None;
        }
        if self.metadata {
            if self.scan.target.is_some() || self.index.rows() == 0 && !self.scan.progress.complete
            {
                return Some("Loading");
            }
        } else if self.back != FolderBack::Idle
            || self.edge.pending && !self.edge.previous
            || self.page.len == 0 && !self.page.end
        {
            return Some("Loading");
        }
        None
    }

    // A crossing starts with just the lookahead entry. Wait for stable
    // neighbors and pager before replacing the previous OLED frame.
    pub fn listing_pending(&self, ui: &Ui) -> bool {
        self.status_row(ui).is_some()
            || PAGED
                && !self.metadata
                && self.page.path.place.page > 0
                && !self.page.end
                && self.page.next.is_none()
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
            self.index.list() ^ self.scan.page.wrapping_mul(0x100_0000) ^ self.scan.groups.keys[1],
        );
    }
    fn publish(&self, ui: &mut Ui) {
        let path = &self.page.path;
        ui.set_music_directory(
            self.listing(ui, self.page.status),
            path.depth != 0,
            path.place.selected,
            path.place.dir.map_or(0, |dir| dir.0),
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

    pub fn browser_parent<'a>(&'a self, alias: &'a mut Name) -> &'a str {
        if self.metadata {
            self.index.parent()
        } else if let Some((_, name)) = self.page.path.place.dir {
            *alias = Name::new(name);
            alias.text()
        } else {
            "SD CARD"
        }
    }

    pub fn browser_position(&self, index: usize) -> (u32, u32) {
        if self.metadata {
            if self.scan.page != 0 {
                return (0, 0);
            }
            let total = if self.scan.progress.complete && !self.scan.progress.full {
                self.index.rows() as u32
            } else {
                0
            };
            (index as u32 + 1, total)
        } else {
            let offset = u32::from(self.page.path.place.page) * PAGE_ENTRIES as u32;
            (
                offset + index as u32 + 1,
                if self.page.end {
                    offset + self.page.len as u32
                } else {
                    0
                },
            )
        }
    }

    fn browser_len(&self) -> i32 {
        if self.metadata {
            self.index.rows()
        } else {
            self.page.len as i32
        }
    }

    fn browser_kind(&self, index: usize) -> MusicRow {
        if self.metadata {
            self.index.row_kind()
        } else if index < self.page.folders {
            MusicRow::Folder
        } else {
            MusicRow::Track
        }
    }

    pub fn browser_row<'a>(
        &'a self,
        index: i32,
        buffer: &'a mut [u8; Self::LABEL_BYTES],
    ) -> (&'a str, MusicRow, (u32, u32)) {
        let len = self.browser_len();
        if (0..len).contains(&index) {
            let index = index as usize;
            (
                self.display_row(index, buffer),
                self.browser_kind(index),
                self.browser_key(index),
            )
        } else {
            let edge = if self.edge.previous {
                index + 2
            } else {
                index - len
            };
            if let Some(row) = self.edge.rows.get(edge as usize).filter(|row| row.len != 0) {
                (
                    core::str::from_utf8(&row.title[..usize::from(row.len)]).unwrap_or(""),
                    row.kind,
                    row.key,
                )
            } else {
                ("", MusicRow::Track, (0, 0))
            }
        }
    }

    fn browser_key(&self, index: usize) -> (u32, u32) {
        if matches!(self.browser_kind(index), MusicRow::Track) {
            let entry = if self.metadata {
                self.index.entry(index)
            } else {
                self.page.source(index)
            };
            entry.map_or((0, 0), |entry| (entry.first_cluster(), entry.size))
        } else {
            (0, 0)
        }
    }

    #[inline(never)]
    fn remember_edge(&mut self, forward: bool, service: &mut dyn FnMut()) {
        let start = if forward { self.browser_len() - 2 } else { 0 };
        let mut buffer = [0; Self::LABEL_BYTES];
        for slot in 0..2 {
            service();
            let index = start + slot as i32;
            let mut row = EdgeRow::EMPTY;
            if (0..self.browser_len()).contains(&index) {
                let index = index as usize;
                let label = self.display_row(index, &mut buffer);
                let len = label.floor_char_boundary(row.title.len());
                row.title[..len].copy_from_slice(&label.as_bytes()[..len]);
                row.len = len as u8;
                row.kind = self.browser_kind(index);
                row.key = self.browser_key(index);
            }
            self.edge.rows[slot] = row;
        }
        self.edge.previous = forward;
        self.edge.pending = true;
    }

    fn place_edge(&mut self, ui: &mut Ui) {
        if core::mem::take(&mut self.edge.pending) {
            let focus = if self.edge.previous {
                (ui.music_index() + self.edge.rows.iter().filter(|row| row.len != 0).count()).min(2)
            } else {
                0
            };
            ui.set_music_viewport_focus(focus);
        }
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
        let start = super::compact::prefix(self.index.row_number(index), buffer);
        let len = self
            .index
            .hint(index, buffer[6..].first_chunk_mut().unwrap());
        if len == 0 && start == 6 {
            return title;
        }
        let at = if len == 0 {
            6
        } else {
            buffer[6 + len] = b' ';
            7 + len
        };
        buffer[at..][..title.len()].copy_from_slice(title.as_bytes());
        core::str::from_utf8(&buffer[start..at + title.len()]).unwrap_or(title)
    }

    fn open(&mut self, ui: &mut Ui, view: LibraryView, service: &mut dyn FnMut()) {
        self.edge.clear();
        self.cancel_prefetch();
        self.visible = true;
        self.metadata = view != LibraryView::Folders;
        if self.metadata {
            #[cfg(feature = "mount-index")]
            if let Some(m) = self.scan.mounted.as_deref_mut() {
                m.view = view;
                if m.collecting {
                    self.scan.target = Some(0);
                    self.show_index(ui, 0);
                    return;
                }
                if m.catalog.ready()
                    && view == LibraryView::AllTracks
                    && !self.scan.groups.active
                    && self.index.rows() == 0
                {
                    self.scan.progress.complete = false;
                }
                if m.catalog.ready() && matches!(view, LibraryView::Artists | LibraryView::Albums) {
                    let mut groups = Groups {
                        active: true,
                        ..Groups::EMPTY
                    };
                    if view == LibraryView::Albums {
                        groups.keys[0] = u32::MAX;
                    }
                    self.restart_groups(ui, groups, 0, 0, service);
                    return;
                }
            }
            if PAGED
                && (self.scan.groups.active
                    || matches!(view, LibraryView::Artists | LibraryView::Albums)
                        && self.scan.page != 0)
            {
                self.restart_groups(ui, Groups::root(view), 0, 0, service);
            }
            if PAGED && let Some(target) = &mut self.scan.target {
                *target = 0;
            }
            // Resolve the initial grouping before accepting a child
            // selection, even if the background scan has only just begun.
            if PAGED
                && matches!(view, LibraryView::Artists | LibraryView::Albums)
                && !self.scan.progress.complete
            {
                self.scan.target = Some(0);
            }
            self.index.open_serviced(view, service);
            self.show_index(ui, 0);
        } else {
            self.publish(ui);
        }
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
        let focus = (old as i32 - ui.music_viewport_start()).clamp(0, 2) as usize;
        let awake = !ui.asleep();
        let browsing = ui.music_list_open();
        ui.input(event);
        if !awake && event != Event::Stop {
            if event == Event::Play {
                // Native output follows transport directly, including while browsing.
                ui.take_music();
            }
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
            if matches!(event, Event::Back | Event::WheelHold) {
                let nested = if self.metadata {
                    self.index.nested()
                } else {
                    self.page.path.depth != 0
                };
                self.edge.clear();
                self.cancel_prefetch();
                #[cfg(feature = "mount-index")]
                if self.scan.mounted.as_deref().is_some_and(|m| m.collecting) {
                    // Back cancels the destination. Keep building in the background.
                    self.scan.target = None;
                }
                if PAGED && self.scan.target.is_some() {
                    if ui.music_playing_index().is_some() && self.catalog_origin.is_some() {
                        self.index.pin(service);
                    }
                    self.scan.reset();
                    self.work.owner = DirectoryOwner::Idle;
                    self.index.next_page();
                }
                self.scan.restore = 0;
                if !nested {
                    if !self.metadata && !self.page.end && self.page.next.is_none() {
                        self.rewind();
                        self.page.path.place = FolderPlace::ROOT;
                    }
                    self.visible = false;
                    self.metadata = false;
                }
            } else if movement != 0 && (self.metadata || self.back == FolderBack::Idle) {
                if self.metadata {
                    if PAGED && (!self.index.nested() || self.scan.groups.active) {
                        self.move_catalog(ui, old as i32, movement, service);
                    }
                } else if !self.page.depth_limit {
                    let at = if PAGED {
                        (self.page.path.place.selected as i32).saturating_add(movement)
                    } else {
                        old as i32 + movement
                    };
                    self.move_folder(ui, at, service);
                }
            }
        }
        match ui.take_library() {
            Some(LibraryCommand::Retry) => return Service::Remount,
            Some(LibraryCommand::Open(view)) => self.open(ui, view, service),
            _ => {}
        }
        let status = self.visible && self.status_row(ui).is_some();
        match ui.take_music() {
            Some(MusicCommand::Enter(_)) if status => {}
            Some(MusicCommand::Enter(i)) if self.metadata => {
                self.edge.clear();
                if PAGED && self.scan.groups.active {
                    let mut groups = self.scan.groups;
                    let depth = groups.depth();
                    if depth < 2
                        && let Some(first) = self.index.representative(i)
                    {
                        groups.keys[depth] = first;
                        groups.rows[depth] = i as u8;
                        groups.pages[depth] = self.scan.page;
                        self.restart_groups(ui, groups, 0, 0, service);
                    }
                    return Service::Idle;
                }
                self.index.enter_serviced(i, service);
                self.show_index(ui, 0);
            }
            Some(MusicCommand::Up) if self.metadata => {
                self.edge.clear();
                if PAGED && self.scan.groups.active && self.scan.groups.depth() > 0 {
                    let mut groups = self.scan.groups;
                    let depth = groups.depth() - 1;
                    groups.keys[depth] = 0;
                    self.restart_groups(
                        ui,
                        groups,
                        i32::from(groups.rows[depth]),
                        groups.pages[depth],
                        service,
                    );
                    return Service::Idle;
                }
                let pos = self.index.up_serviced(service).unwrap_or(0);
                self.show_index(ui, pos);
            }
            Some(MusicCommand::Enter(i)) if self.visible => {
                self.edge.clear();
                if !PAGED && self.page.path.depth == MAX_DEPTH {
                    ui.set_music_directory(Directory::TooDeep, true, 0, 0);
                    self.page.depth_limit = true;
                    return Service::Idle;
                }
                let Some(dir) = self.page.entries[i].map(|e| (e.first_cluster(), e.name)) else {
                    return Service::Idle;
                };
                self.save_files(focus, dir.0);
                if self.page.path.depth < MAX_DEPTH {
                    let path = &mut self.page.path;
                    path.parents[path.depth] = path.place;
                }
                let path = &mut self.page.path;
                path.depth += 1;
                path.place = FolderPlace {
                    dir: Some(dir),
                    ..FolderPlace::ROOT
                };
                self.rewind();
                if !self.load_files(service, true) {
                    self.take_prefetch();
                }
                self.publish_visit(ui);
            }
            Some(MusicCommand::Up) if self.page.depth_limit => {
                self.page.depth_limit = false;
                self.publish_visit(ui);
            }
            Some(MusicCommand::Up) if self.page.path.depth > 0 && self.back == FolderBack::Idle => {
                self.edge.clear();
                self.cancel_prefetch();
                let parent = self.save_files(focus, 0);
                let path = &mut self.page.path;
                if PAGED && path.depth > MAX_DEPTH && parent.is_none() {
                    self.back = FolderBack::Parent(path.place.dir.unwrap().0);
                    self.rewind();
                } else {
                    path.depth -= 1;
                    path.place = parent.unwrap_or_else(|| path.parents[path.depth]);
                    self.rewind();
                    self.load_files(service, false);
                }
                self.publish_visit(ui);
            }
            Some(cmd @ (MusicCommand::Start(_) | MusicCommand::Stop)) => {
                self.request = Some(cmd);
                return Service::Flush;
            }
            _ => {}
        }
        Service::Idle
    }
    fn move_folder(&mut self, ui: &mut Ui, at: i32, service: &mut dyn FnMut()) {
        let width = PAGE_ENTRIES as i32;
        if PAGED
            && (at < 0 && self.page.path.place.page > 0 || at >= width && self.page.next.is_some())
        {
            self.save_files(0, 0);
            self.remember_edge(at >= width, service);
        }
        let f = &mut self.page;
        if !PAGED && at < 0 && f.path.place.page > 0 {
            f.path.place.page -= 1;
            f.path.place.selected = 0;
            self.rewind();
        } else if PAGED && at < 0 && f.path.place.page > 0 {
            let absolute = (i32::from(f.path.place.page) * width + at).max(0);
            let page = (absolute / width) as u16;
            if page + 1 != f.path.place.page {
                self.edge.clear();
            }
            f.path.place.page = page;
            f.path.place.selected = (absolute % width) as usize;
            self.rewind();
            if self.load_files(service, false) && self.edge.pending {
                self.edge.pending = false;
                self.publish(ui);
                ui.set_music_viewport_focus(0);
                return;
            }
        } else {
            let mut row = at.max(0) as usize;
            if row >= PAGE_ENTRIES
                && let Some(first) = f.next
            {
                f.path.place.page += 1;
                row -= PAGE_ENTRIES;
                if row >= PAGE_ENTRIES || !self.load_files(service, false) {
                    let f = &mut self.page;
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
                    row += usize::from(self.take_prefetch() && row == 0);
                }
            }
            let f = &mut self.page;
            f.path.place.selected = if PAGED && f.end {
                row.min(f.len.saturating_sub(1))
            } else {
                row
            };
        }
        self.publish(ui);
        if self.edge.previous {
            self.place_edge(ui);
        }
    }

    // A negative target counts back from the previous window's unknown end.
    fn move_catalog(&mut self, ui: &mut Ui, old: i32, movement: i32, service: &mut dyn FnMut()) {
        let scan = &self.scan;
        let target = scan.target.unwrap_or(old).saturating_add(movement);
        if scan.target.is_some() {
            self.scan.target = Some(target);
            return;
        }
        let (page, at) = if target < 0 && scan.page > 0 {
            (scan.page - 1, target)
        } else if target >= self.index.rows() && !scan.progress.complete && !scan.progress.full {
            self.scan.target = Some(target);
            self.show_index(ui, 0);
            return;
        } else if target >= self.index.rows() && scan.progress.full {
            (scan.page + 1, target - self.index.rows())
        } else {
            return;
        };
        self.remember_edge(target >= 0, service);
        self.save_tags();
        // A restored full window has no suspended file cursor. Replay on
        // a miss, while fresh sequential scans keep their lookahead.
        if target >= 0 && (self.scan.pending.is_some() || self.scan.rescan_groups()) {
            self.advance_catalog();
        } else {
            self.scan.reset();
            self.scan.replay = page;
            self.work.owner = DirectoryOwner::Idle;
        }
        if ui.music_playing_index().is_some() && self.catalog_origin.is_some() {
            self.index.pin(service);
        }
        self.index.next_page();
        // A fast turn can span multiple windows. Resolve those normally.
        if at == 0 || at == -1 {
            self.load_tags(page, service);
        }
        self.scan.target = Some(at);
        self.show_index(ui, 0);
    }

    fn advance_catalog(&mut self) {
        if self.scan.rescan_groups() {
            self.index.advance_group_cutoff(&mut self.scan.cutoff);
            self.scan.overflow = false;
            self.scan.progress.folders = 0;
            self.scan.progress.skipped = 0;
            self.work.owner = DirectoryOwner::Idle;
        }
        self.scan.advance();
    }

    pub fn poll<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        ui: &mut Ui,
        stage: &mut [u8; 512],
    ) -> Result<bool, fat::Error<D::Error>> {
        if ui.music_playing_index().is_some()
            || PAGED && !self.metadata && self.back != FolderBack::Idle
        {
            return Ok(self.poll_browse(volume, ui, stage, &mut || {}));
        }
        if !self.metadata && self.visible && !self.page.end && self.page.next.is_none() {
            return self.read_page(volume, ui, &mut || {});
        }
        if self.visible && !self.metadata && !ui.music_now_playing() && self.prefetch(volume, ui)? {
            return Ok(false);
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
        #[cfg(feature = "player")]
        if let Some(dirty) = self.scan.label_page(
            volume,
            (self.visible && !self.metadata).then_some(&mut self.page),
            stage,
            service,
        )? {
            return Ok(dirty);
        }
        #[cfg(feature = "mount-index")]
        if self.scan.mounted.as_deref().is_some_and(|m| m.collecting) {
            self.scan
                .poll(volume, &mut self.work, &mut self.index, stage, service)?;
            let m = self.scan.mounted.as_deref_mut().unwrap();
            // Abandon speculative indexing on the first coverage gap. The
            // normal paged browser can already serve a much larger card.
            if self.scan.progress.skipped != 0 {
                m.catalog.invalidate();
            }
            if self.scan.progress.complete || m.catalog.rejected() {
                m.catalog.finish();
                m.collecting = false;
                let view = m.view;
                let target = self.scan.target;
                self.scan.reset();
                self.work.owner = DirectoryOwner::Idle;
                if self.metadata {
                    self.open(ui, view, service);
                    if target.is_some() {
                        self.scan.target = target;
                    }
                } else if self.scan.mounted.as_deref().unwrap().catalog.ready() {
                    self.scan.progress.complete = true;
                }
                return Ok(self.metadata);
            }
            return Ok(false);
        }
        let finished = self.scan.progress.complete;
        let selected = self.index.selection(ui.music_index());
        let inserted = self
            .scan
            .poll(volume, &mut self.work, &mut self.index, stage, service)?;
        // Retain the in-memory path for small cards. An overflowing group
        // view needs a full-card pass to determine its ordered first page.
        if PAGED
            && self.metadata
            && self.scan.progress.full
            && self.scan.page == 0
            && !self.scan.groups.active
            && self.scan.restore == 0
            && self.index.groups()
        {
            let at = self.scan.target.unwrap_or(ui.music_index() as i32);
            self.restart_groups(
                ui,
                Groups::root(self.index.view_state().view),
                at,
                0,
                service,
            );
            return Ok(true);
        }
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
                    self.remember_edge(true, service);
                    self.scan.target = Some(target - rows);
                }
                if ui.music_playing_index().is_some() && self.catalog_origin.is_some() {
                    self.index.pin(service);
                }
                if self.scan.pending.is_none()
                    && !self.scan.using_index()
                    && !self.scan.rescan_groups()
                {
                    let page = self.scan.page + 1;
                    let target = self.scan.target;
                    self.scan.reset();
                    self.scan.target = target;
                    self.scan.replay = page;
                    self.work.owner = DirectoryOwner::Idle;
                } else {
                    self.advance_catalog();
                }
                self.index.next_page();
                return Ok(false);
            }
            self.scan.target = None;
            if self.metadata && target < -rows && self.scan.page > 0 {
                self.move_catalog(ui, 0, target + rows, service);
                return Ok(false);
            }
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
                self.place_edge(ui);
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
        #[cfg(feature = "player")]
        if self.visible
            && !self.metadata
            && !ui.music_now_playing()
            && (self.page.end || self.page.next.is_some())
        {
            return self
                .scan
                .label_page(volume, Some(&mut self.page), stage, service)
                .map(|dirty| dirty.unwrap_or(false));
        }
        if PAGED && self.visible && self.metadata && !ui.music_now_playing() {
            return match self.poll_catalog(volume, ui, stage, service) {
                Ok(dirty) => Ok(dirty),
                Err(e) if pending(&e) => Err(e),
                Err(_) => {
                    self.pages[0].clear();
                    #[cfg(feature = "mount-index")]
                    if let Some(m) = self.scan.mounted.as_deref_mut() {
                        m.catalog.invalidate();
                        m.collecting = false;
                        m.checkpoints = super::checkpoints::Checkpoints::EMPTY;
                    }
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
        match self.read_page(volume, ui, service) {
            Ok(dirty) => Ok(dirty),
            Err(e) if pending(&e) => Err(e),
            Err(_) => {
                self.back = FolderBack::Idle;
                if let Some(pages) = self.pages.first_mut() {
                    pages.clear();
                }
                self.page.status = Directory::Unreadable;
                self.page.end = true;
                self.publish(ui);
                Ok(true)
            }
        }
    }

    /// Resolve the parent's alias from its own directory entry, then find the
    /// child in the parent listing. Each step shares the normal FAT cursor.
    #[inline(never)]
    fn read_back<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        ui: &mut Ui,
    ) -> Result<bool, fat::Error<D::Error>> {
        self.back = match self.back {
            FolderBack::Parent(child) => {
                let parent = volume
                    .parent_cluster(child)?
                    .ok_or(fat::Error::NotDirectory)?;
                let path = &mut self.page.path;
                path.depth -= 1;
                path.place = FolderPlace {
                    dir: Some((parent, Entry::from_directory(parent).name)),
                    ..FolderPlace::ROOT
                };
                FolderBack::Grandparent(child)
            }
            FolderBack::Grandparent(child) => {
                let parent = self.page.path.place.dir.unwrap().0;
                let grandparent = volume.parent_cluster(parent)?.map(Entry::from_directory);
                volume.begin_directory(&mut self.work.cursor, grandparent)?;
                self.work.owner = DirectoryOwner::Back;
                FolderBack::Name(child)
            }
            FolderBack::Name(child) if self.work.owner != DirectoryOwner::Back => {
                FolderBack::Grandparent(child)
            }
            FolderBack::Name(child) => {
                let place = &mut self.page.path.place;
                let parent = place.dir.unwrap().0;
                match volume.poll_dir(self.work.cursor.as_mut().unwrap())? {
                    DirectoryStep::Entry(entry)
                        if entry.is_dir() && entry.first_cluster() == parent =>
                    {
                        place.dir = Some((parent, entry.name));
                        FolderBack::Row(child)
                    }
                    DirectoryStep::End => return Err(fat::Error::NotFound),
                    _ => return Ok(false),
                }
            }
            FolderBack::Row(child) => {
                self.page
                    .poll(volume, &mut self.work, cfg!(feature = "player"))?;
                let next = self.page.next;
                if next.is_none() && !self.page.end {
                    return Ok(false);
                }
                if let Some(row) = self.page.entries.iter().position(|entry| {
                    entry.is_some_and(|entry| entry.is_dir() && entry.first_cluster() == child)
                }) {
                    if next.is_some() {
                        self.scan.after_next = self.work.cursor.as_ref().unwrap().position();
                    }
                    self.page.path.place.selected = row;
                    self.back = FolderBack::Idle;
                    self.publish(ui);
                    return Ok(true);
                }
                let next = next.ok_or(fat::Error::NotFound)?;
                self.page.path.place.page += 1;
                self.page.clear_page();
                self.page.insert(next);
                self.page.skip = 0;
                return Ok(false);
            }
            FolderBack::Idle => return Ok(false),
        };
        Ok(false)
    }

    #[inline(never)]
    fn read_page<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        ui: &mut Ui,
        service: &mut dyn FnMut(),
    ) -> Result<bool, fat::Error<D::Error>> {
        if PAGED && self.back != FolderBack::Idle {
            return self.read_back(volume, ui);
        }
        #[cfg(feature = "mount-index")]
        if self.work.owner != DirectoryOwner::Folder {
            let [_, directory, page] = self.file_key();
            if page != 0
                && let Some(m) = self.scan.mounted.as_deref()
                && let Some((start, position)) = m.checkpoints.nearest(directory, page as u16)
                && let Some(cursor) = &mut self.work.cursor
            {
                cursor.resume(position);
                self.work.owner = DirectoryOwner::Folder;
                self.page.skip =
                    (page as usize - usize::from(start)) * PAGE_ENTRIES + self.page.len;
            }
        }
        let old = self.page.len;
        let was_end = self.page.end;
        let folders = self.page.folders;
        match self
            .page
            .poll(volume, &mut self.work, cfg!(feature = "player"))
        {
            Ok(_) => {}
            Err(fat::Error::DirectoryTooLarge) => {
                self.page.status = Directory::TooLarge;
                self.page.end = true;
                self.publish(ui);
                return Ok(true);
            }
            Err(e) => return Err(e),
        }
        #[cfg(feature = "mount-index")]
        if old + 1 == PAGE_ENTRIES && self.page.len == PAGE_ENTRIES {
            let [_, directory, page] = self.file_key();
            if page % 2 == 1
                && page < u32::from(u16::MAX)
                && let Some(m) = self.scan.mounted.as_deref_mut()
            {
                // The following entry's long name has yet to be read.
                let position = self.work.cursor.as_ref().unwrap().position();
                m.checkpoints.remember(directory, page as u16 + 1, position);
            }
        }
        if PAGED && self.page.next.is_some() {
            self.scan.after_next = self.work.cursor.as_ref().unwrap().position();
        }
        if PAGED && !self.page.depth_limit && (self.page.next.is_some() || self.page.end) {
            let row = self.page.path.place.selected;
            if row >= self.page.len {
                self.move_folder(ui, row as i32, service);
                return Ok(true);
            }
        }
        if self.edge.pending && (self.page.next.is_some() || self.page.end) {
            self.edge.pending = false;
            self.publish(ui);
            ui.set_music_viewport_focus(0);
            return Ok(true);
        }
        if !self.visible
            || self.page.depth_limit
            || old == self.page.len && was_end == self.page.end
        {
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

// Representatives are first clusters on this mount. Replay finds the
// first matching file without keeping another copy of its variable-length tags.
#[derive(Clone, Copy, PartialEq)]
struct Groups {
    active: bool,
    keys: [u32; 2],
    rows: [u8; 2],
    pages: [u32; 2],
}
impl Groups {
    const EMPTY: Self = Self {
        active: false,
        keys: [0; 2],
        rows: [0; 2],
        pages: [0; 2],
    };
    fn root(view: LibraryView) -> Self {
        Self {
            active: matches!(view, LibraryView::Artists | LibraryView::Albums),
            keys: [
                if view == LibraryView::Albums {
                    u32::MAX
                } else {
                    0
                },
                0,
            ],
            ..Self::EMPTY
        }
    }

    fn standalone(self) -> bool {
        self.keys[0] == u32::MAX
    }

    fn depth(self) -> usize {
        usize::from(self.keys[0] != 0) + usize::from(self.keys[1] != 0)
    }
}

#[cfg(feature = "player")]
enum TagScan {
    Wave,
    Flac(crate::flac::IndexScan),
    Mp3(crate::mp3::IndexScan),
}

#[cfg(feature = "player")]
impl TagScan {
    fn reset(&mut self, entry: Entry) {
        if flac_entry(entry) {
            match self {
                Self::Flac(scan) => scan.reset(),
                _ => *self = Self::Flac(crate::flac::IndexScan::EMPTY),
            }
        } else if mp3_entry(entry) {
            match self {
                Self::Mp3(scan) => scan.reset(),
                _ => *self = Self::Mp3(crate::mp3::IndexScan::EMPTY),
            }
        } else {
            *self = Self::Wave;
        }
    }

    fn next_sector(&self) -> Option<u32> {
        match self {
            Self::Flac(scan) => scan.next_sector(),
            Self::Mp3(scan) => scan.next_sector(),
            Self::Wave => Some(0),
        }
    }

    fn tags<'a>(&'a self, data: &'a [u8], size: u32) -> Option<Tags<'a>> {
        match self {
            Self::Flac(scan) => scan.tags(),
            Self::Mp3(scan) => scan.tags(),
            Self::Wave => Tags::checked_wave_prefix(data, size),
        }
    }
}

/// A single large directory cursor is shared with the foreground browser.
/// Saved positions sit at entry boundaries, so a partially read long name
/// can be safely reread after the visible browser preempts the catalog.
pub struct CatalogScan {
    #[cfg(feature = "mount-index")]
    mounted: Option<&'static mut Mounted>,
    groups: Groups,
    origin_groups: Groups,
    cutoff: GroupCutoff,
    overflow: bool,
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
    path_names: fallback::Path,
    folders: [AliasStem; if PAGED { MAX_DEPTH + 1 } else { 0 }],
    pending: Option<Entry>,
    file: Option<FileCursor>,
    #[cfg(feature = "player")]
    tag_scan: TagScan,
    #[cfg(feature = "player")]
    label: u32,
    progress: IndexProgress,
}

impl CatalogScan {
    pub const EMPTY: Self = Self {
        #[cfg(feature = "mount-index")]
        mounted: None,
        groups: Groups::EMPTY,
        origin_groups: Groups::EMPTY,
        cutoff: GroupCutoff { album: 0, end: 0 },
        overflow: false,
        after_next: DirectoryPosition::EMPTY,
        page: 0,
        origin: 0,
        restore: 0,
        replay: 0,
        target: None,
        positions: [DirectoryPosition::EMPTY; MAX_DEPTH + 1],
        depth: 0,
        path_names: fallback::Path::EMPTY,
        folders: [[0; 8]; if PAGED { MAX_DEPTH + 1 } else { 0 }],
        pending: None,
        file: None,
        #[cfg(feature = "player")]
        tag_scan: TagScan::Wave,
        #[cfg(feature = "player")]
        label: 0,
        progress: IndexProgress {
            tracks: 0,
            folders: 0,
            complete: false,
            full: false,
            skipped: 0,
        },
    };

    fn using_index(&self) -> bool {
        #[cfg(feature = "mount-index")]
        if let Some(m) = self.mounted.as_deref() {
            return self.groups.active
                && m.catalog.ready()
                && (self.groups.keys[1] == 0 || !m.require_names);
        }
        false
    }
    fn rescan_groups(&self) -> bool {
        PAGED && self.groups.active && self.groups.depth() < 2 && !self.using_index()
    }

    fn advance(&mut self) {
        self.progress.full = false;
        self.page += 1;
    }

    #[inline(never)]
    fn reset(&mut self) {
        #[cfg(feature = "player")]
        {
            self.label = 0;
        }
        #[cfg(feature = "mount-index")]
        if let Some(m) = self.mounted.as_deref_mut() {
            m.offset = 0;
            if m.collecting {
                m.catalog = super::mount::Catalog::EMPTY;
            }
        }
        self.page = 0;
        self.restore = 0;
        self.replay = 0;
        self.target = None;
        self.cutoff = GroupCutoff::default();
        self.overflow = false;
        self.depth = 0;
        self.pending = None;
        self.file = None;
        self.progress = IndexProgress::default();
    }

    #[inline(never)]
    fn poll_tags<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        stage: &mut [u8; 512],
        service: &mut dyn FnMut(),
    ) -> Result<Option<usize>, fat::Error<D::Error>> {
        #[cfg(not(feature = "player"))]
        let _ = service;
        let file = self.file.as_mut().unwrap();
        #[cfg(feature = "player")]
        let offset = match self.tag_scan.next_sector() {
            Some(offset) => u64::from(offset),
            None => return Ok(Some(0)),
        };
        #[cfg(not(feature = "player"))]
        let offset = 0;
        let n = match volume.poll_file(file, offset, stage) {
            Ok(FileStep::Pending) => return Ok(None),
            Ok(FileStep::Read(n)) => n,
            Err(e @ fat::Error::Device(_)) => return Err(e),
            Err(_) => 0,
        };
        #[cfg(feature = "player")]
        if n != 0 && !matches!(self.tag_scan, TagScan::Wave) {
            service();
            let data = &stage[..n];
            let size = file.byte_len() as u32;
            match &mut self.tag_scan {
                TagScan::Flac(scan) => scan.read_sector(data, size),
                TagScan::Mp3(scan) => scan.read_sector(data, size),
                TagScan::Wave => {}
            }
            if self.tag_scan.next_sector().is_some() {
                return Ok(None);
            }
        }
        Ok(Some(n))
    }

    #[cfg(feature = "player")]
    fn start_tags<D: BlockDevice>(&mut self, volume: &OwnedFat32<D>, entry: Entry) {
        self.file = volume.file_cursor(entry).ok();
        self.tag_scan.reset(entry);
    }

    // Reuse the catalog decoder while browsing. A suspended catalog file
    // restarts from its retained entry, including at a full window boundary.
    #[cfg(feature = "player")]
    #[inline(never)]
    fn label_page<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        page: Option<&mut Folder>,
        stage: &mut [u8; 512],
        service: &mut dyn FnMut(),
    ) -> Result<Option<bool>, fat::Error<D::Error>> {
        let row = page.and_then(|p| {
            p.entries
                .iter_mut()
                .flatten()
                .zip(&mut p.captions)
                .find(|(e, _)| !e.is_dir() && !e.labeled)
        });
        let Some((row, caption)) = row else {
            if self.label != 0 {
                self.label = 0;
                self.file = None;
                if let Some(entry) = self.pending {
                    self.start_tags(volume, entry);
                }
            }
            return Ok(None);
        };
        caption[0] = 0;
        if self.label == 0 || self.label != row.first_cluster() {
            self.label = row.first_cluster().max(1);
            self.start_tags(volume, *row);
        }
        if self.file.is_none() {
            row.labeled = true;
            return Ok(Some(false));
        }
        let Some(n) = self.poll_tags(volume, stage, service)? else {
            return Ok(Some(false));
        };
        row.labeled = true;
        let Some(tags) = self.tags(row, &stage[..n]) else {
            return Ok(Some(false));
        };
        let mut buf = [0; 6];
        let start =
            super::compact::prefix(u32::from(tags.track.unwrap_or(0).wrapping_sub(1)), &mut buf);
        let alias = Name::new(row.name);
        let title = if opendac::ui::readable_music_label(tags.title) {
            tags.title
        } else {
            if start == 6 {
                return Ok(Some(false));
            }
            row.long_name().unwrap_or_else(|| alias.text())
        };
        let prefix = &buf[start..];
        let n = title.floor_char_boundary(40 - prefix.len());
        caption[0] = (n + prefix.len()) as u8;
        caption[1..][..prefix.len()].copy_from_slice(prefix);
        caption[1 + prefix.len()..][..n].copy_from_slice(&title.as_bytes()[..n]);
        Ok(Some(false))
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
        if self.file.is_some() {
            return match self.poll_tags(volume, stage, service)? {
                Some(n) => Ok(self.parse(index, &stage[..n], service)),
                None => Ok(false),
            };
        }
        #[cfg(feature = "mount-index")]
        if self.using_index() {
            return Ok(self.indexed_row(volume, index, service));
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
                    if self.rescan_groups() {
                        self.progress.tracks += index.rows() as usize;
                    }
                    self.progress.full = self.overflow;
                    self.progress.complete = !self.overflow;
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
                    let alias = Name::new(entry.name);
                    self.path_names.enter(
                        self.depth,
                        entry.long_name().unwrap_or_else(|| alias.text()),
                    );
                }
                self.positions[self.depth] = work.cursor.as_ref().unwrap().position();
                self.progress.folders += 1;
            } else {
                self.progress.skipped += 1;
            }
        } else if let Ok(file) = volume.file_cursor(entry) {
            self.pending = Some(entry);
            self.file = Some(file);
            #[cfg(feature = "player")]
            self.tag_scan.reset(entry);
        } else {
            self.progress.skipped += 1;
        }
    }
    fn tags<'a>(&'a self, entry: &Entry, stage: &'a [u8]) -> Option<Tags<'a>> {
        #[cfg(feature = "player")]
        return self.tag_scan.tags(stage, entry.size);
        #[cfg(not(feature = "player"))]
        Tags::checked_wave_prefix(stage, entry.size)
    }
    fn catalog_tags<'a>(
        &'a self,
        entry: &'a Entry,
        stage: &'a [u8],
        alias: &'a Name,
    ) -> Option<Tags<'a>> {
        let tags = self.tags(entry, stage)?;
        Some(if PAGED {
            self.path_names.fill(
                self.depth,
                entry.long_name().unwrap_or_else(|| alias.text()),
                tags,
            )
        } else {
            tags
        })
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
        #[cfg(feature = "mount-index")]
        if self.mounted.as_deref().is_some_and(|m| m.collecting) {
            let m = self.mounted.take().unwrap();
            if let Some(tags) = self.catalog_tags(entry, stage, &alias) {
                let artist = fallback(tags.album_artist, fallback(tags.artist, "Unknown Artist"));
                let album = fallback(tags.album, "Unknown Album");
                let codec = if flac_entry(*entry) {
                    1
                } else if mp3_entry(*entry) {
                    2
                } else {
                    0
                };
                m.catalog.add(
                    entry.file_key(),
                    codec,
                    artist,
                    album,
                    tags.disc,
                    tags.track,
                );
                m.catalog.note_title(tags.title);
                self.progress.tracks += 1;
            } else {
                self.progress.skipped += 1;
            }
            self.mounted = Some(m);
            self.pending = None;
            self.file = None;
            return false;
        }
        let grouped = PAGED && self.groups.active && !self.using_index();
        let depth = self.groups.depth();
        let mut overflow = self.overflow;
        let mut cutoff = self.cutoff;
        let tags = self.catalog_tags(entry, stage, &alias);
        if let Some(tags) = tags {
            if grouped && depth < 2 {
                let (album, artist) = tag_key(tags);
                if depth == 1
                    && !self.groups.standalone()
                    && cutoff.end == 0
                    && entry.first_cluster() == self.groups.keys[0]
                {
                    index.set_group_cutoff(&mut cutoff, (&[], artist));
                }
                let floor = index.group_cutoff(cutoff);
                if depth != 1 || self.groups.standalone() || floor.1 == artist {
                    let key = if depth == 0 {
                        (artist, &[][..])
                    } else {
                        (album, artist)
                    };
                    if group_order(key, floor).is_gt() {
                        index.insert_group(entry.file_key(), key, &mut overflow, service);
                    }
                }
                self.cutoff = cutoff;
                self.overflow = overflow;
                self.pending = None;
                self.file = None;
                return false;
            }
            if grouped {
                // Advance retries the first matching track on the next
                // window before any other file. It anchors that window.
                let matches = if index.rows() == 0 {
                    self.page > 0 || entry.first_cluster() == self.groups.keys[1]
                } else {
                    index.matches_track_group(tag_key(tags))
                };
                if !matches {
                    self.pending = None;
                    self.file = None;
                    return false;
                }
            }
            let title = entry.long_name().unwrap_or_else(|| alias.text());
            if PAGED {
                service();
            }
            let names = if PAGED && !self.using_index() {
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
                // Keep the first file of the next window. The scanners retain their
                // tags, while WAV can reread the shared sector.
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

fn tag_key(tags: Tags<'_>) -> (&[u8], &[u8]) {
    (
        fallback(tags.album, "Unknown Album").as_bytes(),
        fallback(tags.album_artist, fallback(tags.artist, "Unknown Artist")).as_bytes(),
    )
}

#[cfg(feature = "mount-index")]
pub struct Mounted {
    catalog: super::mount::Catalog,
    checkpoints: super::checkpoints::Checkpoints,
    collecting: bool,
    require_names: bool,
    view: LibraryView,
    offset: u16,
}

#[cfg(feature = "mount-index")]
const _: () = assert!(core::mem::size_of::<Mounted>() <= 20480 - 512);

#[cfg(feature = "mount-index")]
impl Mounted {
    pub const EMPTY: Self = Self {
        catalog: super::mount::Catalog::EMPTY,
        checkpoints: super::checkpoints::Checkpoints::EMPTY,
        collecting: false,
        require_names: false,
        view: LibraryView::Folders,
        offset: 0,
    };
    fn reset(&mut self) {
        *self = Self::EMPTY;
        self.collecting = true;
    }
}

#[cfg(feature = "mount-index")]
impl CatalogScan {
    pub fn attach(&mut self, storage: &'static mut Mounted) {
        self.mounted = Some(storage);
    }

    fn indexed_row<D: BlockDevice>(
        &mut self,
        volume: &OwnedFat32<D>,
        index: &mut Compact,
        service: &mut dyn FnMut(),
    ) -> bool {
        let m = self.mounted.as_deref_mut().unwrap();
        let mut keys = self.groups.keys;
        let standalone = keys[0] == u32::MAX;
        if standalone {
            keys[0] = 0;
        }
        let Some((file, codec, artist, album)) =
            m.catalog.row(keys, standalone, usize::from(m.offset))
        else {
            self.progress.complete = true;
            return false;
        };
        if keys[1] != 0 {
            let mut entry = file.entry();
            entry.name = fat::ShortName::indexed(codec);
            m.offset += 1;
            self.pending = Some(entry);
            self.start_tags(volume, entry);
            return false;
        }
        let title = if self.groups.depth() == 0 {
            artist
        } else {
            album
        };
        let inserted = index.insert_serviced(
            file,
            Tags {
                artist,
                album: title,
                title,
                ..Tags::default()
            },
            title,
            HintNames::EMPTY,
            service,
        );
        if inserted {
            m.offset += 1;
            self.progress.tracks += 1;
        } else {
            self.progress.full = true;
        }
        inserted
    }
}
