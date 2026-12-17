//! Folder-first subset for the integrated RX64 image. Use the same entry,
//! long-name and paging machinery as the indexed player.
use super::*;
use echolab::ui::Event;

pub struct Folders {
    page: Folder,
    work: DirectoryWork,
    visible: bool,
    pub request: Option<MusicCommand>,
}
impl Folders {
    pub const EMPTY: Self = Self {
        page: Folder::EMPTY,
        work: DirectoryWork::EMPTY,
        visible: false,
        request: None,
    };

    pub fn reset(&mut self, ui: &mut Ui, status: Directory) {
        self.visible = false;
        self.request = None;
        self.page.path = FolderPath::ROOT;
        self.rewind();
        ui.set_card_status(status);
    }
    fn rewind(&mut self) {
        self.work.owner = DirectoryOwner::Idle;
        self.page.clear_page();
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
        self.page.source(index)
    }
    pub fn title(&self, ui: &Ui) -> &str {
        if self.visible {
            self.page.title(if ui.music_now_playing() {
                ui.music_playing_index().unwrap_or(0)
            } else {
                ui.music_index()
            })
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
            if event == Event::Back && f.path.depth == 0 {
                self.visible = false;
            }
            if event == Event::Next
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
                self.publish(ui);
            }
            Some(LibraryCommand::Open(_)) => {
                self.visible = false;
                ui.set_music_directory(Directory::Missing, false, 0, 1);
            }
            _ => {}
        }
        let path = &mut self.page.path;
        match ui.take_music() {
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
    pub fn poll<D: BlockDevice>(
        &mut self,
        volume: &mut OwnedFat32<D>,
        ui: &mut Ui,
    ) -> Result<bool, fat::Error<D::Error>> {
        let old = self.page.len;
        let folders = self.page.folders;
        self.page.poll(volume, &mut self.work)?;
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
