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

use super::pcm::{CAP, Pcm, Shared};
use core::cell::RefCell;
use echolab::ui::MusicCommand;
use echolab_board::{
    fat::{FileCursor, FileStep},
    wav::{Header, PcmRange},
};
struct Bus {
    pcm: Shared,
    polls: u8,
    command: u32,
    last: u32,
    ticks: u32,
    us: u32,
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
        if self.polls & 3 == 0 {
            let mut pcm = self.pcm.borrow_mut();
            pcm.pump();
            if self.polls & 15 == 0 {
                pcm.usb.progress();
            }
        }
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
}
struct Media {
    track: Option<Track>,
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
    pub start_at: u64,
}
impl Slot {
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
        self.media.as_ref().map_or("", |m| m.player.title(ui))
    }
    pub fn input(&mut self, ui: &mut Ui, event: Event, now: u64) -> bool {
        if ui.music_open()
            && let Some(m) = self.media.as_mut()
        {
            if !ui.music_now_playing()
                && ui.music_playing_index().is_some()
                && matches!(event, Event::Back | Event::Previous | Event::Next)
            {
                ui.input(Event::Play);
                return true;
            }
            if ui.music_playing_index().is_some()
                && !ui.music_now_playing()
                && event == Event::Select
                && m.player.entry(ui.music_index()).is_some_and(|e| e.is_dir())
            {
                ui.input(Event::Play);
                return true;
            }
            if m.player.input(ui, event) == Service::Remount {
                self.due = Some(now + 20000);
            }
            if matches!(m.player.request, Some(MusicCommand::Start(_))) {
                self.start_at = now + 20000;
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
                fields!(Media, track, stage, pcm, volume, player);
                fields!(Folders, page, work, visible, request, metadata, scan, index);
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
    pub fn poll(&mut self, ui: &mut Ui, now: u64) -> bool {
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
                    self.stats = [0; 8];
                    m.pcm.borrow_mut().reset(ui.music_volume());
                    m.track = m
                        .player
                        .entry(i)
                        .and_then(|entry| v.file_cursor(entry).ok())
                        .map(|file| Track {
                            file,
                            header: Header::new(),
                            range: None,
                            offset: 0,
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
            return false;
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
impl Slot {
    pub fn prepared(&mut self, ui: &mut Ui, now: u64) -> Option<Shared> {
        if self.running || now < self.start_at || ui.transport() != Some(Transport::Playing) {
            return None;
        }
        let m = self.media.as_mut()?;
        let range = m.track.as_ref()?.range?;
        let p = m.pcm.borrow();
        if p.end && p.len == 0 {
            ui.music_status(Transport::Failed);
            m.track = None;
            return None;
        }
        if !p.end && p.len <= CAP - 512 {
            return None;
        }
        self.stats[1] = range.frames;
        Some(m.pcm)
    }
    #[inline(never)]
    pub fn refill(&mut self, ui: &Ui, usb: &mut super::usb::Usb) -> bool {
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
        let limit = if usb.control_pending() {
            CAP / 2
        } else {
            CAP - 512
        };
        if m.pcm.borrow().len <= limit && !m.pcm.borrow().end {
            let start = ticks();
            // Loan the one EP0 state machine to the polling adapter.
            // Restore it before dispatch or error handling, including removal.
            core::mem::swap(usb, &mut m.pcm.borrow_mut().usb);
            let result = m.fill();
            core::mem::swap(usb, &mut m.pcm.borrow_mut().usb);
            if result.is_err() {
                self.stats[3] = 2;
                return false;
            }
            self.stats[4] = self.stats[4].max((start.wrapping_sub(ticks()) & 0xffffff) / 48);
        }
        true
    }
    pub fn finish(&mut self, ui: &mut Ui, failed: bool) {
        self.running = false;
        if let Some(m) = self.media.as_mut() {
            m.track = None;
            if failed || self.stats[3] != 0 {
                ui.music_status(Transport::Failed);
            } else if !matches!(
                m.player.request,
                Some(MusicCommand::Start(_) | MusicCommand::Stop)
            ) {
                ui.music_status(Transport::Finished);
                m.player.request = ui.take_music();
            }
        }
    }
}
