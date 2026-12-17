//! Only enumerate the folder on screen. Keep paths out of the OLED model.
use echolab::ui::{Directory, MusicCommand, Transport, Ui};
use std::path::{Path, PathBuf};

const MAX_ENTRIES: usize = 4096;

#[derive(Default)]
pub struct Library {
    folder: PathBuf,
    parents: Vec<usize>,
    entries: Vec<PathBuf>,
}

impl Library {
    pub fn load(&mut self, folder: PathBuf, ui: &mut Ui) {
        self.folder = folder;
        self.parents.clear();
        ui.open_music(self.scan());
    }

    fn scan(&mut self) -> Directory {
        self.entries.clear();
        match self.read() {
            Ok(directory) => directory,
            Err(e) => {
                eprintln!("Cannot browse {}: {e}", self.folder.display());
                Directory::Unreadable
            }
        }
    }

    fn read(&mut self) -> std::io::Result<Directory> {
        let mut entries = Vec::new();
        for (i, item) in self.folder.read_dir()?.enumerate() {
            if i >= MAX_ENTRIES {
                eprintln!(
                    "More than {MAX_ENTRIES} entries in {}",
                    self.folder.display()
                );
                return Ok(Directory::TooLarge);
            }
            let item = item?;
            let name = item.file_name();
            if name.as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let kind = item.file_type()?;
            let path = item.path();
            if kind.is_dir() || (kind.is_file() && supported(&path)) {
                entries.push((!kind.is_dir(), name.to_string_lossy().to_lowercase(), path));
            }
        }
        entries.sort_unstable();
        let folders = entries.partition_point(|(file, ..)| !file);
        let tracks = entries.len() - folders;
        self.entries = entries.into_iter().map(|(_, _, path)| path).collect();
        Ok(Directory::Loaded {
            folders: folders as u16,
            tracks: tracks as u16,
        })
    }

    pub fn name(&self, index: usize) -> std::borrow::Cow<'_, str> {
        self.entries
            .get(index)
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy())
            .unwrap_or_default()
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
                self.parents.push(index);
                self.folder = self.entries[index].clone();
                ui.set_directory(self.scan(), true, 0);
                return;
            }
            Up => {
                if let Some(index) = self.parents.pop() {
                    let child = self.folder.clone();
                    self.folder.pop();
                    let directory = self.scan();
                    let index = self
                        .entries
                        .iter()
                        .position(|path| *path == child)
                        .unwrap_or(index);
                    ui.set_directory(directory, !self.parents.is_empty(), index);
                }
                return;
            }
            Start(index) => {
                *audio = None;
                M::open(&self.entries[index]).map(|output| *audio = Some(output))
            }
            Stop => {
                *audio = None;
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
            eprintln!("Cannot play {}: {error}", self.name(ui.music_index()));
            *audio = None;
            ui.music_status(Transport::Failed);
        }
    }
}

fn supported(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        ["wav", "flac", "mp3"]
            .iter()
            .any(|s| ext.eq_ignore_ascii_case(s))
    })
}

pub trait MusicOutput: Sized {
    fn open(path: &Path) -> Result<Self, String>;
    fn pause(&mut self) -> Result<bool, String>;
    fn resume(&mut self) -> Result<(), String>;
    fn running(&self) -> Result<bool, String>;
}

impl MusicOutput for echolab_sim::MusicAudio {
    fn open(path: &Path) -> Result<Self, String> {
        Self::open(path)
    }
    fn pause(&mut self) -> Result<bool, String> {
        self.pause()
    }
    fn resume(&mut self) -> Result<(), String> {
        self.resume()
    }
    fn running(&self) -> Result<bool, String> {
        self.running()
    }
}

/// Headless transport previews never instantiate the system audio backend.
pub struct Preview {
    pub active: bool,
}

impl MusicOutput for Preview {
    fn open(path: &Path) -> Result<Self, String> {
        if !path.symlink_metadata().is_ok_and(|info| info.is_file()) {
            return Err("Track unavailable".into());
        }
        Ok(Self { active: true })
    }
    fn pause(&mut self) -> Result<bool, String> {
        Ok(std::mem::replace(&mut self.active, false))
    }
    fn resume(&mut self) -> Result<(), String> {
        self.active = true;
        Ok(())
    }
    fn running(&self) -> Result<bool, String> {
        Ok(self.active)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Instrument, Silent, State};
    use echolab::ui::Event::*;
    use std::fs;

    #[derive(PartialEq)]
    enum Output {
        Healthy,
        FailPause,
        FailResume,
        FailPoll,
    }

    impl MusicOutput for Output {
        fn open(_: &Path) -> Result<Self, String> {
            Ok(Self::Healthy)
        }

        fn pause(&mut self) -> Result<bool, String> {
            (*self != Self::FailPause)
                .then_some(true)
                .ok_or("pause".into())
        }

        fn resume(&mut self) -> Result<(), String> {
            (*self != Self::FailResume)
                .then_some(())
                .ok_or("resume".into())
        }

        fn running(&self) -> Result<bool, String> {
            (*self != Self::FailPoll)
                .then_some(true)
                .ok_or("poll".into())
        }
    }

    #[test]
    fn output_failure_closes_track_and_allows_explicit_retry() {
        for failure in [Output::FailPause, Output::FailResume, Output::FailPoll] {
            let mut sim = Instrument::<Silent, Output>::default();
            sim.library.entries.push("song.wav".into());
            sim.ui.open_music(Directory::Loaded {
                folders: 0,
                tracks: 1,
            });
            sim.input(Play);
            assert_eq!(sim.state(), State::Playing);
            assert!(!sim.finished());
            if failure == Output::FailResume {
                sim.input(Play);
                assert_eq!(sim.state(), State::Paused);
            }
            let polling = failure == Output::FailPoll;
            *sim.music.as_mut().unwrap() = failure;
            if polling {
                assert!(sim.finished());
            } else {
                sim.input(Play);
            }
            assert_eq!(sim.ui.transport(), Some(Transport::Failed));
            assert_eq!(sim.state(), State::Failed);
            assert!(sim.music.is_none());
            assert!(!sim.finished());
            sim.input(Play);
            assert_eq!(sim.state(), State::Playing);
            assert!(sim.music == Some(Output::Healthy));
            sim.stop();
            assert_eq!(sim.ui.transport(), Some(Transport::Ready));
            assert!(sim.music.is_none());
        }
    }

    #[test]
    fn browse_nested_directories_and_preview_transport_without_audio() {
        let root = std::env::temp_dir().join(format!("echolab-library-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("Empty")).unwrap();
        let album = root.join("My album");
        fs::create_dir(&album).unwrap();
        for name in ["notes.txt", "track.WaV", "a.flac", "B.mp3", ".hidden.mp3"] {
            fs::write(album.join(name), []).unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&root, album.join("cycle")).unwrap();

        let mut sim = Instrument::<Silent>::default();
        sim.load_music(root.clone());
        assert_eq!(sim.library.name(0), "Empty");
        sim.input(Select);
        assert!(sim.library.entries.is_empty());
        sim.input(Back);
        sim.input(Rotate(1));
        sim.input(Select);
        assert_eq!(sim.library.entries.len(), 3);
        assert_eq!(sim.library.name(0), "a.flac");
        assert_eq!(sim.library.name(1), "B.mp3");
        assert_eq!(sim.library.name(2), "track.WaV");
        assert_eq!(sim.state(), State::Stopped);
        sim.input(Play);
        assert!(sim.music.as_ref().unwrap().active);
        sim.input(Play);
        assert!(!sim.music.as_ref().unwrap().active);
        assert_eq!(sim.state(), State::Paused);
        assert!(!sim.finished());
        sim.input(Select);
        assert!(sim.music.as_ref().unwrap().active);
        sim.input(Next);
        assert_eq!(sim.ui.music_index(), 1);
        sim.music.as_mut().unwrap().active = false;
        assert!(sim.finished());
        assert_eq!(sim.ui.transport(), Some(Transport::Finished));
        sim.input(Play);
        sim.music.as_mut().unwrap().active = false;
        // The track can end after the last poll but before the pause request.
        sim.input(Play);
        assert_eq!(sim.ui.transport(), Some(Transport::Finished));
        assert!(sim.music.is_none());
        fs::remove_file(album.join("B.mp3")).unwrap();
        sim.input(Play);
        assert_eq!(sim.state(), State::Failed);
        sim.input(Previous);
        sim.input(Play);
        assert_eq!(sim.state(), State::Playing);
        sim.input(Back);
        assert!(sim.music.is_none());
        sim.input(Back);
        assert_eq!(sim.ui.music_index(), 1);
        sim.input(Back);
        sim.input(Select);
        assert_eq!(sim.library.name(sim.ui.music_index()), "My album");
        sim.input(Back);
        for event in [
            Rotate(2), // Music → Bench Test → Screen Timeout.
            Select,
            Rotate(1),
            Select,
            Rotate(-2),
            Select,
            Select,
            Play,
        ] {
            sim.input(event);
        }
        assert_eq!(sim.state(), State::Playing);
        sim.tick(15_000);
        assert!(sim.music.is_none());
        assert_eq!(sim.ui.transport(), Some(Transport::Ready));
        sim.input(Play);
        assert_eq!(sim.state(), State::Stopped);
        sim.load_music(root.join("missing"));
        assert!(sim.library.entries.is_empty());
        assert_eq!(sim.state(), State::Stopped);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn returning_to_a_changed_parent_selects_the_folder_just_left() {
        let root = std::env::temp_dir().join(format!("echolab-rescan-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("B")).unwrap();
        let mut sim = Instrument::<Silent>::default();
        sim.load_music(root.clone());
        sim.input(Select);
        fs::create_dir(root.join("A")).unwrap();
        sim.input(Back);
        let selected = sim.library.name(sim.ui.music_index()).into_owned();
        fs::remove_dir_all(root).unwrap();
        assert_eq!(selected, "B");
    }

    #[cfg(unix)]
    #[test]
    fn preview_rejects_tracks_replaced_by_symlinks() {
        let root = std::env::temp_dir().join(format!("echolab-replace-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let track = root.join("track.wav");
        let target = root.join("other.txt");
        fs::write(&track, []).unwrap();
        fs::write(&target, []).unwrap();
        let mut sim = Instrument::<Silent>::default();
        sim.load_music(root.clone());
        fs::remove_file(&track).unwrap();
        std::os::unix::fs::symlink(&target, &track).unwrap();
        sim.input(Play);
        fs::remove_dir_all(root).unwrap();
        assert_eq!(sim.ui.transport(), Some(Transport::Failed));
        assert!(sim.music.is_none());
    }
}
