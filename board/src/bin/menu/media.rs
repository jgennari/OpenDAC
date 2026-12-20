//! Read-only SD handoff state for Live. Available even if the mount fails.
use echolab::live::Report;
use echolab_board::registers::{GPIO_EXT_PORT_OFFSET, GPIO0_BASE};

pub fn status(request: &Report) -> Report {
    const CRU: u32 = 0x4018_0000;
    const GRF: u32 = 0x5001_0000;
    let mut reply = *request;
    reply[1] = 0x91;
    reply[4..8].copy_from_slice(b"SD01");
    // SAFETY: fixed aligned GPIO input/direction, pin mux and clock registers.
    // Never touch the SD peripheral when its bus clock might be gated.
    for (out, address) in reply[8..].chunks_exact_mut(4).zip([
        GPIO0_BASE + GPIO_EXT_PORT_OFFSET,
        GPIO0_BASE + 4,
        GRF + 4,
        GRF + 0x20,
        GRF + 0x24,
        CRU + 0x30,
        CRU + 0x84,
        CRU + 0x98,
        CRU + 0xc4,
    ]) {
        let value = unsafe { (address as *const u32).read_volatile() };
        out.copy_from_slice(&value.to_le_bytes());
    }
    let mut p = 0x0300_3000usize;
    // SAFETY: Reset paints this dedicated stack before entering Rust.
    while p < 0x0300_4000 && unsafe { (p as *const u32).read_volatile() } == 0xa5a5_a5a5 {
        p += 4;
    }
    reply[60..].copy_from_slice(&((0x0300_4000 - p) as u32).to_le_bytes());
    reply
}

use echolab::ui::{Directory, Event, Transport, Ui};
use echolab_board::{
    fat::{self, BlockDevice, OwnedFat32},
    library::{Folders, Service},
    sd::{self, Controller, OwnedCard, Registers},
};

use super::{
    pcm::{CAP, Pcm, Shared},
    queue::Queue,
};
use core::cell::RefCell;
use echolab::ui::MusicCommand;
use echolab_board::{
    fat::{Entry, FileCursor, FileStep},
    wav::{Header, PcmRange},
};
struct Bus {
    pcm: Shared,
    polls: u8,
    command: u32,
    last: u32,
    ticks: u32,
    us: u32,
    #[cfg(feature = "live-flac")]
    last_pump: u32,
}
impl Registers for Bus {
    fn read32(&mut self, address: u32) -> u32 {
        // SAFETY: private adapter used exclusively by Controller with fixed register addresses.
        unsafe { (address as *const u32).read_volatile() }
    }
    fn write32(&mut self, address: u32, value: u32) {
        if address == 0x6002_002c {
            self.command = value;
        }
        // SAFETY: sole foreground owner, same whitelist as read32.
        unsafe { (address as *mut u32).write_volatile(value) }
    }
    fn now_us(&mut self) -> u32 {
        self.polls = self.polls.wrapping_add(1);
        #[cfg(feature = "live-flac")]
        let value = self.read32(0xe000_e018);
        #[cfg(feature = "live-flac")]
        {
            // Check the audio deadline on every SD poll, sharing the
            // SysTick read with the controller timeout clock.
            let due = (self.last_pump.wrapping_sub(value) & 0xffffff) >= 24 * 48;
            if due || self.polls & 3 == 0 {
                let mut pcm = self.pcm.borrow_mut();
                if due || pcm.capacity() == CAP {
                    pcm.pump();
                    self.last_pump = value;
                }
                if self.polls & 15 == 0 {
                    pcm.usb.progress();
                }
            }
        }
        #[cfg(not(feature = "live-flac"))]
        if self.polls & 3 == 0 {
            let mut pcm = self.pcm.borrow_mut();
            pcm.pump();
            if self.polls & 15 == 0 {
                pcm.usb.progress();
            }
        }
        #[cfg(not(feature = "live-flac"))]
        let value = self.read32(0xe000_e018);
        self.ticks += self.last.wrapping_sub(value) & 0xffffff;
        self.last = value;
        self.us = self.us.wrapping_add(self.ticks / 48);
        self.ticks %= 48;
        self.us
    }
}
type Device = OwnedCard<Controller<Bus>>;
struct Disk {
    card: Device,
    sector_zero: u32,
    worst: u32,
    reads: u32,
}
fn ticks() -> u32 {
    // SAFETY: menu's free-running 24-bit SysTick current value.
    unsafe { (0xe000_e018 as *const u32).read_volatile() }
}
impl BlockDevice for Disk {
    type Error = sd::Error;
    fn sectors(&self) -> u64 {
        self.card.sectors()
    }
    fn check_media(&mut self) -> Result<(), sd::Error> {
        self.card.check_media()
    }
    fn read_sector(&mut self, lba: u64, out: &mut [u8; 512]) -> Result<(), sd::Error> {
        let start = ticks();
        self.card.read_sector(lba, out)?;
        self.worst = self
            .worst
            .max((start.wrapping_sub(ticks()) & 0xffffff) / 48);
        if lba == 0 {
            self.sector_zero = out.iter().fold(0x811c9dc5u32, |v, &b| {
                (v ^ u32::from(b)).wrapping_mul(16777619)
            });
        }
        self.reads = self.reads.saturating_add(1);
        Ok(())
    }
}
type Volume = OwnedFat32<Disk>;

struct Track {
    file: FileCursor,
    header: Header,
    range: Option<PcmRange>,
    offset: u64,
    #[cfg(feature = "live-flac")]
    format_checked: bool,
    #[cfg(feature = "live-flac")]
    flac: Option<echolab_board::flac::Decoder>,
    #[cfg(feature = "live-flac")]
    flac_ready: bool,
    #[cfg(feature = "live-player")]
    flac_started: Option<u32>,
    #[cfg(feature = "live-player")]
    mp3: Option<echolab_board::mp3::Decoder>,
}
struct Media {
    #[cfg(feature = "live-flac")]
    arena: FlacArena,
    track: Option<Track>,
    queue: Queue,
    stage: [u8; 512],
    pcm: Shared,
    volume: Option<Volume>,
    player: Folders,
}
const _: () = assert!(
    size_of::<Media>() + size_of::<RefCell<Pcm>>() + 32 <= 16384 - CAP && align_of::<Media>() <= 32
);
#[derive(Default)]
pub struct Slot {
    media: Option<&'static mut Media>,
    due: Option<u64>,
    pub metrics: [u32; 4],
    pub stats: [u32; 8],
    pub recovery: [u8; 11],
    pub running: bool,
    restore_after_stop: Option<usize>,
    pub start_at: u64,
}
impl Slot {
    #[cfg(feature = "live-player")]
    pub fn pcm_reserve(&self, out: &mut [u8]) {
        if let Some(m) = &self.media {
            let p = m.pcm.borrow();
            out[..2].copy_from_slice(&((p.len / 4) as u16).to_le_bytes());
            let minimum = if p.min_reserve == u16::MAX {
                0
            } else {
                p.min_reserve
            };
            out[2..4].copy_from_slice(&minimum.to_le_bytes());
            out[4..8].copy_from_slice(&p.flac_decode_us.to_le_bytes());
            let sd = m.volume.as_ref().map_or(0, |v| v.device().worst);
            out[8..12].copy_from_slice(&sd.to_le_bytes());
        }
    }

    /// Live reads the last published state without advancing the filesystem.
    pub fn index_progress(&self) -> [u32; 5] {
        let Some(m) = self.media.as_ref().filter(|m| m.volume.is_some()) else {
            return [0; 5];
        };
        let p = m.player.progress();
        [
            p.tracks as u32,
            p.folders,
            u32::from(p.complete),
            u32::from(p.full),
            p.skipped,
        ]
    }

    pub fn title(&self, ui: &Ui) -> &str {
        #[cfg(feature = "live-player")]
        if self.stats[3] == 3 && ui.music_now_playing() && ui.transport() == Some(Transport::Failed)
        {
            return "DECODE TOO SLOW";
        }
        self.media.as_ref().map_or("", |m| {
            if ui.music_now_playing()
                && let Some(i) = ui.music_playing_index()
            {
                m.queue.title(&m.player, i)
            } else {
                m.player.title(ui)
            }
        })
    }
    pub fn input(&mut self, ui: &mut Ui, event: Event, now: u64) -> bool {
        if ui.music_open()
            && let Some(m) = self.media.as_mut()
        {
            let playing = ui.music_playing_index();
            let was_now_playing = ui.music_now_playing();
            if event == Event::Select && !was_now_playing {
                let i = ui.music_index();
                let same = playing.zip(m.player.entry(i)).is_some_and(|(p, entry)| {
                    m.queue.key(&m.player, p) == (entry.first_cluster(), entry.size)
                });
                ui.set_music_active_index(same.then_some(i));
            }
            // A single catalog rebuild can compare 496 pairs of labels.
            // Keep feeding TX inside the sort, including on nested Back.
            match m.player.input_serviced(ui, event, &mut || {
                m.pcm.borrow_mut().pump();
            }) {
                Service::Remount => self.due = Some(now + 20000),
                Service::Flush => {
                    if matches!(m.player.request, Some(MusicCommand::Start(_))) {
                        if ui.music_start_from_browser() {
                            m.queue.capture(&mut m.player);
                        }
                        self.start_at = now + 20000;
                    } else if ui.music_playing_index().is_none()
                        && let Some(i) = playing
                    {
                        // Restoring Files can sort the entire index. While TX
                        // is live, even a full FIFO buys only 16 stereo frames.
                        if self.running {
                            self.restore_after_stop = Some(i);
                        } else {
                            m.queue.restore(&mut m.player, ui, i);
                        }
                    }
                }
                Service::Idle => {}
            }
            return true;
        }
        false
    }
    pub fn opened(&mut self, now: u64) {
        if self.media.as_ref().is_none_or(|m| m.volume.is_none()) {
            self.due = Some(now + 20000);
        }
    }
    #[inline(never)]
    pub fn close(&mut self, ui: &mut Ui, status: Directory) {
        self.due = None;
        if let Some(m) = self.media.as_mut() {
            if let Some(v) = m.volume.take() {
                v.into_device().card.into_host().power_off();
            }
            m.track = None;
            m.player.reset(ui, status);
        }
    }
    #[inline(never)]
    fn mount(&mut self, ui: &mut Ui) -> Result<(), sd::Error> {
        self.close(ui, Directory::Missing);
        self.metrics = [1, 0, 0, 0];
        let m = self.media.get_or_insert_with(|| {
            unsafe extern "C" {
                static mut __scratch: [u32; 4096];
            }
            // SAFETY: initialized once after RX64 proof. This profile never uses the DMA pool.
            let ptr = (&raw mut __scratch).cast::<Media>();
            unsafe {
                // Scratch is split into Media, the FIFO state and the final 8 KiB ring.
                let base = (&raw mut __scratch).cast::<u8>();
                let ring = base.add(16384 - CAP).cast::<[u8; CAP]>();
                let state = base
                    .add(16384 - CAP - size_of::<RefCell<Pcm>>())
                    .cast::<RefCell<Pcm>>();
                state.write(RefCell::new(Pcm::new(&mut *ring)));
                (&raw mut (*ptr).pcm).write(&*state);
                (&raw mut (*ptr).track).write(None);
                // Queue holds only integers and a false/true flag.
                (&raw mut (*ptr).queue).write_bytes(0, 1);
                (&raw mut (*ptr).stage).write_bytes(0, 1);
                (&raw mut (*ptr).volume).write(None);
                // Field writes avoid a 4 KiB stack temporary or a 4 KiB RX literal.
                use echolab_board::library::{
                    DirectoryOwner, FolderPlace, MAX_DEPTH, Name, PAGE_ENTRIES,
                };
                // Keep the initialization checklist exhaustive when storage evolves.
                use echolab_board::library::{DirectoryWork, Folder, FolderPath};
                macro_rules! fields {
                    ($name:ident,$($field:ident),+)=>{let _=|$name{$($field:_),+}:$name|{};};
                }
                #[cfg(not(feature = "live-flac"))]
                fields!(Media, track, queue, stage, pcm, volume, player);
                #[cfg(feature = "live-flac")]
                {
                    fields!(Media, arena, track, queue, stage, pcm, volume, player);
                    (&raw mut (*ptr).arena).write(FlacArena::EMPTY);
                }
                fields!(
                    Folders,
                    origin,
                    origin_depth,
                    catalog_origin,
                    restore_first,
                    page,
                    work,
                    visible,
                    request,
                    metadata,
                    scan,
                    index
                );
                fields!(
                    Folder,
                    path,
                    entries,
                    aliases,
                    skip,
                    len,
                    folders,
                    next,
                    end,
                    depth_limit,
                    status
                );
                fields!(FolderPath, place, parents, depth);
                fields!(DirectoryWork, owner, cursor);
                let player = &raw mut (*ptr).player;
                let page = &raw mut (*player).page;
                (&raw mut (*page).path.place).write(FolderPlace::ROOT);
                (&raw mut (*page).path.depth).write(0);
                for i in 0..MAX_DEPTH {
                    (&raw mut (*page).path.parents[i]).write(FolderPlace::ROOT);
                }
                for i in 0..PAGE_ENTRIES {
                    (&raw mut (*page).entries[i]).write(None);
                }
                (&raw mut (*page).aliases).write([Name::EMPTY; PAGE_ENTRIES]);
                (&raw mut (*page).skip).write(0);
                (&raw mut (*page).len).write(0);
                (&raw mut (*page).folders).write(0);
                (&raw mut (*page).next).write(None);
                (&raw mut (*page).end).write(false);
                (&raw mut (*page).depth_limit).write(false);
                (&raw mut (*page).status).write(Directory::Missing);
                (&raw mut (*player).work.owner).write(DirectoryOwner::Idle);
                (&raw mut (*player).work.cursor).write(None);
                // Folder breadcrumbs contain only integers.
                (&raw mut (*player).origin).write_bytes(0, 1);
                (&raw mut (*player).origin_depth).write(0);
                (&raw mut (*player).catalog_origin).write(None);
                (&raw mut (*player).restore_first).write(0);
                (&raw mut (*player).visible).write(false);
                (&raw mut (*player).request).write(None);
                (&raw mut (*player).metadata).write(false);
                (&raw mut (*player).scan).write(echolab_board::library::CatalogScan::EMPTY);
                (&raw mut (*player).index).write(echolab_board::library::Compact::EMPTY);
                &mut *ptr
            }
        });
        // HW 1.0.0 hands off GPIO0.11 as a GPIO input, high when empty.
        if !inserted() {
            return Err(sd::Error::Removed);
        }
        let mut host = Controller::new(Bus {
            pcm: m.pcm,
            polls: 0,
            command: 0,
            last: 0,
            ticks: 0,
            us: 0,
            #[cfg(feature = "live-flac")]
            last_pump: 0,
        });
        host.prepare()
            .inspect_err(|_| self.metrics[3] = host.registers().command)?;
        self.metrics[0] = 2;
        let card = OwnedCard::init_owned(host, sd::NATIVE_LIMITS).map_err(|(e, h)| {
            self.metrics[3] = h.registers().command;
            e
        })?;
        self.metrics[0] = 3;
        self.metrics[1] = card.sectors() as u32;
        Volume::mount_into(
            Disk {
                card,
                sector_zero: 0,
                worst: 0,
                reads: 0,
            },
            &mut m.volume,
        )
        .map_err(|(e, d)| {
            self.metrics[3] = d.sector_zero;
            d.card.into_host().power_off();
            if let fat::Error::Device(e) = e {
                e
            } else {
                sd::Error::Invalidated
            }
        })?;
        self.metrics[0] = 4;
        self.metrics[3] = m.volume.as_ref().unwrap().device().sector_zero;
        m.player.reset(
            ui,
            Directory::Loaded {
                folders: 0,
                tracks: 0,
            },
        );

        Ok(())
    }
    #[inline(never)]
    pub fn poll(&mut self, ui: &mut Ui, now: u64, audio_ready: bool) -> bool {
        if self.due.is_some_and(|t| now >= t) {
            self.due = None;
            if ui.music_open()
                && let Err(e) = self.mount(ui)
            {
                self.metrics[2] = match e {
                    sd::Error::Removed => 1,
                    sd::Error::Timeout(p) => 2 + p as u32,
                    sd::Error::Controller(raw) => 0x10000 | raw,
                    sd::Error::BadResponse(c) => c.word(),
                    sd::Error::CardStatus(s) => s,
                    sd::Error::UnsupportedCard => 6,
                    sd::Error::InvalidCsd => 7,
                    sd::Error::BadLength => 8,
                    _ => 9,
                };
                if e != sd::Error::Removed {
                    ui.set_card_status(Directory::Unreadable);
                }
            }
            return true;
        }
        let Some(m) = self.media.as_mut() else {
            return false;
        };
        let Some(v) = m.volume.as_mut() else {
            return false;
        };
        if v.check_media().is_err() {
            self.close(ui, Directory::Missing);
            return true;
        }
        self.metrics[2] = v.device().worst;
        if !ui.music_open() {
            return false;
        }
        if let Some(cmd) = m.player.request.take() {
            match cmd {
                MusicCommand::Start(i) => {
                    // Keep the first failure visible through PCM1. A locked
                    // player cannot consume a new queue, even after remount.
                    if !audio_ready {
                        ui.music_status(Transport::Failed);
                        return true;
                    }
                    self.stats = [0; 8];
                    m.pcm.borrow_mut().reset(ui.music_volume());
                    let (first, size) = m.queue.key(&m.player, i);
                    m.track = v
                        .file_cursor(Entry::from_file(first, size))
                        .ok()
                        .map(|file| Track {
                            file,
                            header: Header::new(),
                            range: None,
                            offset: 0,
                            #[cfg(feature = "live-flac")]
                            format_checked: false,
                            #[cfg(feature = "live-flac")]
                            flac: None,
                            #[cfg(feature = "live-flac")]
                            flac_ready: false,
                            #[cfg(feature = "live-player")]
                            flac_started: None,
                            #[cfg(feature = "live-player")]
                            mp3: None,
                        });
                    if m.track.is_none() {
                        ui.music_status(Transport::Failed);
                    }
                }
                MusicCommand::Stop => m.track = None,
                _ => {}
            }
        }
        if m.track.is_some() {
            if ui.transport() == Some(Transport::Playing) && m.fill().is_err() {
                m.track = None;
                ui.music_status(Transport::Failed);
                return true;
            }
            return false;
        }
        if ui.music_playing_index().is_some() {
            return m.player.poll_browse(v, ui, &mut m.stage, &mut || {});
        }
        self.scan(ui)
    }
    #[inline(never)]
    fn scan(&mut self, ui: &mut Ui) -> bool {
        let Some(m) = self.media.as_mut() else {
            return false;
        };
        let Some(v) = m.volume.as_mut() else {
            return false;
        };
        match m.player.poll(v, ui, &mut m.stage) {
            Ok(dirty) => dirty,
            Err(_) => {
                self.close(ui, Directory::Unreadable);
                true
            }
        }
    }
}

fn inserted() -> bool {
    // SAFETY: aligned, read-only GPIO0 external level.
    unsafe { ((GPIO0_BASE + GPIO_EXT_PORT_OFFSET) as *const u32).read_volatile() & (1 << 11) == 0 }
}

impl Media {
    #[inline(never)]
    fn fill(&mut self) -> Result<(), ()> {
        let v = self.volume.as_mut().ok_or(())?;
        let t = self.track.as_mut().ok_or(())?;
        #[cfg(feature = "live-flac")]
        if !t.format_checked {
            let FileStep::Read(n) = v
                .poll_file(&mut t.file, 0, &mut self.stage[..42])
                .map_err(|_| ())?
            else {
                return Ok(());
            };
            t.format_checked = true;
            if self.stage[..n].starts_with(b"fLaC") {
                let info = echolab_board::flac::StreamInfo::parse(&self.stage[..n]).ok_or(())?;
                t.flac = Some(echolab_board::flac::Decoder::new(info));
            }
            #[cfg(feature = "live-player")]
            if t.flac.is_none()
                && let Some(start) =
                    echolab_board::mp3::audio_start(&self.stage[..n], t.file.byte_len() as u32)
            {
                t.mp3 = Some(echolab_board::mp3::Decoder::new(start));
            }
        }
        #[cfg(feature = "live-flac")]
        if t.flac.is_some() {
            return fill_flac(&mut self.arena, v, t, &mut self.stage, self.pcm);
        }
        #[cfg(feature = "live-player")]
        if let Some(decoder) = &mut t.mp3 {
            return mp3::fill(&mut self.arena, v, &mut t.file, decoder, self.pcm);
        }
        if t.range.is_none() {
            t.range = t
                .header
                .poll(t.file.byte_len(), |offset, dst| {
                    match v.poll_file(&mut t.file, offset, dst)? {
                        FileStep::Read(n) => Ok::<_, fat::Error<sd::Error>>(Some(n)),
                        FileStep::Pending => Ok(None),
                    }
                })
                .map_err(|_| ())?;
            return Ok(());
        }
        let range = t.range.ok_or(())?;
        let left = u64::from(range.frames) * 4 - t.offset;
        if left == 0 {
            self.pcm.borrow_mut().end = true;
            return Ok(());
        }
        if self.pcm.borrow().len > CAP - 512 {
            return Ok(());
        }
        let n = left.min(512) as usize;
        if let FileStep::Read(n) = v
            .poll_file(&mut t.file, range.offset + t.offset, &mut self.stage[..n])
            .map_err(|_| ())?
        {
            if n == 0 {
                return Err(());
            }
            let mut p = self.pcm.borrow_mut();
            p.publish(&self.stage[..n]);
            t.offset += n as u64;
            p.end = n as u64 == left;
        }
        Ok(())
    }
}
#[cfg(feature = "live-flac")]
unsafe extern "C" {
    static mut __flac_frame: u32;
    static __flac_ring: u32;
    static mut __flac_fat: u32;
    static __flac_end: u32;
}

#[cfg(feature = "live-flac")]
struct FlacArena {
    words: usize,
    checking: bool,
    failed: bool,
}

#[cfg(feature = "live-flac")]
impl FlacArena {
    const EMPTY: Self = Self {
        words: 0,
        checking: false,
        failed: false,
    };

    // Run on the first compressed track start, in foreground slices. Distinct patterns
    // across the entire allocation detect readable aliases between banks.
    // The native bench profile requires exclusive CPU ownership at handoff.
    #[inline(never)]
    fn poll(&mut self) -> Result<bool, ()> {
        const FRAME: usize = size_of::<echolab_board::flac::Workspace>();
        const RING: usize = super::pcm::COMPRESSED_CAP;
        const FAT: usize = 2 * 1024;
        const WORDS: usize = (FRAME + RING + FAT) / 4;
        const _: () = assert!(
            FRAME == 37 * 1024
                && RING == 32 * 1024
                && size_of::<fat::FatLinkCache>() <= FAT
                && align_of::<fat::FatLinkCache>() <= 32
        );
        let base = &raw mut __flac_frame;
        let ring = &raw const __flac_ring;
        let fat = &raw mut __flac_fat;
        let limit = &raw const __flac_end;
        if self.failed
            || base.addr().checked_add(FRAME) != Some(ring.addr())
            || ring.addr().checked_add(RING) != Some(fat.addr())
            || fat.addr().checked_add(FAT) != Some(limit.addr())
        {
            return Err(());
        }
        if self.words == WORDS {
            return Ok(true);
        }
        let end = (self.words + 128).min(WORDS);
        for i in self.words..end {
            let pattern = 0x6c61_4300 ^ i as u32;
            // SAFETY: raw accesses to the linker-owned, checked allocation.
            // No typed reference exists until all words have been initialized.
            unsafe {
                let word = base.wrapping_add(i);
                if self.checking {
                    if word.read_volatile() != pattern {
                        self.failed = true;
                        return Err(());
                    }
                    word.write_volatile(0);
                } else {
                    word.write_volatile(pattern);
                }
            }
        }
        self.words = end;
        if !self.checking && end == WORDS {
            self.checking = true;
            self.words = 0;
        }
        Ok(self.words == WORDS)
    }
}

#[cfg(feature = "live-flac")]
#[inline(never)]
fn fill_flac(
    arena: &mut FlacArena,
    volume: &mut Volume,
    track: &mut Track,
    stage: &mut [u8; 512],
    pcm: Shared,
) -> Result<(), ()> {
    if !arena.poll()? {
        return Ok(());
    }
    let Track {
        file,
        flac,
        flac_ready: ready,
        #[cfg(feature = "live-player")]
        flac_started,
        offset: filled,
        ..
    } = track;
    let decoder = flac.as_mut().ok_or(())?;
    let fat = (&raw mut __flac_fat).cast::<fat::FatLinkCache>();
    // SAFETY: the initialized, separate linker allocation holds integers
    // and bytes. The cache is reachable only by this foreground caller.
    let fat = unsafe { &mut *fat };
    if pcm.borrow().capacity() == CAP {
        fat.clear();
        pcm.borrow_mut().enable_compressed();
    }
    let size = file.byte_len() as u32;
    if !*ready {
        let i = *filled as usize;
        let offset = u64::from(decoder.offset()) + *filled;
        if let FileStep::Read(n) = volume
            .poll_file_cached(file, offset, &mut stage[i..4], fat)
            .map_err(|_| ())?
        {
            if n == 0 {
                return Err(());
            }
            *filled += n as u64;
            if *filled == 4 {
                *ready = decoder
                    .advance_metadata(stage.first_chunk().unwrap(), size)
                    .map_err(|_| ())?;
                *filled = 0;
            }
        }
        return Ok(());
    }
    let p = pcm.borrow();
    if p.end || !decoder.needs_frame() && p.capacity() - p.len < 512 {
        return Ok(());
    }
    drop(p);
    let frame = (&raw mut __flac_frame).cast::<echolab_board::flac::Workspace>();
    // SAFETY: FlacArena proved and initialized the linker allocation. Only
    // this foreground function accesses the workspace as a typed object.
    let work = unsafe { &mut *frame };
    pcm.borrow_mut().service_refill()?;
    let mut serviced = ticks();
    #[cfg(feature = "live-player")]
    if decoder.needs_frame() {
        flac_started.get_or_insert(serviced);
    }
    // Run bounded decode slices and at most two file polls per visit.
    // Yield after each file poll when EP0 has work for the outer loop.
    let mut polls = 0;
    for _ in 0..24 {
        if !decoder.needs_frame() {
            break;
        }
        let mut deferred = false;
        let mut read_this_step = false;
        decoder
            .step(work, size, |offset, dst| {
                if polls == 2 {
                    deferred = true;
                    return Ok(0);
                }
                polls += 1;
                read_this_step = true;
                pcm.borrow_mut()
                    .service_refill()
                    .map_err(|_| echolab_board::flac::Invalid)?;
                match volume
                    .poll_file_cached(file, u64::from(offset), dst, fat)
                    .map_err(|_| echolab_board::flac::Invalid)?
                {
                    FileStep::Pending => Ok(0),
                    FileStep::Read(0) => Err(echolab_board::flac::Invalid),
                    FileStep::Read(n) => Ok(n),
                }
            })
            .map_err(|_| ())?;
        let now = ticks();
        if read_this_step || serviced.wrapping_sub(now) & 0xffffff >= 24 * 48 {
            let mut p = pcm.borrow_mut();
            p.service_refill()?;
            serviced = now;
            if read_this_step && p.usb.control_pending() {
                return Ok(());
            }
        }
        if deferred {
            return Ok(());
        }
    }
    if decoder.needs_frame() {
        return Ok(());
    }
    let mut p = pcm.borrow_mut();
    #[cfg(feature = "live-player")]
    if let Some(start) = flac_started.take() {
        let us = (start.wrapping_sub(ticks()) & 0xffffff) / 48;
        p.flac_decode_us = p.flac_decode_us.max(us);
    }
    // Amortize resampler phase setup over 64 stereo frames. Keep the
    // 512-byte EP0 yield interval and service TX between output slices.
    let batches = ((p.capacity() - p.len) / 512).min(4);
    for _ in 0..batches {
        let mut remaining = 512;
        while remaining != 0 {
            // High-rate output returns bounded slices. Pump between them
            // without returning to the outer menu loop for every slice.
            let n = p.produce(remaining.min(256), |dst| decoder.output(work, dst));
            p.end = decoder.finished();
            let now = ticks();
            if serviced.wrapping_sub(now) & 0xffffff >= 24 * 48 {
                p.service_refill()?;
                serviced = now;
            }
            if n == 0 || p.end || decoder.needs_frame() {
                return Ok(());
            }
            remaining -= n;
        }
        if p.usb.control_pending() {
            break;
        }
    }
    Ok(())
}

impl Slot {
    pub fn prepared(&mut self, ui: &mut Ui, now: u64) -> Option<Shared> {
        if self.running || now < self.start_at || ui.transport() != Some(Transport::Playing) {
            return None;
        }
        let m = self.media.as_mut()?;
        let track = m.track.as_ref()?;
        #[cfg(feature = "live-flac")]
        let frames = if let Some(decoder) = &track.flac {
            decoder.info.output_frames()
        } else {
            track.range.map_or(0, |range| range.frames)
        };
        #[cfg(feature = "live-player")]
        let frames = track
            .mp3
            .as_ref()
            .and_then(echolab_board::mp3::Decoder::duration)
            .unwrap_or(frames);
        #[cfg(not(feature = "live-flac"))]
        let frames = track.range?.frames;
        let p = m.pcm.borrow();
        if p.end && p.len == 0 {
            ui.music_status(Transport::Failed);
            m.track = None;
            return None;
        }
        if !p.end && p.len <= p.capacity() - 512 {
            return None;
        }
        if frames == 0 {
            return None;
        }
        self.stats[1] = frames;
        Some(m.pcm)
    }
    #[inline(never)]
    pub fn refill(&mut self, ui: &mut Ui, usb: &mut super::usb::Usb, dirty: &mut bool) -> bool {
        let Some(m) = self.media.as_mut() else {
            return false;
        };
        if matches!(
            m.player.request,
            Some(MusicCommand::Start(_) | MusicCommand::Stop)
        ) || !ui.music_open()
        {
            return false;
        }
        let Some(v) = m.volume.as_mut() else {
            return false;
        };
        if v.check_media().is_err() {
            self.stats[3] = 1;
            return false;
        }
        // Leave an in-flight EP0 handshake uninterrupted. A disconnected
        // or stalled host cannot starve the queue: resume at 21 ms reserve.
        let (len, end, paused, cap) = {
            let p = m.pcm.borrow();
            (p.len, p.end, p.paused, p.capacity())
        };
        // Stop through the normal fade before a costly high-rate stream
        // empties the queue. EOF must still drain the final samples.
        #[cfg(feature = "live-player")]
        if !end
            && !paused
            && len < 1024 * 4
            && m.track
                .as_ref()
                .and_then(|t| t.flac.as_ref())
                .is_some_and(|decoder| decoder.info.rate > 48000)
        {
            self.stats[3] = 3;
            return false;
        }
        let control_pending = usb.control_pending();
        let limit = if control_pending { cap / 2 } else { cap - 512 };
        #[cfg(feature = "live-flac")]
        let limit = {
            if cap != CAP && control_pending {
                // A decoded frame may take many visits to finish. Defer for
                // EP0 only while the larger ring still holds 128 ms.
                cap * 3 / 4
            } else if !control_pending
                && let Some(track) = &m.track
                && track
                    .flac
                    .as_ref()
                    .is_some_and(echolab_board::flac::Decoder::needs_frame)
            {
                cap
            } else {
                limit
            }
        };
        if len <= limit && !end {
            let start = ticks();
            // Loan the one EP0 state machine to the polling adapter.
            // Restore it before dispatch or error handling, including removal.
            core::mem::swap(usb, &mut m.pcm.borrow_mut().usb);
            let result = m.fill();
            core::mem::swap(usb, &mut m.pcm.borrow_mut().usb);
            if result.is_err() || m.pcm.borrow().error != 0 {
                self.stats[3] = 2;
                return false;
            }
            self.stats[4] = self.stats[4].max((start.wrapping_sub(ticks()) & 0xffffff) / 48);
        } else if !control_pending && (len > cap - 512 || paused) {
            // A directory step costs at most one sector read or FAT link. Use
            // the same PCM/EP0 polling service as refill and keep a full reserve.
            core::mem::swap(usb, &mut m.pcm.borrow_mut().usb);
            // Once running, codec header staging has finished. WAV consumes
            // its staged bytes in the same fill call. Lend the sector only here.
            *dirty |= m.player.poll_browse(v, ui, &mut m.stage, &mut || {
                m.pcm.borrow_mut().pump();
            });
            core::mem::swap(usb, &mut m.pcm.borrow_mut().usb);
        }
        true
    }
    pub fn finish(&mut self, ui: &mut Ui, failed: bool) {
        self.running = false;
        let restore = self.restore_after_stop.take();
        if let Some(m) = self.media.as_mut() {
            m.track = None;
            if let Some(i) = restore {
                m.queue.restore(&mut m.player, ui, i);
            }
            if failed || self.stats[3] != 0 {
                ui.music_status(Transport::Failed);
            } else if !matches!(
                m.player.request,
                Some(MusicCommand::Start(_) | MusicCommand::Stop)
            ) {
                let restore = ui
                    .music_now_playing()
                    .then(|| ui.music_playing_index())
                    .flatten();
                ui.music_status(Transport::Finished);
                m.player.request = ui.take_music();
                if ui.music_playing_index().is_none()
                    && let Some(i) = restore
                {
                    ui.take_library();
                    m.queue.restore(&mut m.player, ui, i);
                }
            }
        }
    }
}

#[cfg(feature = "live-player")]
#[path = "mp3.rs"]
mod mp3;
