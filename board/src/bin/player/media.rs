//! Read-only SD handoff state for USB control. Available even if the mount fails.
use opendac::device_protocol::Report;
use opendac_board::registers::{GPIO_EXT_PORT_OFFSET, GPIO0_BASE};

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
    let msp = stack_watermark(0x0300_3000, 0x0300_4000);
    #[cfg(not(feature = "audio-engine-output-irq"))]
    reply[60..].copy_from_slice(&msp.to_le_bytes());
    #[cfg(feature = "audio-engine-output-irq")]
    {
        unsafe extern "C" {
            static __engine_psp_floor: u32;
            static __engine_psp_top: u32;
        }
        let psp = stack_watermark(
            (&raw const __engine_psp_floor) as usize,
            (&raw const __engine_psp_top) as usize,
        );
        reply[56..60].copy_from_slice(&msp.to_le_bytes());
        reply[60..].copy_from_slice(&psp.to_le_bytes());
    }
    reply
}

#[cfg_attr(feature = "audio-engine-output-irq", inline(never))]
fn stack_watermark(mut bottom: usize, top: usize) -> u32 {
    // SAFETY: Reset paints the aligned linker-reserved stacks before Rust starts.
    while bottom < top && unsafe { (bottom as *const u32).read_volatile() } == 0xa5a5_a5a5 {
        bottom += 4;
    }
    (top - bottom) as u32
}

use opendac::ui::{Directory, Event, Framebuffer, Transport, Ui};
use opendac_board::{
    fat::{self, OwnedFat32},
    library::{Folders, Service},
    sd::{self, Controller, OwnedCard, Registers},
};

use opendac_board::fat::BlockDevice;

#[cfg(feature = "audio-engine-output-irq")]
use super::native::{Player, Scratch, TrackPlan};

use super::{
    pcm::{CAP, Pcm, Shared},
    queue::Queue,
};
use core::cell::RefCell;
use opendac::ui::{MusicCommand, MusicFormat};
#[cfg(not(feature = "audio-engine-output-irq"))]
use opendac_board::wav::PcmRange;
use opendac_board::{
    fat::{Entry, FileCursor, FileStep},
    wav::Header,
};

pub(super) struct Bus {
    pcm: Option<Shared>,
    polls: u8,
    command: u32,
    last: u32,
    ticks: u32,
    us: u32,

    last_pump: u32,
}
impl Bus {
    pub(super) fn new(pcm: Option<Shared>) -> Self {
        let last = if pcm.is_none() { ticks() } else { 0 };
        Self {
            pcm,
            polls: 0,
            command: 0,
            last,
            ticks: 0,
            us: 0,

            last_pump: 0,
        }
    }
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
        let value = self.read32(0xe000_e018);
        if let Some(shared) = self.pcm {
            self.polls = self.polls.wrapping_add(1);

            {
                // Check the audio deadline on every SD poll, sharing the
                // SysTick read with the controller timeout clock.
                let due = (self.last_pump.wrapping_sub(value) & 0xffffff) >= 24 * 48;
                if due || self.polls & 3 == 0 {
                    let mut pcm = shared.borrow_mut();
                    if due || pcm.capacity() == CAP {
                        pcm.pump();
                        self.last_pump = value;
                    }
                    if self.polls & 15 == 0 {
                        pcm.usb.progress();
                    }
                }
            }
        }
        self.ticks += self.last.wrapping_sub(value) & 0xffffff;
        self.last = value;
        self.us = self.us.wrapping_add(self.ticks / 48);
        self.ticks %= 48;
        self.us
    }
}
#[cfg(not(feature = "audio-engine-output-irq"))]
type Device = OwnedCard<Controller<Bus>>;
#[cfg(not(feature = "audio-engine-output-irq"))]
struct Disk {
    card: Device,
    sector_zero: u32,
    worst: u32,
    reads: u32,
}
fn ticks() -> u32 {
    // SAFETY: player's free-running 24-bit SysTick current value.
    unsafe { (0xe000_e018 as *const u32).read_volatile() }
}
#[cfg(not(feature = "audio-engine-output-irq"))]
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

#[cfg(feature = "audio-engine-output-irq")]
type NativeCard = RefCell<Option<sd::StreamingCard<Controller<Bus>>>>;

#[cfg(feature = "audio-engine-output-irq")]
struct Disk {
    card: &'static NativeCard,
    #[cfg(feature = "audio-engine-output-irq")]
    browsing: core::cell::Cell<bool>,
}

#[cfg(feature = "audio-engine-output-irq")]
impl BlockDevice for Disk {
    type Error = sd::StreamingError;

    fn sectors(&self) -> u64 {
        self.card.borrow().as_ref().map_or(0, BlockDevice::sectors)
    }

    fn check_media(&mut self) -> Result<(), Self::Error> {
        self.card
            .borrow_mut()
            .as_mut()
            .ok_or(sd::StreamingError::Sd(sd::Error::Invalidated))?
            .check_media()
    }

    fn read_sector(&mut self, lba: u64, dst: &mut [u8; 512]) -> Result<(), Self::Error> {
        let mut slot = self.card.borrow_mut();
        let card = slot
            .as_mut()
            .ok_or(sd::StreamingError::Sd(sd::Error::Invalidated))?;
        #[cfg(feature = "audio-engine-output-irq")]
        if self.browsing.get() && card.pending_lba().is_some_and(|pending| pending != lba) {
            card.retire_read()?;
            // Let the scheduler reconsider source priority before another CMD17.
            return Err(sd::StreamingError::Pending);
        }
        card.read_sector(lba, dst)
    }
}

#[cfg(feature = "audio-engine-output-irq")]
#[inline(never)]
fn install_card(slot: &NativeCard, card: OwnedCard<Controller<Bus>>) {
    *slot.borrow_mut() = Some(sd::StreamingCard::new(card));
}

#[cfg(feature = "audio-engine-output-irq")]
#[inline(never)]
fn shutdown_card(slot: &NativeCard) -> Result<(), sd::Error> {
    slot.take()
        .ok_or(sd::Error::Invalidated)?
        .shutdown()
        .power_off_checked()
}

#[cfg(not(feature = "audio-engine-output-irq"))]
type DiskError = sd::Error;
#[cfg(feature = "audio-engine-output-irq")]
type DiskError = sd::StreamingError;

#[cfg(not(feature = "audio-engine-output-irq"))]
fn close_volume(volume: Volume) {
    volume.into_device().card.into_host().power_off();
}

struct Track {
    file: FileCursor,
    header: Header,
    #[cfg(not(feature = "audio-engine-output-irq"))]
    range: Option<PcmRange>,
    #[cfg(feature = "audio-engine-output-irq")]
    native: Option<TrackPlan>,
    #[cfg(not(feature = "audio-engine-output-irq"))]
    offset: u64,

    format_checked: bool,
    #[cfg(not(feature = "audio-engine-output-irq"))]
    flac: Option<opendac_board::flac::Decoder>,
    #[cfg(not(feature = "audio-engine-output-irq"))]
    flac_ready: bool,
    #[cfg(not(feature = "audio-engine-output-irq"))]
    flac_started: Option<u32>,
    #[cfg(not(feature = "audio-engine-output-irq"))]
    mp3: Option<opendac_board::mp3::Decoder>,
    #[cfg(feature = "audio-engine-output-irq")]
    mp3_admission: Option<mp3::Admission>,
}
struct Media {
    arena: FlacArena,
    track: Option<Track>,
    #[cfg(feature = "audio-engine-output-irq")]
    native: Player,
    #[cfg(feature = "audio-engine-output-irq")]
    native_card: &'static NativeCard,
    queue: Queue,
    stage: [u8; 512],
    pcm: Shared,
    volume: Option<Volume>,
    player: Folders,
}
const SCRATCH: usize = 16384;
const PCM_STATE: usize = SCRATCH - CAP - size_of::<RefCell<Pcm>>();
#[cfg(feature = "audio-engine-output-irq")]
const MEDIA_LIMIT: usize = PCM_STATE - size_of::<NativeCard>();
#[cfg(not(feature = "audio-engine-output-irq"))]
const MEDIA_LIMIT: usize = PCM_STATE;
const _: () = assert!(size_of::<Media>() + 32 <= MEDIA_LIMIT && align_of::<Media>() <= 32);
const _: () = assert!(PCM_STATE.is_multiple_of(align_of::<RefCell<Pcm>>()));
#[cfg(feature = "audio-engine-output-irq")]
const _: () = assert!(MEDIA_LIMIT.is_multiple_of(align_of::<NativeCard>()));

#[inline(never)]
fn render_music(
    ui: &Ui,
    frame: &mut Framebuffer,
    media: Option<(&Folders, &Queue)>,
    service: &mut dyn FnMut(),
) {
    let mut buffers = [[0; Folders::LABEL_BYTES]; 4];
    let rows = if let Some((player, queue)) = media {
        if ui.music_now_playing() {
            let mut rows = [""; 4];
            if let Some(i) = ui.music_playing_index() {
                rows[ui.music_index() & 3] = queue.title(player, i);
            }
            rows
        } else {
            if player.visible
                && let Some(status) = player.status_row(ui)
            {
                ui.render_music_status_serviced(frame, status, service);
                return;
            }
            let mut rows = [""; 4];
            if player.visible {
                let base = ui.music_index() & !3;
                for (i, (row, buffer)) in rows.iter_mut().zip(&mut buffers).enumerate() {
                    service();
                    *row = player.display_row(base + i, buffer);
                }
            }
            rows
        }
    } else {
        [""; 4]
    };
    ui.render_music_rows_serviced(frame, rows, service);
}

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
    #[cfg(feature = "audio-engine-output-irq")]
    pub native_output_mode: super::native::OutputMode,
    #[cfg(feature = "audio-engine-output-irq")]
    native_fault: u8,
    #[cfg(feature = "audio-engine-output-irq")]
    native_remount: bool,
}
impl Slot {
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
            #[cfg(not(feature = "audio-engine-output-irq"))]
            {
                let sd = m.volume.as_ref().map_or(0, |v| v.device().worst);
                out[8..12].copy_from_slice(&sd.to_le_bytes());
            }
        }
    }

    /// USB control reads the last published state without advancing the filesystem.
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

    pub fn scrolls(&self, ui: &Ui) -> bool {
        self.media.as_ref().is_some_and(|m| {
            if ui.music_now_playing() {
                ui.music_playing_index()
                    .is_some_and(|i| ui.music_label_overflows(m.queue.title(&m.player, i)))
            } else if m.player.visible && m.player.status_row(ui).is_none() {
                let index = ui.music_index();
                let mut buffer = [0; Folders::LABEL_BYTES];
                ui.music_label_overflows(m.player.display_row(index, &mut buffer))
            } else {
                false
            }
        })
    }

    pub fn render(&self, ui: &Ui, frame: &mut Framebuffer, service: &mut dyn FnMut()) {
        if !ui.music_open() {
            ui.render(frame);
            return;
        }

        // Throughput failures from the virtual player's polled decoder.
        #[cfg(not(feature = "audio-engine-output-irq"))]
        if self.stats[3] == 3 && ui.music_now_playing() && ui.transport() == Some(Transport::Failed)
        {
            ui.render_music_serviced(frame, "DECODE TOO SLOW", service);
            return;
        }
        let media = self.media.as_ref().map(|m| (&m.player, &m.queue));
        render_music(ui, frame, media, service);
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
            #[cfg(feature = "audio-engine-output-irq")]
            let (transport, volume) = (ui.transport(), ui.music_volume());
            match m.player.input_serviced(ui, event, &mut || {
                #[cfg(feature = "audio-engine-output-irq")]
                if m.native.busy() {
                    m.native
                        .service(false, transport == Some(Transport::Paused), volume);
                    return;
                }
                m.pcm.borrow_mut().pump();
            }) {
                Service::Remount => self.due = Some(now + 20000),
                Service::Flush => {
                    if matches!(m.player.request, Some(MusicCommand::Start(_))) {
                        #[cfg(feature = "audio-engine-output-irq")]
                        if self.native_output_mode.headphones()
                            && !matches!(transport, Some(Transport::Playing | Transport::Paused))
                        {
                            ui.quiet_music_start();
                        }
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
            #[cfg(feature = "bench-gain")]
            if ui.music_volume() != volume
                || ui.transport() != transport
                || native_stop(ui, m.player.request)
            {
                m.native.clear_bench();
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
        #[cfg(feature = "audio-engine-output-irq")]
        {
            self.native_remount = false;
        }
        if let Some(m) = self.media.as_mut() {
            #[cfg(not(feature = "audio-engine-output-irq"))]
            if let Some(v) = m.volume.take() {
                close_volume(v);
            }
            #[cfg(feature = "audio-engine-output-irq")]
            if m.volume.is_some() {
                m.volume = None;
                let _ = shutdown_card(m.native_card);
            }
            m.track = None;
            m.player.reset(ui, status);
        }
    }
    #[inline(never)]
    fn ensure_media<'a>(media: &'a mut Option<&'static mut Media>) -> &'a mut Media {
        media.get_or_insert_with(|| {
            unsafe extern "C" {
                static mut __scratch: [u32; 4096];
            }
            // SAFETY: initialized once after RX64 proof. This profile never uses the DMA pool.
            let ptr = (&raw mut __scratch).cast::<Media>();
            unsafe {
                // Scratch is split into Media, PCM state and its WAV ring.
                let base = (&raw mut __scratch).cast::<u8>();
                let ring = base.add(SCRATCH - CAP).cast::<[u8; CAP]>();
                let state = base.add(PCM_STATE).cast::<RefCell<Pcm>>();
                state.write(RefCell::new(Pcm::new(&mut *ring)));
                (&raw mut (*ptr).pcm).write(&*state);
                (&raw mut (*ptr).track).write(None);
                // Queue holds only integers and a false/true flag.
                (&raw mut (*ptr).queue).write_bytes(0, 1);
                (&raw mut (*ptr).stage).write_bytes(0, 1);
                (&raw mut (*ptr).volume).write(None);
                // Field writes avoid a 4 KiB stack temporary or a 4 KiB RX literal.
                use opendac_board::library::{
                    DirectoryOwner, FolderPlace, MAX_DEPTH, Name, PAGE_ENTRIES,
                };
                // Keep the initialization checklist exhaustive when storage evolves.
                use opendac_board::library::{DirectoryWork, Folder, FolderPath};
                macro_rules! fields {
                    ($name:ident,$($field:ident),+)=>{let _=|$name{$($field:_),+}:$name|{};};
                }

                #[cfg(not(feature = "audio-engine-output-irq"))]
                fields!(Media, arena, track, queue, stage, pcm, volume, player);
                #[cfg(feature = "audio-engine-output-irq")]
                {
                    fields!(
                        Media,
                        arena,
                        track,
                        native,
                        native_card,
                        queue,
                        stage,
                        pcm,
                        volume,
                        player
                    );
                    (&raw mut (*ptr).native).write(Player::new());
                    let card = base.add(MEDIA_LIMIT).cast::<NativeCard>();
                    card.write(RefCell::new(None));
                    (&raw mut (*ptr).native_card).write(&*card);
                }

                {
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
                (&raw mut (*player).scan).write(opendac_board::library::CatalogScan::EMPTY);
                (&raw mut (*player).index).write(opendac_board::library::Compact::EMPTY);
                &mut *ptr
            }
        })
    }

    #[inline(never)]
    fn mount(&mut self, ui: &mut Ui) -> Result<(), sd::Error> {
        #[cfg(feature = "audio-engine-output-irq")]
        let resume = core::mem::take(&mut self.native_remount);
        #[cfg(not(feature = "audio-engine-output-irq"))]
        let resume = false;
        if !resume {
            self.close(ui, Directory::Missing);
        }
        self.metrics = [1, 0, 0, 0];
        let m = Self::ensure_media(&mut self.media);
        // HW 1.0.0 hands off GPIO0.11 as a GPIO input, high when empty.
        if !inserted() {
            return Err(sd::Error::Removed);
        }
        let mut host = Controller::new(Bus::new(Some(m.pcm)));
        #[cfg(feature = "audio-engine-output-irq")]
        let prepared = if resume {
            host.prepare_same_card()
        } else {
            host.prepare()
        };
        #[cfg(not(feature = "audio-engine-output-irq"))]
        let prepared = host.prepare();
        prepared.inspect_err(|_| self.metrics[3] = host.registers().command)?;
        #[cfg(feature = "audio-engine-output-irq")]
        host.require_checked_retirement();
        self.metrics[0] = 2;
        let card = OwnedCard::init_owned(host, sd::NATIVE_LIMITS).map_err(|(e, h)| {
            self.metrics[3] = h.registers().command;
            e
        })?;
        self.metrics[0] = 3;
        self.metrics[1] = card.sectors() as u32;
        #[cfg(feature = "audio-engine-output-irq")]
        {
            install_card(m.native_card, card);
            Volume::mount_into(
                Disk {
                    card: m.native_card,
                    #[cfg(feature = "audio-engine-output-irq")]
                    browsing: core::cell::Cell::new(false),
                },
                &mut m.volume,
            )
            .map_err(|(e, disk)| {
                let _ = shutdown_card(disk.card);
                match e {
                    fat::Error::Device(sd::StreamingError::Sd(e)) => e,
                    _ => sd::Error::Invalidated,
                }
            })?;
        }
        #[cfg(not(feature = "audio-engine-output-irq"))]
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
        #[cfg(not(feature = "audio-engine-output-irq"))]
        {
            self.metrics[3] = m.volume.as_ref().unwrap().device().sector_zero;
        }
        if !resume {
            m.player.reset(
                ui,
                Directory::Loaded {
                    folders: 0,
                    tracks: 0,
                },
            );
        }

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
                #[cfg(feature = "audio-engine-output-irq")]
                self.close(ui, Directory::Missing);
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
        #[cfg(not(feature = "audio-engine-output-irq"))]
        {
            self.metrics[2] = v.device().worst;
        }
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
                            #[cfg(not(feature = "audio-engine-output-irq"))]
                            range: None,
                            #[cfg(feature = "audio-engine-output-irq")]
                            native: None,
                            #[cfg(not(feature = "audio-engine-output-irq"))]
                            offset: 0,

                            format_checked: false,
                            #[cfg(not(feature = "audio-engine-output-irq"))]
                            flac: None,
                            #[cfg(not(feature = "audio-engine-output-irq"))]
                            flac_ready: false,
                            #[cfg(not(feature = "audio-engine-output-irq"))]
                            flac_started: None,
                            #[cfg(not(feature = "audio-engine-output-irq"))]
                            mp3: None,
                            #[cfg(feature = "audio-engine-output-irq")]
                            mp3_admission: None,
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
            #[cfg(virtual_nano_irq)]
            let needs_format = m.track.as_ref().is_some_and(|track| track.native.is_none());
            if ui.transport() == Some(Transport::Playing) && m.fill().is_err() {
                m.track = None;
                ui.music_status(Transport::Failed);
                return true;
            }
            #[cfg(virtual_nano_irq)]
            if needs_format && let Some(plan) = m.track.as_ref().and_then(|track| track.native) {
                ui.set_music_format(match plan {
                    TrackPlan::Wav(_) => MusicFormat::WavPcm16Stereo48k,
                    TrackPlan::Compressed(plan, _) => plan.music_format(),
                    TrackPlan::Tool(_) => unreachable!(),
                });
                // Give the idle player one pass to publish the source detail
                // before the paced OLED refresh takes over during playback.
                self.start_at = self.start_at.max(now + 1);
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

#[cfg(feature = "audio-engine-output-irq")]
fn same_insertion() -> bool {
    // SAFETY: mount enabled GPIO0.11's masked removal-edge latch. Read it
    // without clearing so a quick remove/reinsert invalidates saved paths.
    inserted() && unsafe { ((GPIO0_BASE + 0x44) as *const u32).read_volatile() & (1 << 11) == 0 }
}

impl Media {
    #[inline(never)]
    fn fill(&mut self) -> Result<(), ()> {
        let v = self.volume.as_mut().ok_or(())?;
        let t = self.track.as_mut().ok_or(())?;
        #[cfg(feature = "audio-engine-output-irq")]
        if t.native.is_some() {
            return Ok(());
        }

        if !t.format_checked {
            let FileStep::Read(n) = v
                .poll_file(&mut t.file, 0, &mut self.stage[..42])
                .map_err(|_| ())?
            else {
                return Ok(());
            };
            t.format_checked = true;
            if self.stage[..n].starts_with(b"fLaC") {
                let info = opendac_board::flac::StreamInfo::parse(&self.stage[..n]).ok_or(())?;
                #[cfg(feature = "audio-engine-output-irq")]
                {
                    let plan = opendac_board::decode_core::hardware::CompressedPlan::flac(
                        info,
                        t.file.byte_len() as u32,
                    )
                    .map_err(|_| ())?;
                    let frames = info.source_frames().unwrap_or(0).min(u64::from(u32::MAX)) as u32;
                    t.native = Some(TrackPlan::Compressed(plan, frames));
                    return Ok(());
                }

                #[cfg(not(feature = "audio-engine-output-irq"))]
                {
                    t.flac = Some(opendac_board::flac::Decoder::new(info));
                }
            }
            #[cfg(not(feature = "audio-engine-output-irq"))]
            if t.flac.is_none()
                && let Some(start) =
                    opendac_board::mp3::audio_start(&self.stage[..n], t.file.byte_len() as u32)
            {
                t.mp3 = Some(opendac_board::mp3::Decoder::new(start));
            }
            #[cfg(feature = "audio-engine-output-irq")]
            {
                t.mp3_admission = mp3::Admission::new(&self.stage[..n], t.file.byte_len() as u32);
                if t.mp3_admission.is_some() {
                    return Ok(());
                }
            }
        }
        #[cfg(feature = "audio-engine-output-irq")]
        if let Some(admission) = &mut t.mp3_admission {
            if let Some((plan, frames)) = admission.poll(v, &mut t.file, &mut self.stage)? {
                t.native = Some(TrackPlan::Compressed(plan, frames));
                t.mp3_admission = None;
            }
            return Ok(());
        }
        #[cfg(not(feature = "audio-engine-output-irq"))]
        if t.flac.is_some() {
            return fill_flac(&mut self.arena, v, t, &mut self.stage, self.pcm);
        }
        #[cfg(not(feature = "audio-engine-output-irq"))]
        if let Some(decoder) = &mut t.mp3 {
            return mp3::fill(&mut self.arena, v, &mut t.file, decoder, self.pcm);
        }
        #[cfg(feature = "audio-engine-output-irq")]
        {
            if let Some(range) = t
                .header
                .poll(t.file.byte_len(), |offset, dst| {
                    match v.poll_file(&mut t.file, offset, dst)? {
                        FileStep::Read(n) => Ok::<_, fat::Error<DiskError>>(Some(n)),
                        FileStep::Pending => Ok(None),
                    }
                })
                .map_err(|_| ())?
            {
                if range.frames == 0 {
                    return Err(());
                }
                t.native = Some(TrackPlan::Wav(range));
            }
            Ok(())
        }
        #[cfg(not(feature = "audio-engine-output-irq"))]
        {
            if t.range.is_none() {
                t.range = t
                    .header
                    .poll(t.file.byte_len(), |offset, dst| {
                        match v.poll_file(&mut t.file, offset, dst)? {
                            FileStep::Read(n) => Ok::<_, fat::Error<DiskError>>(Some(n)),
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
}

unsafe extern "C" {
    static mut __flac_frame: u32;
    static __flac_ring: u32;
    static mut __flac_fat: u32;
    static __flac_end: u32;
}

struct FlacArena {
    words: usize,
    checking: bool,
    failed: bool,
}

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
        const FRAME: usize = size_of::<opendac_board::flac::Workspace>();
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
        // Amortize foreground dispatch during the first play while keeping
        // each physical slice short enough to return promptly to USB polling.
        let batch = if cfg!(virtual_nano_irq) {
            1024
        } else if cfg!(feature = "audio-engine-output-irq") {
            512
        } else {
            128
        };
        let end = (self.words + batch).min(WORDS);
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

#[cfg(not(feature = "audio-engine-output-irq"))]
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
    let frame = (&raw mut __flac_frame).cast::<opendac_board::flac::Workspace>();
    // SAFETY: FlacArena proved and initialized the linker allocation. Only
    // this foreground function accesses the workspace as a typed object.
    let work = unsafe { &mut *frame };
    pcm.borrow_mut().service_refill()?;
    let mut serviced = ticks();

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
                    .map_err(|_| opendac_board::flac::Invalid)?;
                match volume
                    .poll_file_cached(file, u64::from(offset), dst, fat)
                    .map_err(|_| opendac_board::flac::Invalid)?
                {
                    FileStep::Pending => Ok(0),
                    FileStep::Read(0) => Err(opendac_board::flac::Invalid),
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
            // without returning to the foreground loop for every slice.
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

#[cfg(feature = "audio-engine-output-irq")]
fn native_file(
    disk: &mut Volume,
    file: &mut FileCursor,
    offset: u64,
    dst: &mut [u8],
    fat: &mut fat::FatLinkCache,
) -> Result<Option<usize>, ()> {
    match disk.poll_file_cached(file, offset, dst, fat) {
        Ok(FileStep::Read(n)) => Ok(Some(n)),
        Ok(FileStep::Pending) | Err(fat::Error::Device(sd::StreamingError::Pending)) => Ok(None),
        Err(_) => Err(()),
    }
}

#[cfg(feature = "audio-engine-output-irq")]
fn native_browse(
    disk: &mut Volume,
    folders: &mut Folders,
    ui: &mut Ui,
    stage: &mut [u8; 512],
    native: &mut Player,
    paused: bool,
) -> (bool, bool) {
    let volume = ui.music_volume();
    let eligible = !ui.music_now_playing() && native.can_browse(paused);
    let pending = || {
        disk.device()
            .card
            .borrow()
            .as_ref()
            .and_then(sd::StreamingCard::pending_lba)
            .is_some()
    };
    if !disk.device().browsing.get() && (!eligible || pending()) {
        return (false, false);
    }
    let mut dirty = false;
    if eligible {
        disk.device().browsing.set(true);
        match folders.poll_browse_with(
            disk,
            ui,
            stage,
            &mut || native.service(false, paused, volume),
            |err| matches!(err, fat::Error::Device(sd::StreamingError::Pending)),
        ) {
            Ok(changed) => dirty = changed,
            Err(_) => return (false, false),
        }
    }
    // The view may have changed or the PCM reserve may have dropped.
    // Complete any abandoned directory read before the source uses SD.
    let device = disk.device();
    let mut slot = device.card.borrow_mut();
    let result = slot.as_mut().unwrap().retire_read();
    device
        .browsing
        .set(matches!(result, Err(sd::StreamingError::Pending)));
    (dirty, matches!(result, Err(sd::StreamingError::Sd(_))))
}

#[cfg(feature = "audio-engine-output-irq")]
fn native_stop(ui: &Ui, request: Option<MusicCommand>) -> bool {
    !ui.music_open()
        || ui.music_playing_index().is_none()
        || matches!(request, Some(MusicCommand::Start(_) | MusicCommand::Stop))
}

impl Slot {
    #[cfg(feature = "bench-gain")]
    pub fn bench_gain(&mut self, ui: &Ui, code: u8, stop: bool) -> [u8; 3] {
        let Some(m) = self.media.as_mut() else {
            return [0xff, 0xff, u8::from(code != 0xff)];
        };
        let playing = self.running
            && !stop
            && self.native_fault == 0
            && ui.transport() == Some(Transport::Playing)
            && !native_stop(ui, m.player.request);
        m.native
            .bench_gain(code, ui.music_volume(), self.native_output_mode, playing)
    }

    #[cfg(feature = "audio-engine-output-irq")]
    pub fn native_status(&self) -> [u32; 14] {
        let mut status = self.media.as_ref().map_or([0; 14], |m| m.native.status());
        if status[4] == 0 && self.native_fault != 0 {
            if status[0] != 6 {
                status[0] = 5;
            }
            status[4] = u32::from(self.native_fault);
        }
        status
    }

    #[cfg(feature = "audio-engine-output-irq")]
    pub fn native_quarantined(&self) -> bool {
        self.media
            .as_ref()
            .is_some_and(|m| m.native.status()[0] == 6)
    }

    #[cfg(feature = "audio-engine-output-irq")]
    pub fn native_busy(&self) -> bool {
        self.media.as_ref().is_some_and(|m| m.native.busy())
    }

    #[cfg(virtual_nano_irq)]
    pub fn wait_for_service(&self) {
        // Refill promptly during prebuffer and starvation. A healthy reserve
        // permits a longer sleep, still within the 1 ms control interval.
        let buffered = self
            .media
            .as_ref()
            .is_some_and(|m| m.native.can_browse(false));
        opendac_board::decode_core::virtual_wait(if buffered { 400 } else { 60 });
    }

    #[cfg(feature = "audio-engine-output-irq")]
    #[inline(never)]
    pub fn native_start(&mut self, ui: &mut Ui, now: u64) -> bool {
        if self.running || now < self.start_at || ui.transport() != Some(Transport::Playing) {
            return false;
        }
        let Some(m) = self.media.as_mut() else {
            return false;
        };
        let Some(plan) = m.track.as_ref().and_then(|t| t.native) else {
            return false;
        };
        self.native_fault = 0;
        match m.arena.poll() {
            Ok(true) => (),
            Ok(false) => return false,
            Err(()) => {
                self.native_fault = 0xf0;
                m.track = None;
                ui.music_status(Transport::Failed);
                return false;
            }
        }
        // Scratch must fit the first linker-owned FLAC workspace partition.
        const _: () = assert!(size_of::<Scratch>() <= 37 * 1024 && align_of::<Scratch>() <= 32);
        let scratch = (&raw mut __flac_frame).cast::<Scratch>();
        // SAFETY: Scratch is within the proven, linker-aligned FLAC arena. PCM
        // reset dropped its old ring, and the scheduler excludes decoder, USB
        // personalities and other output owners until native cleanup succeeds.
        match unsafe { m.native.start(scratch, plan, self.native_output_mode) } {
            Ok(()) => {
                let fat = (&raw mut __flac_fat).cast::<fat::FatLinkCache>();
                // SAFETY: the initialized FAT cache is disjoint from native DMA
                // scratch. Clear its keys because the cache belongs to this mount.
                unsafe { &mut *fat }.clear();
                if m.native_card
                    .borrow_mut()
                    .as_mut()
                    .is_none_or(|card| card.start_native_streaming().is_err())
                {
                    self.native_fault = 0xf2;
                }
            }
            Err(fault) => self.native_fault = fault,
        }
        self.running = m.native.busy();
        if self.running {
            #[cfg(not(virtual_nano_irq))]
            ui.set_music_format(match plan {
                TrackPlan::Wav(_) => MusicFormat::WavPcm16Stereo48k,
                TrackPlan::Compressed(plan, _) => plan.music_format(),
                TrackPlan::Tool(_) => unreachable!(),
            });
        } else {
            m.track = None;
            ui.music_status(Transport::Failed);
        }
        self.running
    }

    #[cfg(feature = "audio-engine-output-irq")]
    pub fn native_tool_start(&mut self, signal: opendac::signal::Signal) -> Result<bool, u8> {
        let m = Self::ensure_media(&mut self.media);
        self.native_fault = 0;
        let result = (|| {
            if !m.arena.poll().map_err(|_| 0xf0u8)? {
                return Ok(false);
            }
            // No storage operation may overlap the APLL transition.
            if m.volume.take().is_some() {
                shutdown_card(m.native_card).map_err(|_| 0xf2u8)?;
                self.native_remount = true;
            }
            let scratch = (&raw mut __flac_frame).cast::<Scratch>();
            // SAFETY: checked arena; the foreground owns all competing clients.
            unsafe {
                m.native
                    .start(scratch, TrackPlan::Tool(signal), self.native_output_mode)
            }?;
            Ok(true)
        })();
        if let Err(fault) = result {
            self.native_fault = fault;
            if !m.native.busy() {
                return Err(fault);
            }
        }
        self.running = m.native.busy();
        Ok(self.running)
    }

    #[cfg(feature = "audio-engine-output-irq")]
    pub fn native_tool_audio(&mut self, ui: &Ui, signal: opendac::signal::Signal, stop: bool) {
        let m = self.media.as_mut().unwrap();
        m.native
            .service_tool(signal, stop, ui.live_tool_paused(), ui.music_volume());
        m.native.storage_idle();
    }

    #[cfg(feature = "audio-engine-output-irq")]
    #[inline(never)]
    pub fn native_audio(&mut self, ui: &Ui, stop: bool) {
        let m = self.media.as_mut().unwrap();
        m.native.service(
            stop || native_stop(ui, m.player.request),
            ui.transport() == Some(Transport::Paused),
            ui.music_volume(),
        );
    }

    #[cfg(feature = "audio-engine-output-irq")]
    #[inline(never)]
    pub fn native_service(&mut self, ui: &mut Ui, stop: bool) -> bool {
        let m = self.media.as_mut().unwrap();
        let removed = m.volume.is_some() && !same_insertion();
        if removed && self.native_fault == 0 {
            self.native_fault = 0xf1;
        }
        let stop = stop || self.native_fault != 0 || native_stop(ui, m.player.request);
        let paused = ui.transport() == Some(Transport::Paused);
        let volume = ui.music_volume();
        m.native.service(stop, paused, volume);
        if m.native.status()[0] == 7 {
            // The mount's detect latch stays armed until the following mount.
            m.volume = None;
            match shutdown_card(m.native_card) {
                Ok(()) => m.native.storage_idle(),
                Err(_) => m.native.storage_failed(),
            }
            return false;
        }
        if !stop
            && m.native.status()[0] == 2
            && let (Some(disk), Some(track)) = (&mut m.volume, &mut m.track)
        {
            #[cfg(feature = "audio-engine-output-irq")]
            if disk.device().browsing.get() {
                let (dirty, failed) =
                    native_browse(disk, &mut m.player, ui, &mut m.stage, &mut m.native, paused);
                if failed {
                    self.native_fault = 0xf2;
                }
                return dirty;
            }
            let fat = (&raw mut __flac_fat).cast::<fat::FatLinkCache>();
            // SAFETY: exclusive native file polling owns this cache after
            // initialization by native_start.
            let fat = unsafe { &mut *fat };
            let start = ticks();
            // Drain the SD FIFO and publish worker input without re-entering
            // UI and USB dispatch per poll. Bound both work and wall time.
            for _ in 0..16 {
                #[cfg(feature = "audio-engine-output-irq")]
                if matches!(track.native, Some(TrackPlan::Wav(_))) {
                    if !m.native.wav_input(|offset, dst| {
                        native_file(disk, &mut track.file, offset, dst, fat)
                    }) {
                        break;
                    }
                } else {
                    m.native.input(|offset, dst| {
                        native_file(disk, &mut track.file, offset.into(), dst, fat)
                            .map(|count| count.unwrap_or(0))
                    });
                }
                if start.wrapping_sub(ticks()) & 0xffffff >= 96 * 48 {
                    break;
                }
            }
            #[cfg(feature = "audio-engine-output-irq")]
            {
                let (dirty, failed) =
                    native_browse(disk, &mut m.player, ui, &mut m.stage, &mut m.native, paused);
                if failed {
                    self.native_fault = 0xf2;
                }
                return dirty;
            }
        }
        false
    }

    #[cfg(feature = "audio-engine-output-irq")]
    pub fn native_finish(&mut self, ui: &mut Ui, now: u64) {
        let m = self.media.as_mut().unwrap();
        if self.native_fault == 0xf1 {
            self.running = false;
            self.restore_after_stop = None;
            m.track = None;
            m.player.reset(ui, Directory::Missing);
            if ui.music_open() && inserted() {
                self.due = Some(now + 20_000);
            }
        } else {
            if m.volume.is_none() && ui.music_open() {
                self.native_remount = true;
                self.due = Some(now + 20_000);
            }
            let failed = self.native_fault != 0 || m.native.status()[0] != 4;
            self.finish(ui, failed);
        }
    }

    #[cfg(feature = "audio-engine-output-irq")]
    pub fn native_render(&mut self, ui: &Ui, frame: &mut opendac::ui::Framebuffer, stop: bool) {
        let m = self.media.as_mut().unwrap();
        if !ui.music_open() {
            ui.render(frame);
            return;
        }
        let stop = stop || native_stop(ui, m.player.request);
        let paused = ui.transport() == Some(Transport::Paused);
        let volume = ui.music_volume();
        render_music(ui, frame, Some((&m.player, &m.queue)), &mut || {
            m.native.service(stop, paused, volume)
        });
    }

    #[cfg(not(feature = "audio-engine-output-irq"))]
    pub fn prepared(&mut self, ui: &mut Ui, now: u64) -> Option<Shared> {
        if self.running || now < self.start_at || ui.transport() != Some(Transport::Playing) {
            return None;
        }
        let m = self.media.as_mut()?;
        let track = m.track.as_ref()?;

        let frames = if let Some(decoder) = &track.flac {
            decoder.info.output_frames()
        } else {
            track.range.map_or(0, |range| range.frames)
        };

        let frames = track
            .mp3
            .as_ref()
            .and_then(opendac_board::mp3::Decoder::duration)
            .unwrap_or(frames);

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
        ui.set_music_format(if track.mp3.is_some() {
            MusicFormat::Mp3
        } else if let Some(decoder) = &track.flac {
            decoder.info.music_format()
        } else {
            MusicFormat::WavPcm16Stereo48k
        });
        self.stats[1] = frames;
        Some(m.pcm)
    }
    #[cfg(not(feature = "audio-engine-output-irq"))]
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
                    .is_some_and(opendac_board::flac::Decoder::needs_frame)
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

#[path = "mp3.rs"]
mod mp3;
