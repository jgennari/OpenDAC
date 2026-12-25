use std::{cell::Cell, collections::BTreeMap, time::Instant};

use opendac::ui::{Directory, Event, Transport, Ui};
use opendac_board::{
    audio::{BUFFER_FRAMES, SlotBuffer},
    fat::{BlockDevice, Fat32},
    i2s::{Buffers, MockDma, Progress, Tx},
    library::{Background, INDEX_TRACKS, PAGE_ENTRIES, Player, Refill, Service},
};

const DATA: u64 = 513;
const FAT: u64 = 1;
const FIRST_WAVE: u32 = 127;
const WAVE_STRIDE: u32 = 310;
const WAV_FRAMES: usize = 480 * 310;

struct Disk<'a> {
    sectors: BTreeMap<u64, [u8; 512]>,
    reads: &'a Cell<u32>,
    removed: &'a Cell<bool>,
    fault: Option<u64>,
}

impl<'a> Disk<'a> {
    fn new(reads: &'a Cell<u32>, removed: &'a Cell<bool>) -> Self {
        let mut disk = Self {
            sectors: BTreeMap::new(),
            reads,
            removed,
            fault: None,
        };
        let total = disk.sectors() as u32;
        let boot = disk.sector(0);
        boot[11..17].copy_from_slice(&[0, 2, 1, 1, 0, 1]);
        boot[32..36].copy_from_slice(&total.to_le_bytes());
        boot[36..40].copy_from_slice(&512u32.to_le_bytes());
        boot[44] = 2;
        boot[510..].copy_from_slice(&[85, 170]);
        disk.link(2, 0x0fff_ffff);
        disk
    }

    fn sector(&mut self, lba: u64) -> &mut [u8; 512] {
        self.sectors.entry(lba).or_insert([0; 512])
    }

    fn link(&mut self, cluster: u32, next: u32) {
        let i = (cluster % 128 * 4) as usize;
        self.sector(FAT + u64::from(cluster / 128))[i..i + 4].copy_from_slice(&next.to_le_bytes());
    }

    fn dir_entry(
        &mut self,
        directory: u32,
        index: usize,
        name: &[u8; 11],
        cluster: u32,
        size: u32,
    ) {
        let slot = &mut self.sector(data(directory + (index / 16) as u32))[index % 16 * 32..][..32];
        slot[..11].copy_from_slice(name);
        slot[11] = if size == 0 { 16 } else { 32 };
        slot[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
        slot[28..32].copy_from_slice(&size.to_le_bytes());
    }

    fn root(&mut self, extras: usize, frames: usize) {
        let size = self.wave(FIRST_WAVE, frames, "Song", "Solo", "Compilation", 2);
        self.dir_entry(2, 0, b"ONE     WAV", FIRST_WAVE, size);
        for i in 1..=extras {
            let name = format!("F{i:07}WAV");
            self.dir_entry(2, i, name.as_bytes().try_into().unwrap(), FIRST_WAVE, size);
        }
        let end = 2 + (extras / 16) as u32;
        for c in 2..end {
            self.link(c, c + 1);
        }
        self.link(end, 0x0fff_ffff);
    }

    fn wave(
        &mut self,
        first: u32,
        frames: usize,
        title: &str,
        artist: &str,
        album_artist: &str,
        track: u16,
    ) -> u32 {
        let mut wave = b"RIFF____WAVE".to_vec();
        chunk(
            &mut wave,
            b"fmt ",
            b"\x01\0\x02\0\x80\xbb\0\0\0\xee\x02\0\x04\0\x10\0",
        );
        let pcm = [0x00, 0x40, 0x00, 0xc0].repeat(frames);
        chunk(&mut wave, b"data", &pcm);
        let mut info = b"INFO".to_vec();
        for (id, value) in [
            (b"INAM", title.as_bytes()),
            (b"IART", artist.as_bytes()),
            (b"IPRD", b"Same Album"),
            (b"IAAR", album_artist.as_bytes()),
            (b"ITRK", track.to_string().as_bytes()),
        ] {
            chunk(&mut info, id, value);
        }
        chunk(&mut wave, b"LIST", &info);
        let size = wave.len() as u32;
        wave[4..8].copy_from_slice(&(size - 8).to_le_bytes());
        let sectors = wave.len().div_ceil(512);
        for (i, bytes) in wave.chunks(512).enumerate() {
            let cluster = file_cluster(first, i);
            self.link(
                cluster,
                if i + 1 == sectors {
                    0x0fff_ffff
                } else {
                    file_cluster(first, i + 1)
                },
            );
            self.sector(data(cluster))[..bytes.len()].copy_from_slice(bytes);
        }
        size
    }
}

fn chunk(wave: &mut Vec<u8>, id: &[u8; 4], value: &[u8]) {
    wave.extend(id);
    wave.extend((value.len() as u32).to_le_bytes());
    wave.extend(value);
    if !value.len().is_multiple_of(2) {
        wave.push(0);
    }
}

fn file_cluster(first: u32, i: usize) -> u32 {
    match i {
        0 => first,
        _ => first + WAVE_STRIDE + 3 * i as u32,
    }
}

fn data(cluster: u32) -> u64 {
    DATA + u64::from(cluster - 2)
}

impl BlockDevice for Disk<'_> {
    type Error = ();
    fn sectors(&self) -> u64 {
        66038
    }
    fn check_media(&mut self) -> Result<(), Self::Error> {
        if self.removed.get() { Err(()) } else { Ok(()) }
    }
    fn read_sector(&mut self, lba: u64, out: &mut [u8; 512]) -> Result<(), ()> {
        self.check_media()?;
        self.reads.set(self.reads.get() + 1);
        if self.fault == Some(lba) {
            return Err(());
        }
        *out = self.sectors.get(&lba).copied().unwrap_or([0; 512]);
        Ok(())
    }
}

fn input(
    player: &mut Player,
    volume: &mut Fat32<'_, Disk<'_>>,
    ui: &mut Ui,
    event: Event,
) -> Service {
    player.input(Some(volume), ui, event).unwrap()
}

fn until(
    player: &mut Player,
    volume: &mut Fat32<'_, Disk<'_>>,
    ui: &mut Ui,
    reads: &Cell<u32>,
    complete: impl Fn(&Player) -> bool,
) {
    for _ in 0..8000 {
        if complete(player) {
            return;
        }
        let before = reads.get();
        let work = player.poll_background(volume, ui).unwrap();
        assert!(reads.get() - before <= 1);
        assert_ne!(work, Background::Idle);
    }
    panic!("scheduler exceeded fixture budget");
}

fn prime(
    player: &mut Player,
    volume: &mut Fat32<'_, Disk<'_>>,
    ui: &mut Ui,
    reads: &Cell<u32>,
) -> u32 {
    let mut max_reads = 0;
    for _ in 0..8 {
        let before = reads.get();
        let ready = player.poll_start(volume, ui).unwrap();
        assert!(reads.get() - before <= 1);
        max_reads += reads.get() - before;
        if ready {
            return max_reads;
        }
    }
    panic!("startup exhausted");
}

#[test]
fn startup_cost_is_independent_of_unrelated_entries_and_stop_does_no_io() {
    let mut costs = Vec::new();
    for extras in [0, 92] {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        disk.root(extras, WAV_FRAMES);
        let mut player = Player::EMPTY;
        let mut ui = Ui::standalone();
        let start = Instant::now();
        let mut volume = Fat32::mount(&mut disk).unwrap();
        assert_eq!(player.mount(&volume, &mut ui), Service::Flush);
        assert_eq!(reads.get(), 1);
        input(&mut player, &mut volume, &mut ui, Event::Select);
        assert_eq!(
            input(&mut player, &mut volume, &mut ui, Event::Select),
            Service::Idle
        );
        assert_eq!(player.title(&ui), "");
        assert_eq!(reads.get(), 1);
        assert_eq!(
            player.poll_background(&mut volume, &mut ui).unwrap(),
            Background::Browser
        );
        assert_eq!(player.title(&ui), "ONE.WAV");
        assert_eq!(reads.get(), 2);
        let selectable = start.elapsed();
        let play = Instant::now();
        let before_play = reads.get();
        assert_eq!(
            input(&mut player, &mut volume, &mut ui, Event::Play),
            Service::Flush
        );
        assert_eq!(player.index_progress().tracks, 0);
        assert_eq!(prime(&mut player, &mut volume, &mut ui, &reads), 2);
        let mut frames = [[0; 2]; BUFFER_FRAMES];
        assert_eq!(
            player.refill(&mut volume, &mut ui, &mut frames).unwrap(),
            Refill::Frames {
                count: BUFFER_FRAMES,
                last: false
            }
        );
        assert!(frames[0][0] > 0 && frames[0][0] < frames[479][0]);
        assert_eq!(frames[479], [2457, -2457]);
        let first_pcm = play.elapsed();
        let first_pcm_reads = reads.get() - before_play;
        let before_stop = reads.get();
        let stop = Instant::now();
        assert_eq!(
            input(&mut player, &mut volume, &mut ui, Event::Back),
            Service::Flush
        );
        assert_eq!(reads.get(), before_stop);
        eprintln!(
            "extras={extras}, selectable={selectable:?}, first_pcm={first_pcm:?} ({first_pcm_reads} reads), stop={:?}",
            stop.elapsed()
        );
        let repeat = Instant::now();
        input(&mut player, &mut volume, &mut ui, Event::Back);
        input(&mut player, &mut volume, &mut ui, Event::Select);
        assert_eq!(player.title(&ui), "ONE.WAV");
        assert_eq!(reads.get(), before_stop);
        eprintln!("repeat entry {:?}, zero reads", repeat.elapsed());
        costs.push(reads.get());
    }
    assert_eq!(costs[0], costs[1]);
}

#[test]
fn pages_beyond_64_and_folders_survive_catalog_capacity() {
    let (reads, removed) = (Cell::new(0), Cell::new(false));
    let mut disk = Disk::new(&reads, &removed);
    disk.root(78, 2);
    let mut volume = Fat32::mount(&mut disk).unwrap();
    let mut player = Player::EMPTY;
    let mut ui = Ui::standalone();
    player.mount(&volume, &mut ui);
    input(&mut player, &mut volume, &mut ui, Event::Select);
    input(&mut player, &mut volume, &mut ui, Event::Select);
    for page in 0..10u16 {
        // When the catalog has used the shared cursor, the folder resumes
        // by replaying the earlier slots cooperatively.
        for _ in 0..(usize::from(page + 1) * PAGE_ENTRIES * 2 + 4) {
            let before = reads.get();
            player.poll_background(&mut volume, &mut ui).unwrap();
            assert!(reads.get() - before <= 1);
        }
        assert_eq!(player.folder_page(), Some(page));
        if page != 0 {
            assert_eq!(
                player.title(&ui),
                format!("F{:07}.WAV", usize::from(page) * PAGE_ENTRIES)
            );
        }
        if page < 9 {
            input(&mut player, &mut volume, &mut ui, Event::Rotate(99));
            input(&mut player, &mut volume, &mut ui, Event::Next);
        }
    }
    let start = Instant::now();
    let before = reads.get();
    until(&mut player, &mut volume, &mut ui, &reads, |p| {
        p.index_progress().full
    });
    assert_eq!(player.index_progress().tracks, INDEX_TRACKS);
    eprintln!(
        "capacity reached in {:?}, {} sector reads after page traversal",
        start.elapsed(),
        reads.get() - before
    );
    input(&mut player, &mut volume, &mut ui, Event::Previous);
    assert_eq!(player.folder_page(), Some(8));
    for _ in 0..150 {
        player.poll_background(&mut volume, &mut ui).unwrap();
    }
    assert_eq!(player.title(&ui), "F0000064.WAV");
    input(&mut player, &mut volume, &mut ui, Event::Select);
    prime(&mut player, &mut volume, &mut ui, &reads);
    let mut frame = [[0; 2]];
    assert_eq!(
        player.refill(&mut volume, &mut ui, &mut frame).unwrap(),
        Refill::Frames {
            count: 1,
            last: false
        }
    );
}

#[test]
fn metadata_order_alias_browsing_pause_skip_and_automatic_advance() {
    let (reads, removed) = (Cell::new(0), Cell::new(false));
    let mut disk = Disk::new(&reads, &removed);
    let second = disk.wave(91, 480, "Duplicate", "Solo A", "Compilation", 2);
    let first = disk.wave(92, 480, "Duplicate", "Solo B", "Compilation", 1);
    let unrelated = disk.wave(93, 480, "Elsewhere", "Solo C", "Different Artist", 1);
    disk.dir_entry(2, 0, b"TWO     WAV", 91, second);
    disk.dir_entry(2, 1, b"OTHER      ", 50, 0);
    disk.dir_entry(2, 2, b"ONE     WAV", 92, first);
    disk.dir_entry(50, 0, b"THREE   WAV", 93, unrelated);
    disk.link(50, 0x0fff_ffff);
    let mut volume = Fat32::mount(&mut disk).unwrap();
    let mut player = Player::EMPTY;
    let mut ui = Ui::standalone();
    player.mount(&volume, &mut ui);
    let scan = Instant::now();
    until(&mut player, &mut volume, &mut ui, &reads, |p| {
        p.index_progress().complete
    });
    assert_eq!(player.index_progress().tracks, 3);
    eprintln!(
        "complete three-track scan in {:?}, {} reads including mount",
        scan.elapsed(),
        reads.get()
    );

    input(&mut player, &mut volume, &mut ui, Event::Rotate(2));
    input(&mut player, &mut volume, &mut ui, Event::Select);
    assert_eq!(player.title(&ui), "Compilation");
    input(&mut player, &mut volume, &mut ui, Event::Select);
    assert_eq!(player.title(&ui), "Same Album");
    assert_eq!(player.subtitle(&ui), "Compilation");
    input(&mut player, &mut volume, &mut ui, Event::Select);
    assert_eq!(player.title(&ui), "Duplicate");
    input(&mut player, &mut volume, &mut ui, Event::Select);
    prime(&mut player, &mut volume, &mut ui, &reads);
    input(&mut player, &mut volume, &mut ui, Event::Play);
    assert_eq!(ui.transport(), Some(Transport::Paused));
    let mut frames = [[-1; 2]; BUFFER_FRAMES];
    let before = reads.get();
    assert_eq!(
        player.refill(&mut volume, &mut ui, &mut frames).unwrap(),
        Refill::Pending
    );
    assert_eq!(frames, [[0; 2]; BUFFER_FRAMES]);
    assert_eq!(
        player.poll_background(&mut volume, &mut ui).unwrap(),
        Background::Idle
    );
    assert_eq!(before, reads.get());

    assert_eq!(
        input(&mut player, &mut volume, &mut ui, Event::Next),
        Service::Flush
    );
    assert_eq!(ui.music_playing_index(), Some(1));
    assert_eq!(ui.transport(), Some(Transport::Paused));
    assert_eq!(
        input(&mut player, &mut volume, &mut ui, Event::Previous),
        Service::Flush
    );
    assert_eq!(ui.music_playing_index(), Some(0));
    input(&mut player, &mut volume, &mut ui, Event::Play);
    prime(&mut player, &mut volume, &mut ui, &reads);
    assert_eq!(
        player.refill(&mut volume, &mut ui, &mut frames).unwrap(),
        Refill::Frames {
            count: 480,
            last: true
        }
    );
    assert_eq!(ui.music_playing_index(), Some(0));
    player.finish(&mut ui);
    assert_eq!(
        player.service(Some(&mut volume), &mut ui).unwrap(),
        Service::Idle
    );
    assert_eq!(ui.music_playing_index(), Some(1));
    prime(&mut player, &mut volume, &mut ui, &reads);
    assert_eq!(
        player.refill(&mut volume, &mut ui, &mut frames).unwrap(),
        Refill::Frames {
            count: 480,
            last: true
        }
    );
    assert_eq!(frames[0], [2457, -2457]);
    player.finish(&mut ui);
    assert_eq!(
        player.service(Some(&mut volume), &mut ui).unwrap(),
        Service::Flush
    );
    assert_eq!(ui.transport(), None);
    assert_eq!(ui.music_index(), 1);

    // The catalog file cursor has reached EOF. Starting that same track
    // again must rewind to the header without a directory lookup.
    let before = reads.get();
    assert_eq!(
        input(&mut player, &mut volume, &mut ui, Event::Select),
        Service::Flush
    );
    assert_eq!(reads.get(), before);
    prime(&mut player, &mut volume, &mut ui, &reads);
    assert_eq!(
        player.refill(&mut volume, &mut ui, &mut frames).unwrap(),
        Refill::Frames {
            count: 480,
            last: true
        }
    );
    assert_eq!(frames[479], [2457, -2457]);
}

#[derive(Default)]
struct Wire {
    active: bool,
    blocks: usize,
}

impl MockDma for &mut Wire {
    type Error = std::convert::Infallible;

    fn submit(&mut self, slots: &SlotBuffer, words: usize) -> Result<(), Self::Error> {
        assert!(!self.active);
        assert_eq!(words, 2 * BUFFER_FRAMES);
        if self.blocks == 0 {
            assert!(slots[0][0] < slots[479][0]);
        } else {
            assert_eq!(slots[0], [2457u32 << 16, (-2457i32 as u32) << 16]);
        }
        self.active = true;
        self.blocks += 1;
        Ok(())
    }

    fn complete(&mut self) -> Result<bool, Self::Error> {
        assert!(self.active);
        self.active = false;
        Ok(true)
    }

    fn halt(&mut self) {
        self.active = false;
    }
}

#[test]
fn sustained_fragmented_stream_with_objective_four_buffers() {
    let (reads, removed) = (Cell::new(0), Cell::new(false));
    let mut disk = Disk::new(&reads, &removed);
    disk.root(1, WAV_FRAMES);
    let mut volume = Fat32::mount(&mut disk).unwrap();
    let mut player = Player::EMPTY;
    let mut ui = Ui::standalone();
    player.mount(&volume, &mut ui);
    input(&mut player, &mut volume, &mut ui, Event::Select);
    input(&mut player, &mut volume, &mut ui, Event::Select);
    player.poll_background(&mut volume, &mut ui).unwrap();
    input(&mut player, &mut volume, &mut ui, Event::Select);
    prime(&mut player, &mut volume, &mut ui, &reads);

    let mut buffers = Buffers::EMPTY;
    let mut wire = Wire::default();
    let mut tx = Tx::new(&mut wire, &mut buffers);
    assert!(tx.start());
    let mut max_refill_time = std::time::Duration::default();
    let mut max_refill_reads = 0;
    for block in 0..310 {
        let start = Instant::now();
        let before = reads.get();
        assert!(
            tx.try_refill(|pcm| {
                let result = player.refill(&mut volume, &mut ui, pcm)?;
                assert_eq!(
                    result,
                    Refill::Frames {
                        count: BUFFER_FRAMES,
                        last: block == 309
                    }
                );
                Ok::<_, opendac_board::library::Error<()>>(BUFFER_FRAMES)
            })
            .unwrap()
        );
        max_refill_time = max_refill_time.max(start.elapsed());
        max_refill_reads = max_refill_reads.max(reads.get() - before);
        assert_eq!(
            player.poll_background(&mut volume, &mut ui).unwrap(),
            Background::Idle
        );
        assert_eq!(tx.service().unwrap(), Progress::Submitted);
    }
    tx.stop();
    assert_eq!(tx.service().unwrap(), Progress::Idle);
    assert_eq!(wire.blocks, 310);
    player.finish(&mut ui);
    assert_eq!(
        player.service(Some(&mut volume), &mut ui).unwrap(),
        Service::Flush
    );
    assert!(max_refill_reads <= 20);
    let player_bytes = size_of::<Player>();
    assert!(player_bytes <= 18 * 1024, "{player_bytes} bytes");
    eprintln!(
        "310 blocks, no underflows, max refill {max_refill_reads} reads or {max_refill_time:?} on host, player {player_bytes} B plus {} B for objective 4 buffers",
        size_of::<Buffers>()
    );
}

#[test]
fn fault_discards_partial_pcm_and_remount_discards_cached_entries() {
    let (reads, removed) = (Cell::new(0), Cell::new(false));
    let mut disk = Disk::new(&reads, &removed);
    disk.root(0, WAV_FRAMES);
    disk.fault = Some(data(file_cluster(FIRST_WAVE, 1)));
    let mut player = Player::EMPTY;
    let mut ui = Ui::standalone();
    {
        let mut volume = Fat32::mount(&mut disk).unwrap();
        player.mount(&volume, &mut ui);
        input(&mut player, &mut volume, &mut ui, Event::Select);
        input(&mut player, &mut volume, &mut ui, Event::Select);
        player.poll_background(&mut volume, &mut ui).unwrap();
        input(&mut player, &mut volume, &mut ui, Event::Play);
        prime(&mut player, &mut volume, &mut ui, &reads);
        let mut frames = [[-1; 2]; 120];
        assert!(player.refill(&mut volume, &mut ui, &mut frames).is_err());
        assert_eq!(frames, [[0; 2]; 120]);
        assert_eq!(ui.transport(), None);
        assert_eq!(player.title(&ui), "");
        assert_eq!(
            player.service(Some(&mut volume), &mut ui).unwrap(),
            Service::Flush
        );
    }
    assert_eq!(
        player
            .input::<Disk<'_>>(None, &mut ui, Event::Play)
            .unwrap(),
        Service::Remount
    );
    let mut replacement = Disk::new(&reads, &removed);
    let size = replacement.wave(80, 2, "New", "", "", 1);
    replacement.dir_entry(2, 0, b"NEW     WAV", 80, size);
    let mut volume = Fat32::mount(&mut replacement).unwrap();
    player.mount(&volume, &mut ui);
    input(&mut player, &mut volume, &mut ui, Event::Select);
    input(&mut player, &mut volume, &mut ui, Event::Select);
    player.poll_background(&mut volume, &mut ui).unwrap();
    assert_eq!(player.title(&ui), "NEW.WAV");
    removed.set(true);
    assert!(player.poll_background(&mut volume, &mut ui).is_err());
    assert_eq!(player.removed(&mut ui, Directory::Missing), Service::Flush);
    assert_eq!(player.title(&ui), "");
}

#[test]
fn cached_folder_cursor_identity_and_volume_survive_browsing() {
    let (reads, removed) = (Cell::new(0), Cell::new(false));
    let mut disk = Disk::new(&reads, &removed);
    disk.root(0, 4 * BUFFER_FRAMES);
    disk.dir_entry(2, 1, b"ALBUM      ", 50, 0);
    disk.link(50, 0x0fff_ffff);
    let mut volume = Fat32::mount(&mut disk).unwrap();
    let mut player = Player::EMPTY;
    let mut ui = Ui::standalone();
    player.mount(&volume, &mut ui);
    input(&mut player, &mut volume, &mut ui, Event::Select);
    input(&mut player, &mut volume, &mut ui, Event::Select);
    player.poll_background(&mut volume, &mut ui).unwrap();
    assert_eq!(player.title(&ui), "ONE.WAV");
    player.poll_background(&mut volume, &mut ui).unwrap();
    assert_eq!(player.title(&ui), "ONE.WAV");
    assert_eq!(ui.music_index(), 1);
    input(&mut player, &mut volume, &mut ui, Event::Select);
    prime(&mut player, &mut volume, &mut ui, &reads);
    let mut frames = [[0; 2]; BUFFER_FRAMES];
    player.refill(&mut volume, &mut ui, &mut frames).unwrap();
    input(&mut player, &mut volume, &mut ui, Event::Select);
    input(&mut player, &mut volume, &mut ui, Event::Rotate(-1));
    assert_eq!(player.title(&ui), "ALBUM");
    assert_eq!(ui.music_volume(), 15);
    input(&mut player, &mut volume, &mut ui, Event::Play);
    assert!(ui.music_now_playing());
    input(&mut player, &mut volume, &mut ui, Event::Rotate(-1000));
    assert_eq!(ui.music_volume(), 100);
    player.refill(&mut volume, &mut ui, &mut frames).unwrap();
    assert!(frames[0][0] > 2457 && frames[0][0] < 2600);
    assert_eq!(frames[479], [16384, -16384]);
    input(&mut player, &mut volume, &mut ui, Event::Rotate(1000));
    assert_eq!(ui.music_volume(), 0);
    player.refill(&mut volume, &mut ui, &mut frames).unwrap();
    assert!(frames[0][0] > 16_200 && frames[0][0] < 16_384);
    assert_eq!(frames[479], [0, 0]);
    input(&mut player, &mut volume, &mut ui, Event::Back);
    assert_eq!(player.title(&ui), "ONE.WAV");
    assert_eq!(ui.music_index(), 1);
}

#[test]
fn deep_requested_folder_and_catalog_resume_without_rereading_audio() {
    let (reads, removed) = (Cell::new(0), Cell::new(false));
    let mut disk = Disk::new(&reads, &removed);
    let size = disk.wave(90, 2, "Deep", "Artist", "Artist", 1);
    disk.dir_entry(2, 0, b"FOLDER     ", 50, 0);
    for depth in 0..8u32 {
        let parent = 50 + depth;
        disk.link(parent, 0x0fff_ffff);
        if depth == 7 {
            disk.dir_entry(parent, 0, b"DEEP    WAV", 90, size);
        } else {
            disk.dir_entry(parent, 0, b"FOLDER     ", parent + 1, 0);
        }
    }
    let mut volume = Fat32::mount(&mut disk).unwrap();
    let mut player = Player::EMPTY;
    let mut ui = Ui::standalone();
    let start = Instant::now();
    player.mount(&volume, &mut ui);
    input(&mut player, &mut volume, &mut ui, Event::Select);
    for _ in 0..9 {
        input(&mut player, &mut volume, &mut ui, Event::Select);
        player.poll_background(&mut volume, &mut ui).unwrap();
    }
    assert_eq!(player.title(&ui), "DEEP.WAV");
    assert_eq!(reads.get(), 10);
    eprintln!(
        "eight-deep folder selectable in {:?}, {} reads including mount",
        start.elapsed(),
        reads.get()
    );
    until(&mut player, &mut volume, &mut ui, &reads, |p| {
        p.index_progress().complete
    });
    assert_eq!(player.index_progress().folders, 9);
    assert_eq!(player.index_progress().tracks, 1);
    for _ in 0..8 {
        input(&mut player, &mut volume, &mut ui, Event::Back);
        player.poll_background(&mut volume, &mut ui).unwrap();
    }
    assert_eq!(player.title(&ui), "FOLDER");
}

#[test]
fn production_catalog_resumes_after_folder_priority_and_reuses_nested_tracks() {
    use opendac_board::library::Folders;

    let (reads, removed) = (Cell::new(0), Cell::new(false));
    let mut disk = Disk::new(&reads, &removed);
    for i in 0..9 {
        let name = format!("DIR{i}       ");
        disk.dir_entry(2, i, name.as_bytes().try_into().unwrap(), 3 + i as u32, 0);
        disk.link(3 + i as u32, 0x0fff_ffff);
    }
    disk.dir_entry(11, 0, b"SUB        ", 12, 0);
    disk.link(12, 0x0fff_ffff);
    let size = disk.wave(FIRST_WAVE, 1, "Nested", "Performer", "Artist", 1);
    disk.dir_entry(12, 0, b"DEEP    WAV", FIRST_WAVE, size);
    let mut volume = Fat32::mount(&mut disk).unwrap();
    let mut stage = [0; 512];
    let mut poll = |player: &mut Folders, ui: &mut Ui| {
        let before = reads.get();
        player.poll(&mut volume, ui, &mut stage).unwrap();
        assert!(reads.get() - before <= 1);
    };
    let mut player = Folders::EMPTY;
    let mut ui = Ui::standalone();
    player.reset(
        &mut ui,
        Directory::Loaded {
            folders: 0,
            tracks: 0,
        },
    );
    for _ in 0..4 {
        poll(&mut player, &mut ui);
    }
    let running = player.progress();
    assert!(running.folders > 1 && !running.complete);
    player.input(&mut ui, Event::Select);
    player.input(&mut ui, Event::Select);
    for _ in 0..PAGE_ENTRIES {
        poll(&mut player, &mut ui);
        assert_eq!(player.progress(), running);
    }
    assert_eq!(player.title(&ui), "DIR0");
    player.input(&mut ui, Event::Back);
    player.input(&mut ui, Event::Back);
    player.input(&mut ui, Event::Rotate(2));
    player.input(&mut ui, Event::Select);
    for _ in 0..100 {
        poll(&mut player, &mut ui);
        if player.progress().complete {
            break;
        }
    }
    assert!(player.progress().complete);
    assert_eq!(
        (player.progress().folders, player.progress().tracks),
        (11, 1)
    );
    assert_eq!(player.title(&ui), "Artist");
    player.input(&mut ui, Event::Select);
    assert_eq!(player.title(&ui), "Same Album");
    player.input(&mut ui, Event::Select);
    assert_eq!(player.title(&ui), "Nested");
    let entry = player.entry(0).unwrap();
    assert_eq!((entry.first_cluster(), entry.size), (FIRST_WAVE, size));
    for _ in 0..3 {
        player.input(&mut ui, Event::Back);
    }
    player.input(&mut ui, Event::Rotate(-1));
    player.input(&mut ui, Event::Select);
    assert_eq!(player.title(&ui), "Nested");
    player.reset(&mut ui, Directory::Missing);
    assert_eq!(player.progress(), Default::default());
    assert_eq!(player.title(&ui), "");
}

#[test]
fn full_catalog_services_audio_through_group_navigation() {
    use opendac_board::library::Folders;

    let (reads, removed) = (Cell::new(0), Cell::new(false));
    let mut disk = Disk::new(&reads, &removed);
    disk.root(31, 1);
    let mut volume = Fat32::mount(&mut disk).unwrap();
    let mut player = Folders::EMPTY;
    let mut ui = Ui::standalone();
    player.reset(
        &mut ui,
        Directory::Loaded {
            folders: 0,
            tracks: 0,
        },
    );
    let mut stage = [0; 512];
    for _ in 0..500 {
        player.poll(&mut volume, &mut ui, &mut stage).unwrap();
        if player.progress().complete {
            break;
        }
    }
    assert_eq!(player.progress().tracks, 32);
    player.input(&mut ui, Event::Rotate(2));
    for (event, title) in [
        (Event::Select, "Compilation"),
        (Event::Select, "Same Album"),
        (Event::Select, "Song"),
        (Event::Back, "Same Album"),
        (Event::Back, "Compilation"),
    ] {
        let mut calls = 0;
        player.input_serviced(&mut ui, event, &mut || calls += 1);
        assert_eq!(player.title(&ui), title);
        assert!(calls >= 32, "only {calls} service calls for {title}");
        if title == "Song" {
            // Equal titles must retain all tracks, with service inside the
            // comparison loop as well as between rows.
            assert!(player.entry(31).is_some());
            // Equal keys always take the upper half of the binary search.
            let comparisons: u32 = (1u32..=32).map(u32::ilog2).sum();
            assert_eq!(calls, 32 + comparisons);
        }
    }
}

#[path = "../src/bin/player/queue.rs"]
mod menu_queue;

mod large_card {
    use super::*;
    use opendac_board::library::Folders;

    #[cfg(feature = "player")]
    mod persistent {
        use super::*;
        use opendac_board::fat::OwnedFat32;
        struct Card<'a> {
            disk: Disk<'a>,
            cid: u32,
            tags: Vec<u64>,
            writes: Vec<u64>,
        }
        impl BlockDevice for Card<'_> {
            type Error = ();
            fn sectors(&self) -> u64 {
                self.disk.sectors()
            }
            fn read_sector(&mut self, lba: u64, out: &mut [u8; 512]) -> Result<(), ()> {
                if lba >= data(BASE) {
                    self.tags.push(lba);
                }
                self.disk.read_sector(lba, out)
            }
            fn cache_id(&self) -> Option<[u32; 4]> {
                Some([1, 2, 3, self.cid])
            }
            fn cache_write(&mut self, lba: u64, b: &[u8; 512]) -> bool {
                self.writes.push(lba);
                *self.disk.sector(lba) = *b;
                true
            }
        }
        fn card<'a>(reads: &'a Cell<u32>, removed: &'a Cell<bool>, count: usize) -> Card<'a> {
            let mut disk = Disk::new(reads, removed);
            populate(&mut disk, count, false);
            disk.link(1, 0x0fff_ffff);
            Card {
                disk,
                cid: 4,
                tags: vec![],
                writes: vec![],
            }
        }
        fn boot(c: &mut Card<'_>) -> (Folders, Ui) {
            c.tags.clear();
            c.writes.clear();
            let mut p = Folders::EMPTY;
            let mut ui = Ui::standalone();
            p.enable_catalog();
            p.reset(
                &mut ui,
                Directory::Loaded {
                    folders: 0,
                    tracks: 0,
                },
            );
            (p, ui)
        }
        fn poll(c: &mut Card<'_>, p: &mut Folders, ui: &mut Ui, count: usize) {
            let mut v = OwnedFat32::mount(c).unwrap();
            for _ in 0..count {
                p.poll(&mut v, ui, &mut [0; 512]).unwrap();
            }
        }
        #[test]
        fn home_preload_never_creates_or_repairs_a_snapshot() {
            let (reads, removed) = (Cell::new(0), Cell::new(false));
            let mut c = card(&reads, &removed, 70);
            for stage in 0..3 {
                if stage == 2 {
                    c.disk.sector(data(2))[22] += 1;
                }
                let (mut p, mut ui) = boot(&mut c);
                {
                    let mut v = OwnedFat32::mount(&mut c).unwrap();
                    for _ in 0..600 {
                        p.preload_catalog(&mut v, &mut [0; 512]).unwrap();
                    }
                }
                assert!(c.tags.is_empty() && c.writes.is_empty());
                if stage == 1 {
                    assert_eq!(p.progress().tracks, 70);
                    let before = reads.get();
                    p.input(&mut ui, Event::Rotate(2));
                    p.input(&mut ui, Event::Select);
                    poll(&mut c, &mut p, &mut ui, 35);
                    assert_eq!(p.title(&ui), "A0000");
                    assert_eq!(reads.get() - before, 1); // fixture remount only
                } else {
                    poll(&mut c, &mut p, &mut ui, 4000);
                    assert!(!c.writes.is_empty());
                }
            }
        }

        #[test]
        fn reboot_cached_groups_precede_verification_and_rebuild_ignores_cache() {
            let (reads, removed) = (Cell::new(0), Cell::new(false));
            let mut c = card(&reads, &removed, 813);
            let (mut p, mut ui) = boot(&mut c);
            poll(&mut c, &mut p, &mut ui, 20000);
            assert_eq!(p.progress().tracks, 813);
            assert!(!c.writes.is_empty());
            for view in [2, 3] {
                let (mut p, mut ui) = boot(&mut c);
                p.input(&mut ui, Event::Rotate(view));
                p.input(&mut ui, Event::Select);
                let before = reads.get();
                poll(&mut c, &mut p, &mut ui, 35);
                assert_eq!(p.title(&ui), if view == 2 { "A0000" } else { "Album 0000" });
                eprintln!("cached view {view}: {} sectors", reads.get() - before);
                assert!(reads.get() - before < 290);
                p.input(&mut ui, Event::Back);
                poll(&mut c, &mut p, &mut ui, 4000);
                assert_eq!(p.progress().tracks, 813);
                assert!(c.tags.is_empty() && c.writes.is_empty());
            }
            let (mut p, mut ui) = boot(&mut c);
            p.rebuild_library();
            poll(&mut c, &mut p, &mut ui, 20000);
            assert!(!c.writes.is_empty() && c.tags.contains(&data(BASE + 812)));
        }

        #[test]
        fn reconcile_only_changed_tracks_and_reject_stale_keys() {
            let (reads, removed) = (Cell::new(0), Cell::new(false));
            let mut c = card(&reads, &removed, 70);
            let (mut p, mut ui) = boot(&mut c);
            poll(&mut c, &mut p, &mut ui, 4000);
            // Edited tag with identical file size but a new FAT modification time.
            let block = c.disk.sector(data(BASE));
            let pos = block.windows(5).position(|x| x == b"A0000").unwrap();
            block[pos..pos + 5].copy_from_slice(b"00000");
            let dir = c.disk.sector(data(2));
            dir[22] = 42;
            let size = u32::from_le_bytes(dir[28..32].try_into().unwrap());
            dir[32] = 0xe5;
            dir[64] = b'Z';
            let n = c.disk.wave(BASE + 80, 1, "Added", "Solo", "New", 1);
            c.disk.dir_entry(2, 71, b"ADDED   WAV", BASE + 80, n);
            let (mut p, mut ui) = boot(&mut c);
            poll(&mut c, &mut p, &mut ui, 1);
            {
                let mut v = OwnedFat32::mount(&mut c).unwrap();
                let mut valid = None;
                for _ in 0..200 {
                    valid = p.check_cached_start(&mut v, &mut [0; 512], BASE, size);
                    if valid.is_some() {
                        break;
                    }
                }
                assert_eq!(valid, Some(false));
                assert_eq!(
                    p.check_cached_start(&mut v, &mut [0; 512], BASE + 1, size),
                    Some(false)
                );
                assert_eq!(
                    p.check_cached_start(&mut v, &mut [0; 512], BASE + 3, size),
                    Some(true)
                );
            }
            poll(&mut c, &mut p, &mut ui, 4000);
            c.tags.sort();
            c.tags.dedup();
            assert_eq!(c.tags, [data(BASE), data(BASE + 2), data(BASE + 80)]);
            assert!(!c.writes.is_empty());
            assert_eq!(p.progress().tracks, 70);
            let (mut p, mut ui) = boot(&mut c);
            poll(&mut c, &mut p, &mut ui, 4000);
            assert!(c.tags.is_empty() && c.writes.is_empty());
            p.input(&mut ui, Event::Rotate(2));
            p.input(&mut ui, Event::Select);
            poll(&mut c, &mut p, &mut ui, 50);
            assert_eq!(p.title(&ui), "00000");
        }

        #[test]
        fn moving_a_file_and_deleting_a_representative_preserves_shared_labels() {
            let (reads, removed) = (Cell::new(0), Cell::new(false));
            let mut c = card(&reads, &removed, 5);
            for (i, owner) in ["Shared", "Solo", "Shared", "Other", "Shared"]
                .into_iter()
                .enumerate()
            {
                let n = c.disk.wave(BASE + i as u32, 1, "Title", owner, owner, 1);
                let alias = format!("F{i:07}WAV");
                c.disk.dir_entry(
                    2,
                    i,
                    alias.as_bytes().try_into().unwrap(),
                    BASE + i as u32,
                    n,
                );
            }
            let (mut p, mut ui) = boot(&mut c);
            poll(&mut c, &mut p, &mut ui, 500);
            let dir = c.disk.sector(data(2));
            dir[0] = 0xe5;
            let moved: [u8; 32] = dir[96..128].try_into().unwrap();
            dir[96] = 0xe5;
            c.disk.dir_entry(2, 6, b"NEWFOLD    ", 900, 0);
            c.disk.link(900, 0x0fff_ffff);
            c.disk.sector(data(900))[..32].copy_from_slice(&moved);
            for first in [true, false] {
                let (mut p, mut ui) = boot(&mut c);
                poll(&mut c, &mut p, &mut ui, 500);
                assert_eq!(p.progress().tracks, 4);
                c.tags.dedup();
                if first {
                    assert_eq!(c.tags, [data(BASE + 3)]);
                } else {
                    assert!(c.tags.is_empty() && c.writes.is_empty());
                }
            }
        }

        #[test]
        fn invalid_snapshot_wrong_volume_or_card_forces_fresh_walk() {
            let (reads, removed) = (Cell::new(0), Cell::new(false));
            let mut c = card(&reads, &removed, 70);
            for i in 0..4 {
                match i {
                    1 => c.cid += 1,
                    2 => c.disk.sector(0)[67] += 1,
                    3 => {
                        let header = *c.writes.last().unwrap();
                        c.disk.sector(header + 1)[5] ^= 1;
                    }
                    _ => {}
                }
                let (mut p, mut ui) = boot(&mut c);
                poll(&mut c, &mut p, &mut ui, 4000);
                assert!(!c.tags.is_empty() && !c.writes.is_empty());
                assert_eq!(p.progress().tracks, 70);
            }
        }
    }

    const BASE: u32 = 1024;

    fn populate(disk: &mut Disk<'_>, count: usize, long: bool) {
        for i in 0..count {
            let first = BASE + i as u32;
            let title = format!(
                "T{i:04}{}",
                if long { "z".repeat(110) } else { String::new() }
            );
            let size = disk.wave(first, 1, &title, "Solo", &format!("A{i:04}"), 1);
            // Keep the fixture's RIFF lengths unchanged.
            let bytes = disk.sector(data(first));
            let at = bytes.windows(10).position(|w| w == b"Same Album").unwrap();
            bytes[at..at + 10].copy_from_slice(format!("Album {i:04}").as_bytes());
            let alias = format!("F{i:07}WAV");
            disk.dir_entry(2, i, alias.as_bytes().try_into().unwrap(), first, size);
        }
        let end = 2 + ((count - 1) / 16) as u32;
        for c in 2..end {
            disk.link(c, c + 1);
        }
        disk.link(end, 0x0fff_ffff);
    }

    fn open(view: i32) -> (Folders, Ui) {
        start(Folders::EMPTY, view)
    }

    fn start(mut player: Folders, view: i32) -> (Folders, Ui) {
        let mut ui = Ui::standalone();
        player.reset(
            &mut ui,
            Directory::Loaded {
                folders: 0,
                tracks: 0,
            },
        );
        player.input(&mut ui, Event::Rotate(view));
        player.input(&mut ui, Event::Select);
        if view == 0 {
            player.input(&mut ui, Event::Select);
        }
        (player, ui)
    }

    fn settle(p: &mut Folders, ui: &mut Ui, volume: &mut Fat32<'_, Disk<'_>>, reads: &Cell<u32>) {
        for _ in 0..20000 {
            let before = reads.get();
            p.poll(volume, ui, &mut [0; 512]).unwrap();
            assert!(reads.get() - before <= 1);
            if p.progress().complete || p.progress().full {
                return;
            }
        }
        panic!("catalog stalled");
    }

    // Counts reads at the storage boundary, including FAT and metadata sectors.
    // Keep the default fixture path separate from the opt-in background catalog.
    #[cfg(feature = "player")]
    fn catalog_cost(disk: &mut Disk<'_>, view: i32, preindex: bool, reads: &Cell<u32>) -> u32 {
        let mut volume = Fat32::mount(disk).unwrap();
        let mut p = Folders::EMPTY;
        let mut ui = Ui::standalone();
        p.reset(
            &mut ui,
            Directory::Loaded {
                folders: 0,
                tracks: 0,
            },
        );
        if preindex {
            p.enable_catalog();
            for _ in 0..20000 {
                let before = reads.get();
                p.poll(&mut volume, &mut ui, &mut [0; 512]).unwrap();
                assert!(reads.get() - before <= 1, "idle poll exceeded one sector");
                if p.progress().complete {
                    break;
                }
            }
            assert!(p.progress().complete, "idle catalog did not finish");
            assert!(!p.metadata, "idle scan changed the visible source");
        }
        p.input(&mut ui, Event::Rotate(view));
        let before = reads.get();
        p.input(&mut ui, Event::Select);
        settle(&mut p, &mut ui, &mut volume, reads);
        assert_eq!(p.title(&ui), if view == 2 { "A0000" } else { "Album 0000" });
        reads.get() - before
    }

    #[test]
    #[cfg(feature = "player")]
    fn idle_catalog_preserves_pending_walk_but_forgets_previous_mount() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        populate(&mut disk, 70, false);
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let mut p = Folders::EMPTY;
        p.enable_catalog();
        let (mut p, mut ui) = start(p, 2);
        for _ in 0..80 {
            p.poll(&mut volume, &mut ui, &mut [0; 512]).unwrap();
        }
        let scanned = p.progress().tracks;
        assert!((1..70).contains(&scanned));
        p.input(&mut ui, Event::Back);
        assert!(!p.metadata);
        assert_eq!(p.progress().tracks, scanned);
        settle(&mut p, &mut ui, &mut volume, &reads);
        assert_eq!(p.progress().tracks, 70);

        let mut replacement = Disk::new(&reads, &removed);
        let size = replacement.wave(BASE, 1, "New", "Other", "Replacement", 1);
        replacement.dir_entry(2, 0, b"OTHER   WAV", BASE, size);
        let mut volume = Fat32::mount(&mut replacement).unwrap();
        let (mut p, mut ui) = start(p, 2);
        assert_eq!(p.progress().tracks, 0);
        settle(&mut p, &mut ui, &mut volume, &reads);
        assert_eq!(p.title(&ui), "Replacement");
    }

    #[test]
    #[cfg(feature = "player")]
    fn idle_catalog_text_overflow_keeps_groups_beyond_capacity() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        populate(&mut disk, 500, true);
        // Make the last file sort first, beyond the text arena's capacity.
        let bytes = disk.sector(data(BASE + 499));
        let at = bytes.windows(5).position(|w| w == b"A0499").unwrap();
        bytes[at..at + 5].copy_from_slice(b"00000");
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let mut p = Folders::EMPTY;
        p.enable_catalog();
        let (mut p, mut ui) = start(p, 2);
        settle(&mut p, &mut ui, &mut volume, &reads);
        assert_eq!(p.title(&ui), "00000");
    }

    #[test]
    #[cfg(feature = "player")]
    fn idle_catalog_reduces_first_group_open_reads() {
        for view in [2, 3] {
            let (cold_reads, cold_removed) = (Cell::new(0), Cell::new(false));
            let mut cold_disk = Disk::new(&cold_reads, &cold_removed);
            populate(&mut cold_disk, 70, false);
            let cold = catalog_cost(&mut cold_disk, view, false, &cold_reads);
            let (warm_reads, warm_removed) = (Cell::new(0), Cell::new(false));
            let mut warm_disk = Disk::new(&warm_reads, &warm_removed);
            populate(&mut warm_disk, 70, false);
            let warm = catalog_cost(&mut warm_disk, view, true, &warm_reads);
            eprintln!(
                "view {view}: default cold open {cold} reads; idle-indexed first open {warm} reads"
            );
            assert!(cold > 0);
            assert_eq!(warm, 0);
        }
    }

    #[test]
    #[cfg(feature = "player")]
    fn idle_catalog_keeps_group_pages_and_reentry_without_reads() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        populate(&mut disk, 70, false);
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let mut p = Folders::EMPTY;
        let mut ui = Ui::standalone();
        p.reset(
            &mut ui,
            Directory::Loaded {
                folders: 0,
                tracks: 0,
            },
        );
        p.enable_catalog();
        for _ in 0..20000 {
            let before = reads.get();
            p.poll(&mut volume, &mut ui, &mut [0; 512]).unwrap();
            assert!(reads.get() - before <= 1);
            if p.progress().complete {
                break;
            }
        }
        assert!(p.progress().complete);
        p.input(&mut ui, Event::Rotate(3));
        p.input(&mut ui, Event::Select);
        settle(&mut p, &mut ui, &mut volume, &reads);
        for i in 1..=33 {
            p.input(&mut ui, Event::Next);
            settle(&mut p, &mut ui, &mut volume, &reads);
            assert_eq!(p.title(&ui), format!("Album {i:04}"));
        }
        let before = reads.get();
        p.input(&mut ui, Event::Previous);
        settle(&mut p, &mut ui, &mut volume, &reads);
        assert_eq!(p.title(&ui), "Album 0032");
        p.input(&mut ui, Event::Back);
        settle(&mut p, &mut ui, &mut volume, &reads);
        p.input(&mut ui, Event::Select);
        settle(&mut p, &mut ui, &mut volume, &reads);
        assert_eq!(p.title(&ui), "Album 0000");
        assert_eq!(
            reads.get(),
            before,
            "cached page navigation or re-entry read the card"
        );
    }

    #[test]
    #[cfg(feature = "player")]
    fn idle_catalog_keeps_shared_album_under_each_artist() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        populate(&mut disk, 70, false);
        for (i, artist) in ["0 Artist A", "0 Artist B"].into_iter().enumerate() {
            let first = BASE + i as u32;
            let size = disk.wave(first, 1, &format!("T{i:04}"), "Performer", artist, 1);
            let alias = format!("F{i:07}WAV");
            disk.dir_entry(2, i, alias.as_bytes().try_into().unwrap(), first, size);
        }
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let mut p = Folders::EMPTY;
        let mut ui = Ui::standalone();
        p.reset(
            &mut ui,
            Directory::Loaded {
                folders: 0,
                tracks: 0,
            },
        );
        p.enable_catalog();
        for _ in 0..20000 {
            let before = reads.get();
            p.poll(&mut volume, &mut ui, &mut [0; 512]).unwrap();
            assert!(reads.get() - before <= 1);
            if p.progress().complete {
                break;
            }
        }
        assert!(p.progress().complete);
        p.input(&mut ui, Event::Rotate(2));
        p.input(&mut ui, Event::Select);
        settle(&mut p, &mut ui, &mut volume, &reads);
        for (i, artist) in ["0 Artist A", "0 Artist B"].into_iter().enumerate() {
            if i > 0 {
                p.input(&mut ui, Event::Next);
                settle(&mut p, &mut ui, &mut volume, &reads);
            }
            assert_eq!(p.title(&ui), artist);
            p.input(&mut ui, Event::Select);
            settle(&mut p, &mut ui, &mut volume, &reads);
            assert_eq!(p.title(&ui), "Same Album");
            p.input(&mut ui, Event::Select);
            settle(&mut p, &mut ui, &mut volume, &reads);
            assert_eq!(p.entry(0).unwrap().first_cluster(), BASE + i as u32);
            p.input(&mut ui, Event::Back);
            settle(&mut p, &mut ui, &mut volume, &reads);
            p.input(&mut ui, Event::Back);
            settle(&mut p, &mut ui, &mut volume, &reads);
        }
    }

    #[test]
    fn grouped_back_caches_case_distinct_artists_and_preserves_track_hints() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        // Exceed one track window so Artists switches to grouped scans.
        populate(&mut disk, 34, false);
        for i in 0..34 {
            let (artist, title) = if i < 2 {
                ("ARTIST", "Shared Title".to_owned())
            } else {
                ("Artist", format!("T{i:04}"))
            };
            let first = BASE + i as u32;
            let size = disk.wave(first, 1, &title, "Solo", artist, 1);
            let alias = format!("F{i:07}WAV");
            disk.dir_entry(2, i, alias.as_bytes().try_into().unwrap(), first, size);
        }

        let mut volume = Fat32::mount(&mut disk).unwrap();
        let (mut p, mut ui) = open(2);
        settle(&mut p, &mut ui, &mut volume, &reads);
        assert_eq!(viewport(&p, &ui), ["ARTIST", "Artist", ""]);
        for title in ["Same Album", "Shared Title"] {
            p.input(&mut ui, Event::Select);
            settle(&mut p, &mut ui, &mut volume, &reads);
            assert_eq!(p.title(&ui), title);
        }
        let mut buffer = [0; Folders::LABEL_BYTES];
        assert_eq!(p.display_row(0, &mut buffer), "01 F0000000 Shared Title");
        assert_eq!(p.display_row(1, &mut buffer), "01 F0000001 Shared Title");

        p.input(&mut ui, Event::Next);
        let selected = p.entry(ui.music_index()).unwrap();
        assert_eq!(selected.first_cluster(), BASE + 1);
        assert_eq!(p.input(&mut ui, Event::Select), Service::Flush);
        // SAFETY: Queue's all-zero state is its documented initialization.
        let mut q: menu_queue::Queue = unsafe { core::mem::zeroed() };
        q.capture(&mut p);
        p.request.take();
        p.input(&mut ui, Event::Select);

        let before = reads.get();
        for title in ["Same Album", "ARTIST"] {
            p.input(&mut ui, Event::Back);
            settle(&mut p, &mut ui, &mut volume, &reads);
            assert_eq!(p.title(&ui), title);
            assert_eq!(reads.get(), before, "Back to {title}");
        }
        assert_eq!(viewport(&p, &ui), ["ARTIST", "Artist", ""]);
        p.input(&mut ui, Event::Next);
        for _ in 0..2 {
            p.input(&mut ui, Event::Select);
            settle(&mut p, &mut ui, &mut volume, &reads);
        }
        assert_eq!(p.entry(0).unwrap().first_cluster(), BASE + 2);
        assert_eq!(ui.music_playing_index(), Some(1));
        assert_eq!(q.key(&p, 1), (BASE + 1, selected.size));
        assert_eq!(q.secondary(&p, 1), "Solo");

        q.restore(&mut p, &mut ui, 1);
        settle(&mut p, &mut ui, &mut volume, &reads);
        assert_eq!(ui.music_index(), 1);
        assert_eq!(p.entry(1).unwrap().first_cluster(), BASE + 1);
        assert_eq!(p.display_row(0, &mut buffer), "01 F0000000 Shared Title");
        assert_eq!(p.display_row(1, &mut buffer), "01 F0000001 Shared Title");
    }

    #[test]
    fn albums_revisit_both_windows_without_reads_then_continue() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        populate(&mut disk, 70, false);
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let (mut p, mut ui) = open(3);
        settle(&mut p, &mut ui, &mut volume, &reads);
        for i in 1..=32 {
            p.input(&mut ui, Event::Next);
            settle(&mut p, &mut ui, &mut volume, &reads);
            assert_eq!(p.title(&ui), format!("Album {i:04}"));
        }
        let before = reads.get();
        for (event, title) in [(Event::Previous, "Album 0031"), (Event::Next, "Album 0032")] {
            p.input(&mut ui, event);
            settle(&mut p, &mut ui, &mut volume, &reads);
            assert_eq!(p.title(&ui), title);
            assert_eq!(reads.get(), before);
        }
        p.input(&mut ui, Event::Rotate(32));
        settle(&mut p, &mut ui, &mut volume, &reads);
        assert_eq!(p.title(&ui), "Album 0064");
        p.input(&mut ui, Event::Select);
        settle(&mut p, &mut ui, &mut volume, &reads);
        assert_eq!(
            p.entry(ui.music_index()).unwrap().first_cluster(),
            BASE + 64
        );
    }

    #[test]
    fn group_windows_sort_reversed_entries_and_keep_exact_album_owners() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        populate(&mut disk, 110, false);
        let artist_prefix = "x".repeat(120);
        for i in 0..110 {
            let id = if i < 106 { 105 - i } else { 0 };
            let first = BASE + i as u32;
            let artist = match i {
                106 | 108 => format!("{artist_prefix}A"),
                107 | 109 => format!("{artist_prefix}a"),
                _ => "Artist".to_string(),
            };
            let size = disk.wave(first, 1, &format!("T{i:04}"), "Performer", &artist, 1);
            let bytes = disk.sector(data(first));
            let at = bytes.windows(10).position(|w| w == b"Same Album").unwrap();
            bytes[at..at + 10].copy_from_slice(format!("Album {id:04}").as_bytes());
            let alias = format!("F{i:07}WAV");
            disk.dir_entry(2, i, alias.as_bytes().try_into().unwrap(), first, size);
        }

        let mut volume = Fat32::mount(&mut disk).unwrap();
        for view in [2, 3] {
            let (mut p, mut ui) = open(view);
            settle(&mut p, &mut ui, &mut volume, &reads);
            if view == 2 {
                assert_eq!(
                    viewport(&p, &ui),
                    [
                        "Artist".to_string(),
                        format!("{artist_prefix}A"),
                        format!("{artist_prefix}a")
                    ]
                );
                p.input(&mut ui, Event::Select);
                settle(&mut p, &mut ui, &mut volume, &reads);
            }
            let album_count: usize = if view == 2 { 106 } else { 108 };
            for i in 0..album_count {
                if i > 0 {
                    p.input(&mut ui, Event::Next);
                    settle(&mut p, &mut ui, &mut volume, &reads);
                }
                let id = if view == 2 { i } else { i.saturating_sub(2) };
                assert_eq!(p.title(&ui), format!("Album {id:04}"));
            }
            assert!(p.progress().complete);
            assert_eq!(p.progress().tracks, album_count);
            p.input(&mut ui, Event::Rotate(-(album_count as i32 - 2)));
            settle(&mut p, &mut ui, &mut volume, &reads);
            assert_eq!(
                p.title(&ui),
                if view == 2 {
                    "Album 0001"
                } else {
                    "Album 0000"
                }
            );
            p.input(&mut ui, Event::Select);
            settle(&mut p, &mut ui, &mut volume, &reads);
            assert_eq!(
                p.entry(0).unwrap().first_cluster(),
                BASE + if view == 2 { 104 } else { 106 }
            );
            if view == 3 {
                assert_eq!(p.entry(1).unwrap().first_cluster(), BASE + 108);
                assert!(p.entry(2).is_none());
            }
            p.input(&mut ui, Event::Back);
            settle(&mut p, &mut ui, &mut volume, &reads);
            assert_eq!(
                p.title(&ui),
                if view == 2 {
                    "Album 0001"
                } else {
                    "Album 0000"
                }
            );
        }
    }

    #[test]
    fn repeated_artists_across_windows_keep_every_album_and_track() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        populate(&mut disk, 70, false);
        for i in 0..70 {
            let first = BASE + i as u32;
            let who = if i % 2 == 0 {
                "Gracie Abrams"
            } else {
                "Hozier"
            };
            let size = disk.wave(first, 1, &format!("T{i:04}"), who, who, 1);
            disk.dir_entry(
                2,
                i,
                format!("F{i:07}WAV").as_bytes().try_into().unwrap(),
                first,
                size,
            );
        }
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let (mut p, mut ui) = open(2);
        settle(&mut p, &mut ui, &mut volume, &reads);
        assert_eq!(viewport(&p, &ui), ["Gracie Abrams", "Hozier", ""]);
        for (event, title) in [(Event::Select, "Same Album"), (Event::Select, "T0000")] {
            p.input(&mut ui, event);
            settle(&mut p, &mut ui, &mut volume, &reads);
            assert_eq!(p.title(&ui), title);
        }
        let before = reads.get();
        for (event, title) in [
            (Event::Back, "Same Album"),
            (Event::Back, "Gracie Abrams"),
            (Event::Select, "Same Album"),
            (Event::Select, "T0000"),
        ] {
            p.input(&mut ui, event);
            settle(&mut p, &mut ui, &mut volume, &reads);
            assert_eq!(p.title(&ui), title);
            assert_eq!(reads.get(), before);
        }
        for i in 0..35 {
            if i > 0 {
                p.input(&mut ui, Event::Next);
                settle(&mut p, &mut ui, &mut volume, &reads);
            }
            assert_eq!(
                p.entry(ui.music_index()).unwrap().first_cluster(),
                BASE + i * 2
            );
        }
        assert_eq!(p.input(&mut ui, Event::Select), Service::Flush);
        // SAFETY: Queue is initialized to zero by the player.
        let mut q: menu_queue::Queue = unsafe { core::mem::zeroed() };
        q.capture(&mut p);
        p.request.take();
        p.input(&mut ui, Event::Select);
        let track = ui.music_index();
        assert_eq!(q.key(&p, track).0, BASE + 68);
        for title in ["Same Album", "Gracie Abrams"] {
            p.input(&mut ui, Event::Back);
            settle(&mut p, &mut ui, &mut volume, &reads);
            assert_eq!(p.title(&ui), title);
        }
        assert_eq!(q.key(&p, track).0, BASE + 68);
        q.restore(&mut p, &mut ui, track);
        settle(&mut p, &mut ui, &mut volume, &reads);
        assert_eq!(
            p.entry(ui.music_index()).unwrap().first_cluster(),
            BASE + 68
        );
    }

    #[cfg(feature = "player")]
    #[test]
    fn raw_files_keep_the_numbered_playback_caption() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        disk.dir_entry(2, 0, b"MAGGIE     ", 50, 0);
        disk.link(50, 0x0fff_ffff);
        for (i, (album, title, num)) in [
            ("Don't Forget Me", "The Kill", "4"),
            ("Heard It", "Light", "1"),
            ("Don't Forget Me", "Drunk", "2"),
        ]
        .into_iter()
        .enumerate()
        {
            let mut file = include_bytes!("fixtures/cd_audio.flac")[..42].to_vec();
            file[4] = 0;
            let mut body = vec![0, 0, 0, 0, 4, 0, 0, 0];
            for field in [
                format!("TITLE={title}"),
                format!("ALBUM={album}"),
                format!("TRACKNUMBER={num}"),
                "ARTIST=Maggie Rogers".to_string(),
            ] {
                body.extend_from_slice(&(field.len() as u32).to_le_bytes());
                body.extend_from_slice(field.as_bytes());
            }
            file.extend_from_slice(&[132, 0, 0, body.len() as u8]);
            file.extend(body);
            file.push(255);
            let first = BASE + i as u32;
            disk.link(first, 0x0fff_ffff);
            disk.sector(data(first))[..file.len()].copy_from_slice(&file);
            disk.dir_entry(50, i, b"469AFB20FLA", first, file.len() as u32);
        }
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let (mut p, mut ui) = open(0);
        for _ in 0..40 {
            p.poll(&mut volume, &mut ui, &mut [0; 512]).unwrap();
        }
        assert_eq!(p.title(&ui), "MAGGIE");
        p.input(&mut ui, Event::Select);
        for _ in 0..60 {
            p.poll(&mut volume, &mut ui, &mut [0; 512]).unwrap();
        }
        assert_eq!(viewport(&p, &ui), ["469AFB20.FLA"; 3]);
        assert_eq!(p.entry(0).unwrap().first_cluster(), BASE);
        // SAFETY: Queue uses the same zero initialization on Nano.
        let mut q: menu_queue::Queue = unsafe { core::mem::zeroed() };
        q.capture(&mut p);
        assert_eq!(q.caption(&p, 0, &mut [0; 261]), "04 The Kill");
        let before = reads.get();
        p.input(&mut ui, Event::Back);
        assert_eq!(p.title(&ui), "MAGGIE");
        assert_eq!(reads.get(), before);
    }

    #[cfg(feature = "player")]
    #[test]
    fn back_keeps_the_selected_parent_page_through_a_long_child_walk() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        disk.link(2, 0x0fff_ffff);
        for i in 0..12 {
            disk.dir_entry(
                2,
                i,
                format!("DIR{i:02}      ").as_bytes().try_into().unwrap(),
                50 + i as u32,
                0,
            );
        }
        let size = disk.wave(BASE, 1, "Track", "Artist", "Album", 1);
        for i in 0..321 {
            disk.dir_entry(
                59,
                i,
                format!("F{i:07}WAV").as_bytes().try_into().unwrap(),
                BASE,
                size,
            );
        }
        for c in 59..79 {
            disk.link(c, c + 1);
        }
        disk.link(79, 0x0fff_ffff);
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let (mut p, mut ui) = open(0);
        let mut fill = |p: &mut Folders, ui: &mut Ui| {
            for _ in 0..100 {
                if p.page.end || p.page.next.is_some() {
                    return;
                }
                p.poll(&mut volume, ui, &mut [0; 512]).unwrap();
            }
            panic!("incomplete page");
        };
        fill(&mut p, &mut ui);
        p.input(&mut ui, Event::Rotate(9));
        fill(&mut p, &mut ui);
        assert_eq!(p.title(&ui), "DIR09");
        let rows = viewport(&p, &ui);
        p.input(&mut ui, Event::Select);
        fill(&mut p, &mut ui);
        for _ in 0..40 {
            p.input(&mut ui, Event::Rotate(8));
            fill(&mut p, &mut ui);
        }
        assert_eq!(p.title(&ui), "F0000320.WAV");
        let before = reads.get();
        p.input(&mut ui, Event::Back);
        fill(&mut p, &mut ui);
        assert_eq!(reads.get(), before);
        assert_eq!(viewport(&p, &ui), rows);
        assert_eq!(p.title(&ui), "DIR09");
        assert_eq!(p.browser_position(ui.music_index()), (10, 12));
        p.input(&mut ui, Event::Select);
        assert_eq!(p.title(&ui), "F0000320.WAV");
    }

    #[test]
    fn files_evict_the_oldest_sibling_and_clear_on_remount() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        for i in 0..3 {
            let dir = 50 + i;
            disk.dir_entry(
                2,
                i as usize,
                format!("DIR{i}       ").as_bytes().try_into().unwrap(),
                dir,
                0,
            );
            disk.link(dir, 0x0fff_ffff);
            let size = disk.wave(BASE + i, 1, "Song", "Who", "Album", 1);
            disk.dir_entry(
                dir,
                0,
                format!("FILE{i}   WAV").as_bytes().try_into().unwrap(),
                BASE + i,
                size,
            );
        }
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let (mut p, mut ui) = open(0);
        let poll = |p: &mut Folders, ui: &mut Ui, volume: &mut Fat32<'_, Disk<'_>>| {
            for _ in 0..40 {
                p.poll(volume, ui, &mut [0; 512]).unwrap();
            }
        };
        poll(&mut p, &mut ui, &mut volume);
        // The parent occupies one slot. Revisit 0 to promote it ahead of 1.
        let mut at = 0;
        for (i, hit) in [
            (0, false),
            (1, false),
            (0, true),
            (2, false),
            (0, true),
            (1, false),
        ] {
            p.input(&mut ui, Event::Rotate(i - at));
            at = i;
            p.input(&mut ui, Event::Select);
            let name = format!("FILE{i}.WAV");
            assert_eq!(p.title(&ui) == name, hit);
            if !hit {
                poll(&mut p, &mut ui, &mut volume);
            }
            assert_eq!(p.title(&ui), name);
            p.input(&mut ui, Event::Back);
            assert_eq!(p.title(&ui), format!("DIR{i}"));
        }
        ui = Ui::standalone();
        p.reset(
            &mut ui,
            Directory::Loaded {
                folders: 0,
                tracks: 0,
            },
        );
        p.input(&mut ui, Event::Select);
        p.input(&mut ui, Event::Select);
        poll(&mut p, &mut ui, &mut volume);
        p.input(&mut ui, Event::Select);
        assert_ne!(p.title(&ui), "FILE0.WAV");
        poll(&mut p, &mut ui, &mut volume);
        assert_eq!(p.title(&ui), "FILE0.WAV");
    }

    #[test]
    fn folder_lists_only_immediate_children_and_restores_tagged_parent() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        disk.dir_entry(2, 0, b"MUSIC      ", 50, 0);
        disk.link(50, 0x0fff_ffff);
        disk.link(51, 0x0fff_ffff);
        let size = disk.wave(BASE, 1, "Loose", "Artist", "Tagged Album", 3);
        disk.dir_entry(50, 0, b"LOOSE   WAV", BASE, size);
        disk.dir_entry(50, 1, b"REAL       ", 51, 0);
        let size = disk.wave(BASE + 1, 1, "Inside", "Artist", "Tagged Album", 5);
        disk.dir_entry(51, 0, b"INSIDE  WAV", BASE + 1, size);
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let (mut p, mut ui) = open(0);
        for rows in [
            ["MUSIC", "", ""],
            ["REAL", "LOOSE.WAV", ""],
            ["INSIDE.WAV", "", ""],
        ] {
            for _ in 0..80 {
                let before = reads.get();
                p.poll(&mut volume, &mut ui, &mut [0; 512]).unwrap();
                assert!(reads.get() - before <= 1);
            }
            assert_eq!(viewport(&p, &ui), rows);
            if rows[0] == "REAL" {
                p.input(&mut ui, Event::Previous);
            }
            if rows[0] != "INSIDE.WAV" {
                p.input(&mut ui, Event::Select);
            }
        }
        let before = reads.get();
        p.input(&mut ui, Event::Back);
        assert_eq!(viewport(&p, &ui), ["REAL", "LOOSE.WAV", ""]);
        p.input(&mut ui, Event::Select);
        assert_eq!(viewport(&p, &ui), ["INSIDE.WAV", "", ""]);
        #[cfg(feature = "player")]
        assert_eq!(p.folder_title(0), "05 Inside");
        assert_eq!(reads.get(), before);
    }

    fn viewport(player: &Folders, ui: &Ui) -> [String; 3] {
        std::array::from_fn(|row| {
            let index = ui.music_viewport_start() + row as i32;
            let mut buffer = [0; Folders::LABEL_BYTES];
            player.browser_row(index, &mut buffer).0.to_owned()
        })
    }

    #[test]
    fn deep_folder_back_and_playback_origin_restore_the_parent_window() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        let track = disk.wave(BASE, 1, "Deep", "Artist", "Artist", 1);
        let filler = disk.wave(BASE + 1, 1, "Filler", "Artist", "Artist", 1);
        let alias = |depth| format!("LEVEL{depth:03}   ");
        let first = 50;
        let depth = 30;
        disk.dir_entry(2, 0, alias(1).as_bytes().try_into().unwrap(), first, 0);
        for level in 1..=depth {
            let dir = first + level - 1;
            disk.link(dir, 0x0fff_ffff);
            disk.dir_entry(dir, 0, b".          ", dir, 0);
            disk.dir_entry(
                dir,
                1,
                b"..         ",
                if level == 1 { 0 } else { dir - 1 },
                0,
            );
            let mut index = 2;
            if level == 24 || level == depth {
                for i in 0..9 {
                    let name = format!("F{i:07}WAV");
                    disk.dir_entry(
                        dir,
                        index,
                        name.as_bytes().try_into().unwrap(),
                        BASE + 1,
                        filler,
                    );
                    index += 1;
                }
            }
            if level == depth {
                disk.dir_entry(dir, index, b"DEEP    WAV", BASE, track);
            } else {
                let name = alias(level + 1);
                disk.dir_entry(dir, index, name.as_bytes().try_into().unwrap(), dir + 1, 0);
            }
        }
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let (mut player, mut ui) = open(0);
        let mut stage = [0; 512];
        let mut settle = |player: &mut Folders, ui: &mut Ui| {
            for _ in 0..80 {
                let before = reads.get();
                player.poll(&mut volume, ui, &mut stage).unwrap();
                assert!(reads.get() - before <= 1);
                if player.page.end || player.page.next.is_some() {
                    return;
                }
            }
            panic!("folder did not load");
        };

        for level in 1..=depth {
            settle(&mut player, &mut ui);
            if level == 25 {
                player.input(&mut ui, Event::Rotate(8));
                settle(&mut player, &mut ui);
                player.input(&mut ui, Event::Previous);
            }
            assert_eq!(player.title(&ui), alias(level).trim_end());
            player.input(&mut ui, Event::Select);
        }
        settle(&mut player, &mut ui);
        player.input(&mut ui, Event::Rotate(8));
        settle(&mut player, &mut ui);
        player.input(&mut ui, Event::Next);
        assert_eq!(player.title(&ui), "DEEP.WAV");
        assert_eq!(player.input(&mut ui, Event::Select), Service::Flush);
        // SAFETY: Queue is initialized to zero by the player.
        let mut queue: menu_queue::Queue = unsafe { core::mem::zeroed() };
        queue.capture(&mut player);
        player.request.take();
        let origin = ui.music_index();
        ui.music_status(Transport::Playing);
        assert!(ui.music_now_playing());
        player.input(&mut ui, Event::Back);
        assert_eq!(queue.key(&player, origin), (BASE, track));

        for level in (1..=depth).rev() {
            let before = reads.get();
            player.input(&mut ui, Event::Back);
            if level == depth {
                assert!(player.page.end);
                assert_eq!(reads.get(), before);
            } else {
                settle(&mut player, &mut ui);
            }
            assert_eq!(player.title(&ui), alias(level).trim_end());
            let (position, _) = player.browser_position(ui.music_index());
            assert_eq!(position, if level == 25 { 9 } else { 1 });
            if level > 1 {
                assert_eq!(player.folder_name().text(), alias(level - 1).trim_end());
            }
        }
        let mut parent = opendac_board::library::Name::EMPTY;
        assert_eq!(player.browser_parent(&mut parent), "SD CARD");

        queue.restore(&mut player, &mut ui, origin);
        settle(&mut player, &mut ui);
        assert_eq!(player.title(&ui), "DEEP.WAV");
        assert_eq!(player.folder_name().text(), "LEVEL030");
        assert_eq!(player.browser_position(ui.music_index()), (10, 10));
        player.input(&mut ui, Event::Back);
        settle(&mut player, &mut ui);
        assert_eq!(player.title(&ui), "LEVEL030");
    }

    #[test]
    fn settled_child_prefetch_and_back_restore_the_parent_without_reads() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        disk.dir_entry(2, 0, b"ROOT    WAV", BASE, 44);
        disk.dir_entry(2, 1, b"CHILD      ", 777, 0);
        disk.dir_entry(777, 0, b"CHILD   WAV", BASE + 1, 44);
        disk.dir_entry(777, 1, b"SECOND  WAV", BASE + 2, 44);
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let (mut p, mut ui) = open(0);
        settle(&mut p, &mut ui, &mut volume, &reads);
        p.input(&mut ui, Event::Previous);
        assert_eq!(p.title(&ui), "CHILD");

        p.note_input_time(1, Event::Rotate(1));
        p.input(&mut ui, Event::Rotate(1));
        p.note_input_time(50_000, Event::Rotate(-1));
        p.input(&mut ui, Event::Rotate(-1));
        let before = reads.get();
        p.set_poll_time(149_999);
        assert!(!p.poll(&mut volume, &mut ui, &mut [0; 512]).unwrap());
        assert_eq!(reads.get(), before);

        p.set_poll_time(150_000);
        assert!(!p.poll(&mut volume, &mut ui, &mut [0; 512]).unwrap());
        assert_eq!(reads.get(), before + 1);
        assert_eq!(p.title(&ui), "CHILD");
        p.input(&mut ui, Event::Select);
        assert_eq!(p.title(&ui), "CHILD.WAV");

        // Back before the remainder of the child is read.
        p.input(&mut ui, Event::Back);
        assert_eq!(p.title(&ui), "CHILD");
        assert_eq!(p.folder_title(1), "ROOT.WAV");
        assert_eq!(p.entry(1).unwrap().first_cluster(), BASE);
        assert_eq!(reads.get(), before + 1);
    }

    #[test]
    fn settled_next_page_prefetch_preserves_order_and_selection() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        populate(&mut disk, 10, false);
        disk.dir_entry(2, 9, b"LATE       ", 777, 0);
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let (mut p, mut ui) = open(0);
        settle(&mut p, &mut ui, &mut volume, &reads);
        p.note_input_time(1, Event::Rotate(7));
        p.input(&mut ui, Event::Rotate(7));
        p.set_poll_time(100_001);
        let before = reads.get();
        assert!(!p.poll(&mut volume, &mut ui, &mut [0; 512]).unwrap());
        assert!(reads.get() - before <= 1);
        p.input(&mut ui, Event::Next);
        assert_eq!(p.folder_title(0), "LATE");
        assert_eq!(p.title(&ui), "F0000008.WAV");
    }

    #[test]
    fn back_cancels_catalog_window_and_discards_edge_rows() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        populate(&mut disk, 70, false);
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let (mut p, mut ui) = open(1);
        settle(&mut p, &mut ui, &mut volume, &reads);
        p.input(&mut ui, Event::Rotate(40));
        assert_eq!(p.title(&ui), "Loading");
        p.input(&mut ui, Event::Back);
        assert!(!p.visible);
        let mut label = [0; Folders::LABEL_BYTES];
        assert_eq!(p.browser_row(-1, &mut label).0, "");
        p.input(&mut ui, Event::Select);
        settle(&mut p, &mut ui, &mut volume, &reads);
        assert_eq!(p.title(&ui), "T0000");
    }

    #[test]
    fn folder_viewport_keeps_neighbors_across_a_short_final_page() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        populate(&mut disk, 10, false);
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let (mut player, mut ui) = open(0);
        for _ in 0..200 {
            player.poll(&mut volume, &mut ui, &mut [0; 512]).unwrap();
        }
        let label = |i| format!("F{i:07}.WAV");
        player.input(&mut ui, Event::Rotate(7));
        assert_eq!(viewport(&player, &ui), [label(5), label(6), label(7)]);
        assert_eq!(player.browser_position(ui.music_index()), (8, 0));
        player.input(&mut ui, Event::Next);
        assert_eq!(
            viewport(&player, &ui),
            [label(6), label(7), "F0000008.WAV".to_string()]
        );
        for _ in 0..200 {
            player.poll(&mut volume, &mut ui, &mut [0; 512]).unwrap();
        }
        player.input(&mut ui, Event::Next);
        assert_eq!(player.browser_position(ui.music_index()), (10, 10));
        player.input(&mut ui, Event::Previous);
        player.input(&mut ui, Event::Previous);
        for _ in 0..200 {
            player.poll(&mut volume, &mut ui, &mut [0; 512]).unwrap();
        }
        assert_eq!(viewport(&player, &ui), [label(7), label(8), label(9)]);
        player.input(&mut ui, Event::Previous);
        assert_eq!(viewport(&player, &ui), [label(6), label(7), label(8)]);
    }

    #[test]
    fn catalog_viewport_keeps_neighbors_across_variable_windows() {
        for (count, long) in [(33, false), (35, true)] {
            let (reads, removed) = (Cell::new(0), Cell::new(false));
            let mut disk = Disk::new(&reads, &removed);
            populate(&mut disk, count, long);
            let mut volume = Fat32::mount(&mut disk).unwrap();
            let (mut player, mut ui) = open(1);
            settle(&mut player, &mut ui, &mut volume, &reads);
            let boundary = player.progress().tracks;
            assert!(boundary < count);
            player.input(&mut ui, Event::Rotate(boundary as i32 - 1));
            player.input(&mut ui, Event::Next);
            settle(&mut player, &mut ui, &mut volume, &reads);
            for (row, id) in viewport(&player, &ui).iter().zip(boundary - 2..=boundary) {
                assert!(row.starts_with(&format!("01 T{id:04}")), "{row}");
            }
            player.input(&mut ui, Event::Previous);
            settle(&mut player, &mut ui, &mut volume, &reads);
            let rows = viewport(&player, &ui);
            assert!(rows[0].starts_with(&format!("01 T{:04}", boundary - 1)));
            assert!(rows[1].starts_with(&format!("01 T{boundary:04}")));
            if boundary + 1 == count {
                assert!(rows[2].is_empty());
            }
        }
    }

    #[test]
    fn thousands_of_distinct_files_and_groups_survive_record_and_text_boundaries() {
        verify_large_card(open);
    }

    fn verify_large_card(open: fn(i32) -> (Folders, Ui)) {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        for (count, long) in [(2049, false), (805, true)] {
            let mut disk = Disk::new(&reads, &removed);
            populate(&mut disk, count, long);
            let mut volume = Fat32::mount(&mut disk).unwrap();
            for view in 1..=3 {
                let (mut p, mut ui) = open(view);
                settle(&mut p, &mut ui, &mut volume, &reads);
                assert_eq!(p.progress().tracks == 32, !long || view != 1);
                for i in 0..count {
                    if i != 0 {
                        p.input(&mut ui, Event::Rotate(1));
                        if p.title(&ui) == "Loading" {
                            settle(&mut p, &mut ui, &mut volume, &reads);
                        }
                    }
                    match view {
                        1 => assert_eq!(
                            p.entry(ui.music_index()).unwrap().first_cluster(),
                            BASE + i as u32
                        ),
                        2 => assert_eq!(p.title(&ui), format!("A{i:04}")),
                        _ => assert_eq!(p.title(&ui), format!("Album {i:04}")),
                    }
                }
                assert_eq!(
                    (
                        p.progress().tracks,
                        p.progress().skipped,
                        p.progress().complete
                    ),
                    (count, 0, true)
                );
                p.input(&mut ui, Event::Rotate(-1));
                if p.title(&ui) == "Loading" {
                    settle(&mut p, &mut ui, &mut volume, &reads);
                }
                if view == 2 {
                    p.input(&mut ui, Event::Select);
                    settle(&mut p, &mut ui, &mut volume, &reads);
                }
                if view != 1 {
                    p.input(&mut ui, Event::Select);
                    settle(&mut p, &mut ui, &mut volume, &reads);
                }
                assert_eq!(
                    p.entry(ui.music_index()).unwrap().first_cluster(),
                    BASE + count as u32 - 2
                );
            }
        }
    }

    #[test]
    fn folder_continues_across_cursor_preemption_and_rapid_detents_both_ways() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        populate(&mut disk, 805, false);
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let (mut p, mut ui) = open(0);
        for (movement, expected) in [
            (0, 0),
            (7, 7),
            (1, 8),
            (-1, 7),
            (783, 790),
            (22, 804),
            (-800, 4),
        ] {
            p.input(&mut ui, Event::Rotate(movement));
            let start = reads.get();
            for _ in 0..3000 {
                let before = reads.get();
                p.poll(&mut volume, &mut ui, &mut [0; 512]).unwrap();
                assert!(reads.get() - before <= 1);
            }
            assert!(reads.get() - start < 1000);
            assert_eq!(
                p.entry(ui.music_index()).unwrap().first_cluster(),
                BASE + expected
            );
        }
    }

    #[test]
    fn duplicate_title_hints_follow_the_catalog_window_and_queue_restore() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        populate(&mut disk, 34, false);
        // Replace tags on two tracks in the first window and one in the
        // second. The hint must expire when these peers leave the window.
        let duplicate = "A long shared title that cannot fit on the OLED";
        for i in [0, 1, 2, 32] {
            let first = BASE + i as u32;
            let size = disk.wave(first, 1, duplicate, "Solo", "Artist", 1);
            let alias = match i {
                0 => b"A&B!    WAV",
                2 => b"!!!!    WAV",
                32 => b"F0000032WAV",
                _ => b"F0000001WAV",
            };
            disk.dir_entry(2, i, alias, first, size);
        }

        let mut volume = Fat32::mount(&mut disk).unwrap();
        let (mut p, mut ui) = open(1);
        let mut buffer = [0; Folders::LABEL_BYTES];
        settle(&mut p, &mut ui, &mut volume, &reads);
        assert_eq!(p.display_row(0, &mut buffer), format!("01 A&B {duplicate}"));
        assert_eq!(
            p.display_row(1, &mut buffer),
            format!("01 F0000001 {duplicate}")
        );
        assert_eq!(p.display_row(2, &mut buffer), format!("01 #03 {duplicate}"));
        assert_eq!(p.display_row(3, &mut buffer), "01 T0003");

        p.input(&mut ui, Event::Rotate(1));
        assert_eq!(p.input(&mut ui, Event::Select), Service::Flush);
        // SAFETY: Queue's all-zero state is its documented initialization.
        let mut q: menu_queue::Queue = unsafe { core::mem::zeroed() };
        q.capture(&mut p);
        p.request.take();
        p.input(&mut ui, Event::Select);
        p.input(&mut ui, Event::Rotate(31));
        settle(&mut p, &mut ui, &mut volume, &reads);
        assert_eq!(p.display_row(0, &mut buffer), format!("01 {duplicate}"));
        assert_eq!(p.entry(0).unwrap().first_cluster(), BASE + 32);
        assert_eq!(q.key(&p, 1).0, BASE + 1);

        q.restore(&mut p, &mut ui, 1);
        settle(&mut p, &mut ui, &mut volume, &reads);
        assert_eq!(ui.music_index(), 1);
        assert_eq!(
            p.display_row(ui.music_index(), &mut buffer),
            format!("01 F0000001 {duplicate}")
        );
        assert_eq!(p.entry(ui.music_index()).unwrap().first_cluster(), BASE + 1);
    }

    #[test]
    fn menu_queue_keeps_keys_titles_and_restore_position_while_catalog_moves() {
        let (reads, removed) = (Cell::new(0), Cell::new(false));
        let mut disk = Disk::new(&reads, &removed);
        populate(&mut disk, 100, false);
        let mut volume = Fat32::mount(&mut disk).unwrap();
        let (mut p, mut ui) = open(1);
        settle(&mut p, &mut ui, &mut volume, &reads);
        p.input(&mut ui, Event::Rotate(35));
        settle(&mut p, &mut ui, &mut volume, &reads);
        assert_eq!(p.title(&ui), "T0035");
        assert_eq!(p.input(&mut ui, Event::Select), Service::Flush);
        // SAFETY: same all-zero initialization as menu/media.rs.
        let mut q: menu_queue::Queue = unsafe { core::mem::zeroed() };
        q.capture(&mut p);
        assert_eq!(q.secondary(&p, 3), "Solo");
        p.request.take();
        p.input(&mut ui, Event::Select);
        let mut calls = 0;
        p.input_serviced(&mut ui, Event::Rotate(64), &mut || calls += 1);
        let pinned = calls;
        assert!(pinned >= 32);
        #[cfg(feature = "audio-engine-output-irq")]
        {
            // The fake disk uses a unit error for a sector that is pending.
            // A deferral must leave the catalog cursor and playback queue usable.
            let before = p.progress();
            removed.set(true);
            assert_eq!(
                p.poll_browse_with(
                    &mut volume,
                    &mut ui,
                    &mut [0; 512],
                    &mut || calls += 1,
                    |error| matches!(error, opendac_board::fat::Error::Device(())),
                ),
                Err(opendac_board::fat::Error::Device(()))
            );
            removed.set(false);
            assert_eq!(p.progress(), before);
            assert_eq!(ui.music_playing_index(), Some(3));
        }
        for _ in 0..1000 {
            let before = reads.get();
            p.poll_browse(&mut volume, &mut ui, &mut [0; 512], &mut || calls += 1);
            assert!(reads.get() - before <= 1);
            if p.progress().complete {
                break;
            }
        }
        assert_eq!(q.secondary(&p, 3), "Solo");
        assert!(calls > pinned + 100);
        assert_eq!(p.title(&ui), "T0099");
        for i in 0..32 {
            assert_eq!(q.key(&p, i).0, BASE + 32 + i as u32);
            assert_eq!(
                q.caption(&p, i, &mut [0; 261]),
                format!("01 T{:04}", 32 + i)
            );
        }
        p.input(&mut ui, Event::Play);
        p.input(&mut ui, Event::Next);
        assert_eq!(ui.music_playing_index(), Some(4));
        p.input(&mut ui, Event::Back);
        q.restore(&mut p, &mut ui, 4);
        settle(&mut p, &mut ui, &mut volume, &reads);
        assert_eq!(p.title(&ui), "T0036");
    }
}

#[test]
fn remount_reopens_folder_source_without_reusing_a_reordered_track_slot() {
    use opendac::ui::MusicCommand;
    use opendac_board::library::Folders;

    let (reads, removed) = (Cell::new(0), Cell::new(false));
    let mut disk = Disk::new(&reads, &removed);
    let mounted = Directory::Loaded {
        folders: 0,
        tracks: 0,
    };
    let mut player = Folders::EMPTY;
    let mut ui = Ui::nano();
    ui.enable_music();
    ui.input(Event::Select);
    player.reset(&mut ui, mounted);
    player.input(&mut ui, Event::Select);
    // The legacy source picker can sit between Folders and the SD root.
    if !player.visible {
        player.input(&mut ui, Event::Select);
    }
    disk.dir_entry(2, 0, b"ONE     WAV", FIRST_WAVE, 44);
    disk.dir_entry(2, 1, b"TWO     WAV", FIRST_WAVE + 1, 44);
    let mut volume = Fat32::mount(&mut disk).unwrap();
    let mut stage = [0; 512];
    for _ in 0..8 {
        player.poll(&mut volume, &mut ui, &mut stage).unwrap();
    }
    player.input(&mut ui, Event::Rotate(1));
    assert_eq!(
        player.entry(ui.music_index()).unwrap().first_cluster(),
        FIRST_WAVE + 1
    );
    assert_eq!(player.input(&mut ui, Event::Select), Service::Flush);
    assert_eq!(player.request, Some(MusicCommand::Start(1)));

    player.reset(&mut ui, Directory::Missing);
    assert_eq!(player.request, None);
    assert_eq!(ui.transport(), None);
    assert_eq!(ui.music_playing_index(), None);
    assert_eq!(player.input(&mut ui, Event::Play), Service::Idle);
    assert_eq!(player.input(&mut ui, Event::Select), Service::Remount);
    player.reset(&mut ui, Directory::Reading);
    assert_eq!(player.input(&mut ui, Event::Select), Service::Idle);
    player.reset(&mut ui, mounted);

    disk.dir_entry(2, 0, b"TWO     WAV", FIRST_WAVE + 1, 44);
    disk.dir_entry(2, 1, b"ONE     WAV", FIRST_WAVE, 44);
    let mut volume = Fat32::mount(&mut disk).unwrap();
    for _ in 0..8 {
        player.poll(&mut volume, &mut ui, &mut stage).unwrap();
    }
    assert_eq!(player.request, None);
    assert_eq!(ui.music_playing_index(), None);
    assert_eq!(ui.music_index(), 0);
    assert_eq!(player.entry(0).unwrap().first_cluster(), FIRST_WAVE + 1);
    assert_eq!(player.entry(1).unwrap().first_cluster(), FIRST_WAVE);
    assert_eq!(player.input(&mut ui, Event::Select), Service::Flush);
    assert_eq!(player.request, Some(MusicCommand::Start(0)));
}

#[cfg(feature = "player")]
#[test]
fn production_catalog_reads_late_flac_tags_cooperatively() {
    use opendac_board::library::Folders;

    fn block(file: &mut Vec<u8>, kind: u8, payload: &[u8]) {
        file.push(kind);
        file.extend_from_slice(&(payload.len() as u32).to_be_bytes()[1..]);
        file.extend_from_slice(payload);
    }

    let mut file = include_bytes!("fixtures/cd_audio.flac")[..42].to_vec();
    file[4] = 0;
    block(&mut file, 3, &[0; 463]);
    block(&mut file, 6, &[0; 1533]);
    assert_eq!(file.len(), 2046);
    let fields: &[&[u8]] = &[
        &[b'X'; 487],
        "title=Élan".as_bytes(),
        b"ARTIST=Solo",
        b"ALBUMARTIST=Ensemble",
        b"ALBUM=Late Album",
        b"TRACKNUMBER=2/3",
        b"DISCNUMBER=1/1",
    ];
    let mut comments = 0u32.to_le_bytes().to_vec();
    comments.extend_from_slice(&(fields.len() as u32).to_le_bytes());
    for field in fields {
        comments.extend_from_slice(&(field.len() as u32).to_le_bytes());
        comments.extend_from_slice(field);
    }
    block(&mut file, 4, &comments);
    block(&mut file, 0x81, &[0; 512]);
    file.push(0xff);

    let (reads, removed) = (Cell::new(0), Cell::new(false));
    let mut disk = Disk::new(&reads, &removed);
    disk.dir_entry(2, 0, b"LATE    FLA", FIRST_WAVE, file.len() as u32);
    let sectors = file.len().div_ceil(512);
    for (i, bytes) in file.chunks(512).enumerate() {
        let cluster = file_cluster(FIRST_WAVE, i);
        disk.link(
            cluster,
            if i + 1 == sectors {
                0x0fff_ffff
            } else {
                file_cluster(FIRST_WAVE, i + 1)
            },
        );
        disk.sector(data(cluster))[..bytes.len()].copy_from_slice(bytes);
    }
    // Picture payload between the split picture and comment headers.
    disk.fault = Some(data(file_cluster(FIRST_WAVE, 2)));
    let mut volume = Fat32::mount(&mut disk).unwrap();
    let mut player = Folders::EMPTY;
    let mut ui = Ui::standalone();
    player.reset(
        &mut ui,
        Directory::Loaded {
            folders: 0,
            tracks: 0,
        },
    );
    let mut stage = [0; 512];
    for _ in 0..100 {
        stage.fill(0x55);
        let before = reads.get();
        player.poll(&mut volume, &mut ui, &mut stage).unwrap();
        assert!(reads.get() - before <= 1);
        if player.progress().complete {
            break;
        }
    }
    assert!(player.progress().complete);
    assert_eq!(player.progress().tracks, 1);
    assert_eq!(player.progress().skipped, 0);
    player.input(&mut ui, Event::Rotate(2));
    player.input(&mut ui, Event::Select);
    assert_eq!(player.title(&ui), "Ensemble");
    player.input(&mut ui, Event::Select);
    assert_eq!(player.title(&ui), "Late Album");
    player.input(&mut ui, Event::Select);
    assert_eq!(player.title(&ui), "Élan");
}

#[cfg(feature = "player")]
#[test]
fn production_catalog_reads_late_id3_tags_cooperatively() {
    use opendac_board::library::Folders;

    fn frame(file: &mut Vec<u8>, id: &[u8; 4], payload: &[u8]) {
        file.extend_from_slice(id);
        file.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        file.extend_from_slice(&[0, 0]);
        file.extend_from_slice(payload);
    }

    let mut file = b"ID3\x03\x00\x00\x00\x00\x00\x00".to_vec();
    frame(&mut file, b"APIC", &[0; 1513]);
    assert_eq!(file.len(), 1533);
    frame(&mut file, b"TPE2", b"\x00Caf\xe9");
    frame(&mut file, b"APIC", &[0; 474]);
    assert_eq!(file.len(), 2032);
    let mut title = vec![1, 0xff, 0xfe];
    title.extend("🎵 Élan".encode_utf16().flat_map(u16::to_le_bytes));
    frame(&mut file, b"TIT2", &title);
    frame(&mut file, b"TALB", b"\x02\x6f\x22\x5b\x57");
    frame(&mut file, b"TPE1", b"\x03Solo");
    frame(&mut file, b"TRCK", b"\x002/3");
    let size = file.len() - 10;
    file[8] = (size >> 7) as u8;
    file[9] = (size & 127) as u8;
    file.extend_from_slice(&[0xff, 0xfb, 0x90, 0x64]);

    let (reads, removed) = (Cell::new(0), Cell::new(false));
    let mut disk = Disk::new(&reads, &removed);
    disk.dir_entry(2, 0, b"LATE    MP3", FIRST_WAVE, file.len() as u32);
    let sectors = file.len().div_ceil(512);
    for (i, bytes) in file.chunks(512).enumerate() {
        let cluster = file_cluster(FIRST_WAVE, i);
        disk.link(
            cluster,
            if i + 1 == sectors {
                0x0fff_ffff
            } else {
                file_cluster(FIRST_WAVE, i + 1)
            },
        );
        disk.sector(data(cluster))[..bytes.len()].copy_from_slice(bytes);
    }
    // This sector lies entirely inside the first artwork payload.
    disk.fault = Some(data(file_cluster(FIRST_WAVE, 1)));
    let mut volume = Fat32::mount(&mut disk).unwrap();
    let mut player = Folders::EMPTY;
    let mut ui = Ui::standalone();
    player.reset(
        &mut ui,
        Directory::Loaded {
            folders: 0,
            tracks: 0,
        },
    );
    let mut stage = [0; 512];
    for _ in 0..100 {
        stage.fill(0x55);
        let before = reads.get();
        player.poll(&mut volume, &mut ui, &mut stage).unwrap();
        assert!(reads.get() - before <= 1);
        if player.progress().complete {
            break;
        }
    }
    assert!(player.progress().complete);
    assert_eq!(player.progress().tracks, 1);
    assert_eq!(player.progress().skipped, 0);
    player.input(&mut ui, Event::Rotate(2));
    player.input(&mut ui, Event::Select);
    assert_eq!(player.title(&ui), "Café");
    player.input(&mut ui, Event::Select);
    assert_eq!(player.title(&ui), "漢字");
    player.input(&mut ui, Event::Select);
    assert_eq!(player.title(&ui), "🎵 Élan");
}
