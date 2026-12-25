//! Playback order survives changes to the visible folder or catalog view.
use opendac_board::library::{Folders, Name, PAGE_ENTRIES};

#[derive(Clone, Copy)]
struct FolderTrack {
    first: u32,
    size: u32,
    title: [u8; 40],
}

pub(super) struct Queue {
    // All-zero is a valid empty queue. Slot zero is reserved by the catalog.
    pub(super) catalog: bool,
    folder: Name,
    slots: [u8; 32],
    page: [FolderTrack; PAGE_ENTRIES],
}

impl Queue {
    #[inline(never)]
    pub fn capture(&mut self, player: &mut Folders) {
        player.snapshot_origin();
        self.catalog = player.metadata;
        if self.catalog {
            for (i, slot) in self.slots.iter_mut().enumerate() {
                *slot = player.index.selection(i).unwrap_or(0);
            }
        } else {
            self.folder = player.folder_name();
            for i in player.page.folders..player.page.len {
                let entry = player.page.entries[i].unwrap();
                let row = &mut self.page[i];
                row.first = entry.first_cluster();
                row.size = entry.size;
                let title = player.folder_title(i);
                let len = title.floor_char_boundary(row.title.len());
                row.title.fill(0);
                row.title[..len].copy_from_slice(&title.as_bytes()[..len]);
            }
        }
    }

    pub fn title<'a>(&'a self, player: &'a Folders, i: usize) -> &'a str {
        if self.catalog {
            player.index.title_for_slot(self.slots[i])
        } else {
            let row = &self.page[i];
            // FAT titles cannot contain NUL. Padding keeps each entry at
            // 48 bytes without reserving a separate aligned length field.
            core::str::from_utf8(&row.title)
                .unwrap_or("")
                .trim_end_matches('\0')
        }
    }

    pub fn caption<'a>(&'a self, player: &'a Folders, i: usize, buf: &'a mut [u8; 261]) -> &'a str {
        if self.catalog {
            player.index.caption(self.slots[i], buf)
        } else {
            self.title(player, i)
        }
    }

    pub fn secondary<'a>(&'a self, player: &'a Folders, i: usize) -> &'a str {
        if self.catalog {
            player.index.secondary_for_slot(self.slots[i])
        } else {
            self.folder.text()
        }
    }

    pub fn key(&self, player: &Folders, i: usize) -> (u32, u32) {
        if self.catalog {
            player
                .index
                .entry_for_slot(self.slots[i])
                .map_or((0, 0), |entry| (entry.first_cluster(), entry.size))
        } else {
            let row = &self.page[i];
            (row.first, row.size)
        }
    }

    pub fn restore(&self, player: &mut Folders, ui: &mut opendac::ui::Ui, i: usize) {
        if self.catalog {
            player.restore_catalog(ui, self.slots[i]);
        } else {
            player.restore_folder(ui, self.page[i].first);
        }
    }
}
