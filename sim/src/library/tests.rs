use super::*;
use crate::{Instrument, Silent, State};
use echolab::ui::Event::*;
use std::{
    fs,
    time::{Duration, Instant},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("echolab-{name}-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn file(&self, name: &str) {
        fs::write(self.0.join(name), []).unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn until(sim: &mut Instrument<Silent>, done: impl Fn(&Instrument<Silent>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(sim) {
        assert!(Instant::now() < deadline, "scan did not finish");
        sim.poll_library();
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn playback_queue_survives_browsing_and_reopens_original_list_on_stop() {
    let root = Fixture::new("queue");
    root.file("A.wav");
    root.file("B.wav");
    let mut sim = Instrument::<Silent>::default();
    sim.load_music(root.0.clone());
    sim.settle_library();
    assert_eq!(sim.state(), State::Stopped);
    sim.input(Select);
    assert!(sim.library.listing.is_none());
    sim.input(Select);
    sim.settle_library();
    assert_eq!(sim.library.title(&sim.ui), "A.wav");
    sim.input(Select);
    sim.input(Rotate(8));
    assert_eq!(sim.ui.music_volume(), 23);
    sim.input(Select);
    assert!(!sim.ui.music_now_playing());
    sim.input(Back);
    sim.input(Back);
    sim.input(Rotate(1));
    sim.input(Select);
    sim.settle_library();
    assert!(sim.music.as_ref().unwrap().active);
    assert_eq!(sim.library.title(&sim.ui), "A.wav");
    sim.input(Select);
    assert!(sim.ui.music_now_playing());
    assert_eq!(sim.ui.music_volume(), 23);
    sim.input(Play);
    sim.input(Next);
    assert_eq!(sim.state(), State::Paused);
    assert!(sim.music.is_none());
    sim.input(Play);
    assert_eq!(sim.library.title(&sim.ui), "B.wav");
    sim.input(Back);
    assert_eq!(sim.state(), State::Stopped);
    assert_eq!(sim.library.title(&sim.ui), "B.wav");
    assert!(matches!(
        sim.library.listing.as_ref().unwrap().target,
        Key::Folder(_)
    ));
    sim.input(Previous);
    sim.input(Rotate(-1));
    sim.input(Play);
    assert_eq!(sim.library.title(&sim.ui), "A.wav");
    sim.music.as_mut().unwrap().active = false;
    assert!(sim.finished());
    assert_eq!(sim.library.title(&sim.ui), "B.wav");
    sim.music.as_mut().unwrap().active = false;
    assert!(sim.finished());
    assert!(sim.music.is_none());
}

#[test]
fn parent_cursor_is_restored_by_path_and_remount_discards_playback() {
    let root = Fixture::new("remount");
    fs::create_dir(root.0.join("B")).unwrap();
    root.file("B/song.wav");
    let mut sim = Instrument::<Silent>::default();
    sim.load_music(root.0.clone());
    sim.settle_library();
    sim.input(Select);
    sim.input(Select);
    sim.settle_library();
    sim.input(Select);
    sim.settle_library();
    fs::create_dir(root.0.join("A")).unwrap();
    sim.input(Back);
    sim.settle_library();
    assert_eq!(sim.library.title(&sim.ui), "B");
    sim.input(Select);
    sim.settle_library();
    sim.input(Play);
    fs::remove_dir_all(&root.0).unwrap();
    until(&mut sim, |sim| sim.music.is_none());
    fs::create_dir(&root.0).unwrap();
    root.file("new.wav");
    until(&mut sim, |sim| {
        sim.library
            .mount_status
            .is_some_and(|status| status.is_ok())
    });
    sim.input(Select);
    sim.input(Select);
    sim.settle_library();
    assert_eq!(sim.library.title(&sim.ui), "new.wav");
}

#[test]
fn catalog_groups_compilations_and_sorts_disc_track() {
    let mut catalog = Catalog::default();
    let root = Path::new("/library");
    for (path, title, artist, track) in [
        ("B.wav", "Again", "Soloist", 2),
        ("A.wav", "Again", "Band", 1),
    ] {
        assert!(catalog.insert(
            root.join(path),
            Tags {
                title,
                artist,
                album: "Record",
                album_artist: "Various",
                track: Some(track),
                ..Tags::default()
            },
            root
        ));
    }
    assert_eq!(catalog.rows(&Key::Artists, root)[0].title, "Various");
    let album = catalog.rows(&Key::Albums, root).pop().unwrap();
    let tracks = catalog.rows(&album.key, root);
    assert!(tracks[0].title.ends_with("A.wav"));
    assert!(tracks[1].title.ends_with("B.wav"));
}

#[test]
#[ignore = "offline scan timing workload"]
fn offline_scan_timing() {
    for count in [24, 1800] {
        let root = Fixture::new(&format!("scan-{count}"));
        for index in 0..count {
            root.file(&format!("root-{index:04}.wav"));
        }
        let mut nested = root.0.join("unrelated");
        for _ in 0..35 {
            fs::create_dir(&nested).unwrap();
            fs::write(nested.join("track.wav"), []).unwrap();
            nested.push("next");
        }
        let mut sim = Instrument::<Silent>::default();
        let boot = Instant::now();
        sim.load_music(root.0.clone());
        let interactive = boot.elapsed();
        sim.settle_library();
        sim.input(Select);
        sim.input(Select);
        until(&mut sim, |sim| {
            sim.library.listing.as_ref().is_some_and(|listing| {
            matches!(listing.directory, Directory::Loaded { tracks, .. } if tracks > 0)
        })
        });
        let first = boot.elapsed();
        sim.input(Rotate(1));
        let play = Instant::now();
        sim.input(Play);
        let queued = play.elapsed();
        let captured = sim.library.captured.as_ref().unwrap().rows.clone();
        if count > 32 {
            assert!(sim.library.folder_scan.is_some());
            assert!(captured.len() < count);
        }
        assert_eq!(sim.state(), State::Playing);
        let mut worst_input = Duration::ZERO;
        while sim.library.index_scan.is_some() || sim.library.folder_scan.is_some() {
            assert!(boot.elapsed() < Duration::from_secs(10));
            let input = Instant::now();
            sim.poll_library();
            sim.input(Rotate(1));
            worst_input = worst_input.max(input.elapsed());
            std::thread::sleep(Duration::from_millis(1));
        }
        let full = boot.elapsed();
        assert!(Arc::ptr_eq(
            &captured,
            &sim.library.captured.as_ref().unwrap().rows
        ));
        assert_eq!(sim.library.listing.as_ref().unwrap().rows.len(), count + 1);
        let stop = Instant::now();
        sim.input(Back);
        let stopped = stop.elapsed();
        assert!(sim.music.is_none());
        sim.input(Back);
        let repeat = Instant::now();
        sim.input(Select);
        until(&mut sim, |sim| {
            sim.library
                .listing
                .as_ref()
                .is_some_and(|listing| !listing.rows.is_empty())
        });
        eprintln!(
            "{count} root + 35 nested tracks: interactive {interactive:?}, first {first:?}, preview Play {queued:?}, full {full:?}, max poll+input {worst_input:?}, Stop {stopped:?}, repeat first {elapsed:?}",
            elapsed = repeat.elapsed()
        );
    }
}

#[test]
fn scanned_wave_tags_and_malformed_fallback_are_available_through_artists() {
    fn chunk(id: &[u8; 4], body: &[u8], out: &mut Vec<u8>) {
        out.extend(id);
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(body);
        if !body.len().is_multiple_of(2) {
            out.push(0);
        }
    }
    let fixture = Fixture::new("tags");
    let mut info = b"INFO".to_vec();
    chunk(b"INAM", b"Tagged Song\0", &mut info);
    chunk(b"IART", b"Named Artist\0", &mut info);
    chunk(b"IPRD", b"Named Album\0", &mut info);
    let mut wave = b"WAVE".to_vec();
    chunk(b"LIST", &info, &mut wave);
    let mut riff = Vec::new();
    chunk(b"RIFF", &wave, &mut riff);
    fs::write(fixture.0.join("original.wav"), riff).unwrap();
    fixture.file("broken.wav");

    let mut sim = Instrument::<Silent>::default();
    sim.load_music(fixture.0.clone());
    sim.settle_library();
    sim.input(Rotate(2));
    sim.input(Select);
    sim.settle_library();
    assert_eq!(sim.library.title(&sim.ui), "Named Artist");
    sim.input(Select);
    assert_eq!(sim.library.title(&sim.ui), "Named Album / Named Artist");
    sim.input(Select);
    assert_eq!(sim.library.title(&sim.ui), "Tagged Song");
    sim.input(Back);
    sim.input(Back);
    sim.input(Rotate(1));
    assert_eq!(sim.library.title(&sim.ui), "Unknown Artist");
    sim.input(Select);
    sim.input(Select);
    assert_eq!(sim.library.title(&sim.ui), "broken.wav");
}
