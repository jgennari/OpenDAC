//! Folder-first subset for the integrated RX64 image. Use the same entry,
//! long-name and paging machinery as the indexed player.
use super::*;
use echolab::ui::Event;

pub struct Folders {
    pub index: Compact,
    pub metadata: bool,
    pub scanned: usize,
    pub file: Option<FileCursor>,
    pub page: Folder,
    pub work: DirectoryWork,
    pub visible: bool,
    pub request: Option<MusicCommand>,
}
impl Folders {
    pub const EMPTY: Self = Self {
        index: Compact::EMPTY,
        metadata: false,
        scanned: 0,
        file: None,
        page: Folder::EMPTY,
        work: DirectoryWork::EMPTY,
        visible: false,
        request: None,
    };

    pub fn reset(&mut self, ui: &mut Ui, status: Directory) {
        self.visible = false;
        self.request = None;
        self.metadata = false;
        self.page.path.place = FolderPlace::ROOT;
        self.page.path.depth = 0;
        self.rewind();
        ui.set_card_status(status);
    }
    fn rewind(&mut self) {
        self.work.owner = DirectoryOwner::Idle;
        self.page.clear_page();
        self.clear_tags();
    }
    fn clear_tags(&mut self) {
        self.scanned = 0;
        self.file = None;
        self.index.clear();
    }
    fn show_index(&self, ui: &mut Ui, at: usize) {
        ui.set_music_directory(self.index.directory(), self.index.nested(), at, 2);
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
        self.page.source(if self.metadata {
            self.index.track(index)?
        } else {
            index
        })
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
                self.clear_tags();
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
            Some(cmd) => self.request = Some(cmd),
            _ => {}
        }
        Service::Idle
    }
    #[inline(never)]
    fn scan_tags<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        ui: &mut Ui,
        stage: &mut [u8; 512],
    ) -> Result<bool, fat::Error<D::Error>> {
        let slot = self.scanned.max(self.page.folders);
        let Some(entry) = self.page.source(slot) else {
            return Ok(false);
        };
        if self.file.is_none() {
            self.file = volume.file_cursor(entry).ok();
        }
        let n = if let Some(file) = self.file.as_mut() {
            match volume.poll_file(file, 0, stage) {
                Ok(FileStep::Pending) => return Ok(false),
                Ok(FileStep::Read(n)) => n,
                Err(e @ fat::Error::Device(_)) => return Err(e),
                Err(_) => 0,
            }
        } else {
            0
        };
        self.file = None;
        self.scanned = slot + 1;
        self.index
            .insert(slot, Tags::wave_prefix(&stage[..n]), self.page.title(slot));
        if self.metadata {
            self.show_index(ui, ui.music_index());
        }
        Ok(self.metadata)
    }
    pub fn poll<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        ui: &mut Ui,
        stage: &mut [u8; 512],
    ) -> Result<bool, fat::Error<D::Error>> {
        let old = self.page.len;
        let folders = self.page.folders;
        if self.page.end || self.page.next.is_some() {
            return self.scan_tags(volume, ui, stage);
        }
        self.read_page(volume, ui, old, folders)
    }
    #[inline(never)]
    fn read_page<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        ui: &mut Ui,
        old: usize,
        folders: usize,
    ) -> Result<bool, fat::Error<D::Error>> {
        self.page.poll(volume, &mut self.work)?;
        if self.metadata {
            return Ok(false);
        }
        if !self.visible || self.page.depth_limit || old == self.page.len {
            return Ok(false);
        }
        let selected = &mut self.page.path.place.selected;
        if *selected < old && *selected >= folders && self.page.folders > folders {
            *selected += 1;
        }
        self.publish(ui);
        Ok(true)
    }
}
