//! The host supplies one sorted directory at a time, with folders first.
//! Paths, file names and audio buffers stay out of the shared state.
use super::{Event, Page, Tool, Ui, offset_index};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Directory {
    #[default]
    Missing,
    Unreadable,
    TooLarge,
    Loaded {
        folders: u16,
        tracks: u16,
    },
}

impl Directory {
    pub(super) fn len(self) -> usize {
        match self {
            Self::Loaded { folders, tracks } => usize::from(folders) + usize::from(tracks),
            _ => 0,
        }
    }

    pub(super) fn folders(self) -> usize {
        match self {
            Self::Loaded { folders, .. } => usize::from(folders),
            _ => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MusicCommand {
    Enter(usize),
    Up,
    Start(usize),
    Pause,
    Resume,
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Ready,
    Playing,
    Paused,
    Finished,
    Failed,
}

#[derive(Default)]
pub(super) struct Music {
    pub directory: Directory,
    pub index: usize,
    pub now: Option<Transport>,
    pub nested: bool,
    pending: Option<MusicCommand>,
}

impl Ui {
    /// Switch to a newly supplied library. The host must release any old audio.
    pub fn open_music(&mut self, directory: Directory) {
        self.asleep = false;
        self.idle_ms = 0;
        self.feedback = None;
        self.home_index = Tool::Music as usize;
        self.page = Page::Tool(Tool::Music);
        self.set_directory(directory, false, 0);
    }

    /// Supply the result of Enter or Up, including errors and the restored cursor.
    pub fn set_directory(&mut self, directory: Directory, nested: bool, index: usize) {
        self.music = Music {
            directory,
            nested,
            index: index.min(directory.len().saturating_sub(1)),
            ..Music::default()
        };
    }

    pub fn music_selected(&self) -> bool {
        self.tool() == Tool::Music
    }

    pub fn music_index(&self) -> usize {
        self.music.index
    }

    /// None while browsing. The host reports completion or failure with music_status.
    pub fn transport(&self) -> Option<Transport> {
        self.music.now
    }

    pub fn music_status(&mut self, status: Transport) {
        if self.music.now.is_some() {
            self.music.now = Some(status);
        }
    }

    /// Consume after each input, before processing the next event.
    pub fn take_music(&mut self) -> Option<MusicCommand> {
        self.music.pending.take()
    }

    pub(super) fn music_input(&mut self, event: Event) {
        use Event::*;
        use MusicCommand as Cmd;
        use Transport::*;
        if self.page == Page::Home {
            if matches!(event, Select | Play) {
                self.page = Page::Tool(Tool::Music);
                self.feedback = None;
            }
            return;
        }
        let m = &mut self.music;
        let len = m.directory.len();
        let folder = m.index < m.directory.folders();
        match event {
            Back if m.now.is_some() => {
                m.now = None;
                m.pending = Some(Cmd::Stop);
            }
            Back if m.nested => m.pending = Some(Cmd::Up),
            Back => self.page = Page::Home,
            _ if len == 0 => (),
            Rotate(n) if m.now.is_none() => m.index = offset_index(m.index, n, len),
            Previous | Next => {
                let step = if event == Next { 1 } else { -1 };
                let first = m.directory.folders();
                let index = if m.now.is_none() {
                    offset_index(m.index, step, len)
                } else if event == Previous && m.index == first {
                    len - 1
                } else if event == Next && m.index == len - 1 {
                    first
                } else {
                    offset_index(m.index, step, len)
                };
                if index == m.index {
                    return;
                }
                m.index = index;
                match m.now {
                    Some(Playing) => m.pending = Some(Cmd::Start(index)),
                    Some(_) => {
                        m.now = Some(Ready);
                        m.pending = Some(Cmd::Stop);
                    }
                    None => (),
                }
            }
            Select if folder => m.pending = Some(Cmd::Enter(m.index)),
            Select if m.now.is_none() => m.now = Some(Ready),
            Play | Select if !folder => {
                let (command, status) = match m.now {
                    Some(Playing) => (Cmd::Pause, Paused),
                    Some(Paused) => (Cmd::Resume, Playing),
                    _ => (Cmd::Start(m.index), Playing),
                };
                m.now = Some(status);
                m.pending = Some(command);
            }
            _ => (),
        }
    }
}
