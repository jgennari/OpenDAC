use crate::fat::DirectoryPosition;

const CAPACITY: usize = 44;

#[derive(Clone, Copy)]
struct Checkpoint {
    position: DirectoryPosition,
    directory: u32,
    // Page zero always starts at the directory head and marks an unused slot.
    page: u16,
}

pub(super) struct Checkpoints {
    entries: [Checkpoint; CAPACITY],
    next: u8,
}

const _: () = assert!(core::mem::size_of::<Checkpoints>() <= 1416);

impl Checkpoints {
    pub(super) const EMPTY: Self = Self {
        entries: [Checkpoint {
            position: DirectoryPosition::EMPTY,
            directory: 0,
            page: 0,
        }; CAPACITY],
        next: 0,
    };

    #[inline(never)]
    pub(super) fn remember(&mut self, directory: u32, page: u16, position: DirectoryPosition) {
        if self
            .entries
            .iter()
            .any(|entry| entry.directory == directory && entry.page == page)
        {
            return;
        }
        // When full, replace the oldest distinct position.
        self.entries[usize::from(self.next)] = Checkpoint {
            position,
            directory,
            page,
        };
        self.next += 1;
        if usize::from(self.next) == CAPACITY {
            self.next = 0;
        }
    }

    #[inline(never)]
    pub(super) fn nearest(&self, directory: u32, page: u16) -> Option<(u16, DirectoryPosition)> {
        let mut best = 0;
        let mut position = DirectoryPosition::EMPTY;
        for entry in &self.entries {
            if entry.directory == directory && entry.page > best && entry.page <= page {
                best = entry.page;
                position = entry.position;
            }
        }
        (best != 0).then_some((best, position))
    }
}
