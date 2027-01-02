use opendac::device_protocol::Report;
use opendac::nano_layout::{
    PROCESS_STACK_FLOOR, PROCESS_STACK_TOP, STACK_FILL, STACK_FLOOR, STACK_TOP,
};
use opendac_board::registers::{CRU_BASE, GRF_BASE, SDMMC_CMD, SYSTICK_VAL};
use opendac_board::registers::{GPIO_EXT_PORT_OFFSET, GPIO0_BASE};

use opendac::ui::{Directory, Event, Framebuffer, MusicList, MusicRow, Transport, Ui};
use opendac_board::{
    fat::{self, OwnedFat32},
    library::{CatalogStorage, Folders, Service, highram},
    sd::{self, Controller, OwnedCard, Registers},
};

use opendac_board::fat::BlockDevice;

use super::native::{Player, Scratch, TrackPlan};

use super::queue::Queue;
use super::session::{Session, SessionMode};
use core::cell::RefCell;
use opendac::ui::{MusicCommand, MusicFormat};

use opendac_board::{
    fat::{Entry, FileCursor, FileStep},
    wav::Header,
};

impl Track {
    fn new(file: FileCursor) -> Self {
        Self {
            file,
            header: Header::new(),
            native: None,
            format_checked: false,
            mp3_admission: None,
        }
    }
}

struct Track {
    file: FileCursor,
    header: Header,

    native: Option<TrackPlan>,

    format_checked: bool,

    mp3_admission: Option<mp3::Admission>,
}
#[repr(C)]
struct Media {
    arena: FlacArena,
    track: Option<Track>,

    native: Player,

    native_card: &'static NativeCard,
    queue: Queue,
    stage: [u8; 512],
    volume: Option<Volume>,
    player: Folders,
}
const SCRATCH: usize = opendac::nano_layout::SCRATCH_BYTES as usize;
// NativeCard precedes Media. Only the final listing slots can extend
// into the old WAV reservation. Leave a gap before the diagnostic marker.
const MEDIA_BASE: usize = size_of::<NativeCard>();
const _: () = {
    let tail = SCRATCH - opendac::nano_layout::PLAYER_SCRATCH_TAIL_BYTES as usize;
    assert!(
        MEDIA_BASE.is_multiple_of(align_of::<Media>())
            && align_of::<Media>() <= 32
            && align_of::<NativeCard>() <= 32
    );
    assert!(
        MEDIA_BASE + core::mem::offset_of!(Media, player) + core::mem::offset_of!(Folders, pages)
            <= tail
    );
    assert!(
        MEDIA_BASE + size_of::<Media>() + 32
            <= tail + opendac::nano_layout::PLAYER_CACHE_BYTES as usize
    );
};

#[inline(never)]
fn render_music(
    ui: &Ui,
    frame: &mut Framebuffer,
    media: Option<(&Folders, &Queue)>,
    service: &mut dyn FnMut(),
) {
    if ui.asleep() {
        *frame = Framebuffer::default();
        service();
        return;
    }
    if let Some((player, queue)) = media {
        let playing = ui.music_playing_index();
        if ui.music_now_playing() || !ui.music_list_open() && playing.is_some() {
            let mut caption = [0; 261];
            let mut rows = [""; 4];
            if let Some(i) = ui.music_playing_index() {
                rows[0] = queue.caption(player, i, &mut caption);
                rows[1] = queue.secondary(player, i);
            }
            ui.render_music_rows_serviced(frame, rows, service);
            return;
        }
        if player.visible && ui.music_list_visible() {
            let mut alias = opendac_board::library::Name::EMPTY;
            let (position, total) = player.browser_position(ui.music_index());
            let mut context = MusicList {
                parent: player.browser_parent(&mut alias),
                position,
                total,
                kinds: [MusicRow::Track; 3],
                active: None,
            };
            let key = playing.map_or((0, 0), |i| queue.key(player, i));
            let mut buffers = [[0; Folders::LABEL_BYTES]; 3];
            let mut rows = [""; 4];
            let base = ui.music_viewport_start();
            for (i, buffer) in buffers.iter_mut().enumerate() {
                service();
                let (label, kind, row_key) = player.browser_row(base + i as i32, buffer);
                rows[i] = label;
                context.kinds[i] = kind;
                if key.0 != 0 && key == row_key {
                    context.active = Some(i as u8);
                }
            }
            ui.render_music_list_serviced(frame, rows, context, service);
            return;
        }
    }
    ui.render_music_rows_serviced(frame, [""; 4], service);
}

#[cfg(all(target_os = "none", feature = "split-player"))]
#[path = "media/screens.rs"]
mod screens;

#[derive(Default)]
pub struct Slot {
    #[cfg(all(target_os = "none", feature = "split-player"))]
    window: screens::Window,
    pub(super) session: Session,
    pub(super) reading: opendac::ui::ReadFeedback,
    media: Option<&'static mut Media>,
    peq: Option<&'static mut equalizer::Library>,
    storage_scratch: opendac_board::preferences::peq::Scratch,
    arena: Option<Result<(), highram::Failure>>,
    due: Option<u64>,
    pub metrics: [u32; 4],
    pub running: bool,
    restore_after_stop: Option<usize>,
    pub start_at: u64,

    pub native_output_mode: super::native::OutputMode,

    native_fault: u8,

    native_remount: bool,
    internal: bool,
    switching_source: bool,
    rebuild: bool,
    preloading: bool,
}
#[expect(unsafe_code)]
unsafe extern "C" {
    static mut __catalog_start: core::mem::MaybeUninit<[u32; CatalogStorage::WORDS]>;
    static __catalog_end: u32;
    static __cal_rx_source: u32;
    static __cal_rx_limit: u32;
    static __cal_rx_base: u32;
    static __cal_rx_end: u32;
    fn recheck_companion(restore_failed: bool);
}

struct ArenaProbe;

impl opendac_board::core_start::ReadRegisters for ArenaProbe {
    #[expect(unsafe_code)]
    fn read_register(&mut self, address: u32) -> u32 {
        // SAFETY: the probe uses aligned CRU and gated PMU/GRF registers.
        unsafe { (address as *const u32).read_volatile() }
    }
}

impl highram::Probe for ArenaProbe {
    fn quiescent(&mut self) -> bool {
        super::native::audio_idle()
    }

    #[expect(unsafe_code)]
    fn read_word(&mut self, address: u32) -> u32 {
        // SAFETY: prove validates the fabric before reading its bounded witnesses.
        unsafe { (address as *const u32).read_volatile() }
    }

    #[expect(unsafe_code)]
    fn write_word(&mut self, address: u32, value: u32) {
        // SAFETY: prove only writes arena words with CAL held reset and no owners.
        unsafe { (address as *mut u32).write_volatile(value) }
    }

    #[expect(unsafe_code)]
    fn synchronize(&mut self) {
        // SAFETY: DSB orders the marker and restoration before their readback.
        unsafe { core::arch::asm!("dsb sy", options(nostack, preserves_flags)) }
    }
}

impl Slot {
    #[inline(never)]
    fn arena_ready(&mut self) -> bool {
        const _: () = assert!(highram::END - highram::START == CatalogStorage::WORDS as u32 * 4);
        if self.arena.is_none()
            && (self.session.owns(SessionMode::Control)
                || self.session.owns(SessionMode::SdRemount))
            && !self.native_busy()
        {
            // Reset gives this Slot the only reservation. Probe before creating
            // either owner, then keep the result across mounts and USB overlays.
            let result = highram::prove(
                &mut ArenaProbe,
                highram::Bounds {
                    start: (&raw mut __catalog_start) as u32,
                    end: (&raw const __catalog_end) as u32,
                    cal_source: (&raw const __cal_rx_source) as u32,
                    cal_limit: (&raw const __cal_rx_limit) as u32,
                    cal_base: (&raw const __cal_rx_base) as u32,
                    cal_end: (&raw const __cal_rx_end) as u32,
                },
            );
            // SAFETY: this resident entry checks the sealed companion before
            // any extension call and enters Loader if restoration failed.
            #[expect(unsafe_code)]
            unsafe {
                recheck_companion(result == Err(highram::Failure::Restore));
            }
            self.arena = Some(result);
        }
        self.arena == Some(Ok(()))
    }

    // Stay in main RX through the last restoration and companion check.
    #[cfg(all(target_os = "none", feature = "split-player"))]
    #[inline(never)]
    pub(crate) fn qualify_screens(&mut self) {
        if !self.session.owns(SessionMode::Control) || self.native_busy() {
            return;
        }
        let result = highram::prove_screens(&mut ArenaProbe);
        // SAFETY: the resident verifier enters Loader if any witness
        // failed to restore or the sealed companion changed.
        #[expect(unsafe_code)]
        unsafe {
            recheck_companion(result == Err(highram::Failure::Restore));
        }
        if result.is_ok() {
            self.window.qualified = true;
            self.preload_screens();
        } else {
            self.window.report[5] = 4;
        }
    }

    fn abandon_arena(&mut self) {
        #[cfg(all(target_os = "none", feature = "split-player"))]
        {
            self.window = screens::Window::default();
        }
        // A failed native retirement can leave clock or RAM timing unknown.
        // Drop the references from SYSRAM without accessing their referents.
        self.peq = None;
        if let Some(m) = self.media.as_mut() {
            m.player.mount = CatalogStorage::EMPTY;
        }
        self.arena = Some(Err(highram::Failure::Handoff(
            opendac_board::core_start::Refusal::ClockProfile,
        )));
    }

    pub fn catalog_qualification(&self) -> [u8; 4] {
        if self.native_quarantined() {
            return Default::default();
        }
        let Some(m) = self.media.as_ref().filter(|m| m.volume.is_some()) else {
            return [0; 4];
        };
        m.player.mount.qualification(&raw const __catalog_start)
    }

    /// USB control reads the last published state without advancing the filesystem.
    pub fn index_progress(&self) -> [u32; 5] {
        if self.native_quarantined() {
            return Default::default();
        }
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

    pub fn nav_scrolls(&self, ui: &Ui, previous: u32) -> bool {
        let title = if ui.music_open() && !ui.music_now_playing() && !ui.music_list_open() {
            self.media
                .as_ref()
                .zip(ui.music_playing_index())
                .map_or("", |(m, i)| m.queue.title(&m.player, i))
        } else {
            ""
        };
        ui.nav_scroll_changed(title, previous)
    }

    pub fn scrolls(&self, ui: &Ui, previous: u32) -> bool {
        self.media.as_ref().is_some_and(|m| {
            if ui.music_now_playing() {
                ui.music_playing_index().is_some_and(|i| {
                    ui.music_scroll_changed(m.queue.caption(&m.player, i, &mut [0; 261]), previous)
                })
            } else if m.player.visible && m.player.status_row(ui).is_none() {
                let index = ui.music_index();
                let mut buffer = [0; Folders::LABEL_BYTES];
                ui.music_scroll_changed(m.player.display_row(index, &mut buffer), previous)
            } else {
                false
            }
        })
    }

    fn retaining(&mut self, ui: &Ui, frame: &mut Framebuffer) -> bool {
        let pending = ui.music_list_open()
            && self
                .media
                .as_ref()
                .is_some_and(|m| m.player.visible && m.player.listing_pending(ui));
        self.reading.retain(ui, frame, pending)
    }
    pub fn render(&mut self, ui: &Ui, frame: &mut Framebuffer, service: &mut dyn FnMut()) {
        if self.retaining(ui, frame) {
            return;
        }
        if !ui.music_open() {
            #[cfg(all(target_os = "none", feature = "split-player"))]
            if self.render_screen(ui, frame) {
                return;
            }
            ui.render(frame);
            return;
        }

        // Throughput failures from the virtual player's polled decoder.

        let media = self.media.as_ref().map(|m| (&m.player, &m.queue));
        render_music(ui, frame, media, service);
    }
    pub fn input(&mut self, ui: &mut Ui, event: Event, now: u64) -> bool {
        if (ui.music_open() || event == Event::Stop)
            && let Some(m) = self.media.as_mut()
        {
            let playing = ui.music_playing_index();
            let was_now_playing = ui.music_now_playing();
            if event == Event::Select && !ui.asleep() && !was_now_playing {
                let i = ui.music_index();
                let same = playing.zip(m.player.entry(i)).is_some_and(|(p, entry)| {
                    entry.first_cluster() != 0
                        && m.queue.key(&m.player, p) == (entry.first_cluster(), entry.size)
                });
                ui.set_music_active_index(same.then_some(i));
            }
            // Keep feeding TX inside the sort, including on nested Back.

            let (transport, volume) = (ui.transport(), ui.music_volume());
            m.player.note_input_time(now, event);
            let outcome = m.player.input_serviced(ui, event, &mut || {
                if m.native.busy() {
                    m.native
                        .service(false, transport == Some(Transport::Paused), volume);
                }
            });
            if self.internal != ui.music_internal() {
                self.internal = ui.music_internal();
                self.switching_source = true;
                m.track = None;
                if m.native.busy() {
                    m.native.service(true, false, ui.music_volume());
                }
                self.schedule_mount(ui, now);
                return true;
            }
            match outcome {
                Service::Remount => self.schedule_mount(ui, now),
                Service::Flush => {
                    if matches!(m.player.request, Some(MusicCommand::Start(_))) {
                        // Keep the selected level through Stop and standby. The
                        // codec still ramps up from mute on every new stream.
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
    pub fn opened(&mut self, ui: &mut Ui, now: u64) {
        self.preloading = false;
        if self.media.as_ref().is_none_or(|m| m.volume.is_none()) {
            self.schedule_mount(ui, now);
        }
    }

    fn schedule_mount(&mut self, ui: &mut Ui, now: u64) {
        if self.session.blocked() {
            ui.set_card_status(Directory::Unavailable);
        } else {
            // Tools releases SD before switching clocks. Returning to Player must
            // still schedule the same-card mount without discarding the cursor.
            self.due = Some(now + 20000);
            if !self.native_remount {
                ui.set_card_status(Directory::Reading);
            }
        }
    }
    pub fn audio_released(&self) -> bool {
        self.media
            .as_ref()
            .is_none_or(|m| m.native.audio_released())
            && super::native::audio_idle()
    }

    #[inline(never)]
    pub fn close(&mut self, ui: &mut Ui, status: Directory) -> bool {
        if self.native_busy()
            || !(self.session.owns(SessionMode::Control)
                || self.session.owns(SessionMode::Music)
                || self.session.owns(SessionMode::SdRemount))
        {
            return false;
        }
        if !self.peq_quiesce() {
            return false;
        }
        self.peq_mount_changed();
        self.due = None;
        self.native_remount = false;
        if let Some(m) = self.media.as_mut() {
            let retired = m.volume.take().is_none() || shutdown_card(m.native_card).is_ok();
            m.track = None;
            m.player.reset(
                ui,
                if retired {
                    status
                } else {
                    Directory::Unavailable
                },
            );
            if !retired {
                self.session.release(false);
                return false;
            }
        }
        self.session.release(true);
        true
    }
    pub fn prepare_usb_overlay(&mut self) {
        if let Some(media) = self.media.as_mut() {
            media.arena.restart_incomplete_probe();
        }
    }

    #[inline(never)]
    fn ensure_media<'a>(
        media: &'a mut Option<&'static mut Media>,
        catalog_ready: bool,
    ) -> &'a mut Media {
        media.get_or_insert_with(|| {
            // SAFETY: player.ld provides aligned, writable scratch after the MSP.
            #[expect(unsafe_code)]
            unsafe extern "C" {
                static mut __scratch: [u32; SCRATCH / size_of::<u32>()];
            }

            // SAFETY: initialized once after RX64 proof. The decoder DMA uses its own arena.
            #[expect(unsafe_code)]
            unsafe {
                let base = (&raw mut __scratch).cast::<u8>();
                let ptr = base.add(MEDIA_BASE).cast::<Media>();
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

                {
                    fields!(
                        Media,
                        arena,
                        track,
                        native,
                        native_card,
                        queue,
                        stage,
                        volume,
                        player
                    );
                    (&raw mut (*ptr).native).write(Player::new());
                    let card = base.cast::<NativeCard>();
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
                    back,
                    catalog_origin,
                    restore_first,
                    page,
                    work,
                    visible,
                    request,
                    metadata,
                    scan,
                    index,
                    pages,
                    mount,
                    cache,
                    edge
                );
                fields!(
                    Folder,
                    path,
                    entries,
                    aliases,
                    captions,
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
                // Pages contains only integer keys, zero ranks and repr(u8)
                // listings whose zero discriminant is the unit variant Empty.
                (&raw mut (*player).pages).write_bytes(0, 1);
                (&raw mut (*player).cache).write(Folders::EMPTY_CACHE);
                let page = &raw mut (*player).page;
                (&raw mut (*page).path.place).write(FolderPlace::ROOT);
                (&raw mut (*page).path.depth).write(0);
                for i in 0..MAX_DEPTH {
                    (&raw mut (*page).path.parents[i]).write(FolderPlace::ROOT);
                }
                for i in 0..PAGE_ENTRIES {
                    (&raw mut (*page).entries[i]).write(None);
                }
                (&raw mut (*page).captions).write_bytes(0, 1);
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
                (&raw mut (*player).back).write(Folders::EMPTY_BACK);
                (&raw mut (*player).catalog_origin).write(None);
                (&raw mut (*player).restore_first).write(0);
                (&raw mut (*player).visible).write(false);
                (&raw mut (*player).request).write(None);
                (&raw mut (*player).metadata).write(false);
                // Linker-owned, exclusive for the lifetime of the single Media.
                let catalog = if catalog_ready {
                    CatalogStorage::attach(&mut *(&raw mut __catalog_start).cast())
                } else {
                    CatalogStorage::EMPTY
                };
                (&raw mut (*player).mount).write(catalog);
                opendac_board::library::CatalogScan::init_empty(&raw mut (*player).scan);
                (&raw mut (*player).index).write(opendac_board::library::Compact::EMPTY);
                (&raw mut (*player).edge).write(Folders::EMPTY_EDGE);
                &mut *ptr
            }
        })
    }

    #[inline(never)]
    fn mount(&mut self, ui: &mut Ui) -> Result<(), sd::Error> {
        let switching = core::mem::take(&mut self.switching_source);
        let resume = core::mem::take(&mut self.native_remount) && !switching;

        if (!resume && !self.close(ui, Directory::Missing))
            || !self.session.acquire(SessionMode::SdRemount)
        {
            return Err(sd::Error::Invalidated);
        }
        self.metrics = [1, 0, 0, 0];
        let catalog_ready = self.media.is_none() && self.arena_ready();
        let m = Self::ensure_media(&mut self.media, catalog_ready);
        if self.internal {
            let device = internal::Internal::probe(&mut self.metrics).ok_or(sd::Error::Removed)?;
            *m.native_card.borrow_mut() = Some(storage::Source::Internal(device));
            self.metrics[0] = 3;
            self.metrics[1] = opendac_board::emmc::USER_END - opendac_board::emmc::USER_START;
        } else {
            // HW 1.0.0 hands off GPIO0.11 as a GPIO input, high when empty.
            if !inserted() {
                return Err(sd::Error::Removed);
            }
            let mut host = Controller::new(Bus::new());
            host.require_checked_retirement();

            let prepared = if resume {
                host.prepare_same_card()
            } else {
                host.prepare()
            };

            prepared.inspect_err(|_| {
                self.metrics[3] = host.registers().command;
                if host.retirement_failed() {
                    self.session.release(false);
                }
            })?;
            self.metrics[0] = 2;
            let mut card =
                OwnedCard::init_owned(host, sd::NATIVE_LIMITS).map_err(|(e, mut host)| {
                    self.metrics[3] = host.registers().command;
                    if host.power_off_checked().is_err() {
                        self.session.release(false);
                    }
                    e
                })?;
            if let Err(error) = card.start_removable() {
                if card.into_host().power_off_checked().is_err() {
                    self.session.release(false);
                }
                return Err(error);
            }
            self.metrics[0] = 3;
            self.metrics[1] = card.sectors() as u32;

            install_card(m.native_card, card);
        }
        Volume::mount_into(
            Disk {
                card: m.native_card,
                browsing: core::cell::Cell::new(false),
                playback_sd_peak: core::cell::Cell::new(u32::MAX),
                playback_sd_start: core::cell::Cell::new(u32::MAX),
            },
            &mut m.volume,
        )
        .map_err(|(e, disk)| {
            if shutdown_card(disk.card).is_err() {
                self.session.release(false);
            }
            match e {
                fat::Error::Device(sd::StreamingError::Sd(e)) => e,
                _ => sd::Error::UnsupportedCard,
            }
        })?;
        self.session.mounted();
        self.metrics[0] = 4;

        if !resume {
            m.player.reset(
                ui,
                Directory::Loaded {
                    folders: 0,
                    tracks: 0,
                },
            );
        }

        self.peq_mount_changed();
        Ok(())
    }
    #[inline(never)]
    pub fn poll(&mut self, ui: &mut Ui, now: u64, audio_ready: bool) -> bool {
        if !self.session.owns(SessionMode::Music) && !self.session.owns(SessionMode::Control) {
            return false;
        }
        if self.peq.as_ref().is_some_and(|peq| peq.auxiliary_open()) {
            if !ui.music_open() && self.due.is_none() {
                return false;
            }
            if !self.peq_quiesce() {
                return true;
            }
        }
        self.rebuild |= ui.take_rebuild_library();
        // Home is already interactive, USB enumeration has had a chance to
        // finish and the startup RAM proof passed. Try only once per boot.
        let preload = self.media.is_none()
            && self.due.is_none()
            && !self.internal
            && now >= 500_000
            && ui.music_selected()
            && !ui.music_open()
            && !ui.asleep()
            && inserted();
        if preload {
            self.due = Some(now);
        }
        if self.due.is_some_and(|t| now >= t) {
            if self.native_busy() {
                self.due = Some(now + 20_000);
                return false;
            }
            self.due = None;
            self.preloading = preload;
            if (ui.music_open() || preload)
                && let Err(e) = self.mount(ui)
            {
                self.metrics[2] = match e {
                    _ if self.metrics[0] >= 0x100 => self.metrics[2],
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

                let status = match e {
                    sd::Error::Removed => Directory::Missing,
                    sd::Error::UnsupportedCard | sd::Error::InvalidCsd => Directory::Unavailable,
                    _ => Directory::Unreadable,
                };
                if !self.close(ui, status) {
                    ui.set_card_status(Directory::Unavailable);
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
        if let Err(e) = v.check_media() {
            let status = if matches!(
                e,
                fat::Error::Device(sd::StreamingError::Sd(sd::Error::Removed))
            ) || !self.internal && !playback::same_insertion()
            {
                Directory::Missing
            } else {
                Directory::Unreadable
            };
            self.close(ui, status);
            return true;
        }

        if !ui.music_playback_open() {
            return false;
        }
        if self.preloading && !self.rebuild {
            if m.player.preload_catalog(v, &mut m.stage).is_err() {
                self.close(ui, Directory::Unreadable);
                return true;
            }
            return false;
        }
        if self.rebuild
            && !self.internal
            && !m.player.visible
            && m.track.is_none()
            && ui.music_playing_index().is_none()
            && !m.native.busy()
        {
            self.rebuild = false;
            self.preloading = false;
            m.player.rebuild_library();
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
                    let (first, size) = m.queue.key(&m.player, i);
                    if m.queue.catalog {
                        match m.player.check_cached_start(v, &mut m.stage, first, size) {
                            None => {
                                m.player.request = Some(cmd);
                                return false;
                            }
                            Some(false) => {
                                ui.music_status(Transport::Failed);
                                return true;
                            }
                            Some(true) => {}
                        }
                    }
                    m.track = v
                        .file_cursor(Entry::from_file(first, size))
                        .ok()
                        .map(Track::new);
                    if m.track.is_none() {
                        ui.music_status(Transport::Failed);
                    }
                }
                MusicCommand::Stop => m.track = None,
                _ => {}
            }
        }
        if m.track.is_some() {
            if ui.transport() == Some(Transport::Playing) && m.poll_track_format().is_err() {
                m.track = None;
                ui.music_status(Transport::Failed);
                return true;
            }
            return false;
        }
        if !ui.music_open() && (ui.music_playing_index().is_some() || m.player.visible) {
            return false;
        }
        if ui.music_playing_index().is_some() {
            return m.player.poll_browse(v, ui, &mut m.stage, &mut || {});
        }
        m.player.set_poll_time(now);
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

#[path = "mp3.rs"]
mod mp3;

#[path = "media/internal.rs"]
pub(crate) mod internal;

// The foreground scheduler integrates the adapter with the PEQ UI.
#[allow(dead_code)]
#[path = "media/peq_store.rs"]
pub(crate) mod peq_store;

#[path = "media/equalizer.rs"]
pub(crate) mod equalizer;

#[path = "media/preferences.rs"]
pub(crate) mod preferences;
#[path = "media/storage.rs"]
mod storage;
pub use storage::status;
pub(crate) use storage::{Bus, ticks};
use storage::{Disk, DiskError, NativeCard, Volume, inserted, install_card, shutdown_card};

#[path = "media/playback.rs"]
mod playback;
use playback::FlacArena;
#[cfg(feature = "bench-gain")]
use playback::native_stop;

#[path = "media/discovery.rs"]
#[allow(
    dead_code,
    reason = "scheduler integration consumes the foreground PEQ adapter"
)]
pub(crate) mod discovery;
