use super::*;

pub(super) fn same_insertion() -> bool {
    // Mount enabled GPIO0.11's masked removal-edge latch. Read it
    // without clearing so a quick remove/reinsert invalidates saved paths.
    inserted() && {
        // SAFETY: GPIO0 raw interrupt status is aligned and read-only.
        #[expect(unsafe_code)]
        unsafe {
            (opendac_board::registers::GPIO0_RAW_INT_STATUS as *const u32).read_volatile()
                & (1 << 11)
                == 0
        }
    }
}

fn publish_format(ui: &mut Ui, plan: TrackPlan) {
    ui.set_music_format(match plan {
        TrackPlan::Wav(_) => MusicFormat::WavPcm16Stereo48k,
        TrackPlan::Compressed(plan, _) => plan.music_format(),
        TrackPlan::Tool(_) => unreachable!(),
    });
}

pub(super) fn probe_read(
    v: &mut Volume,
    file: &mut FileCursor,
    offset: u64,
    dst: &mut [u8],
) -> Result<FileStep, fat::Error<DiskError>> {
    match v.poll_file(file, offset, dst) {
        Err(fat::Error::Device(sd::StreamingError::Pending)) => Ok(FileStep::Pending),
        result => result,
    }
}

impl Media {
    fn successor(&mut self, ui: &Ui) -> Result<(), ()> {
        if !self.native.probing {
            let i = ui.music_successor().ok_or(())?;
            let disk = self.volume.as_mut().ok_or(())?;
            // A decoder can finish with a speculative SD transaction in flight.
            match self
                .native_card
                .borrow_mut()
                .as_mut()
                .ok_or(())?
                .retire_read()
            {
                Err(sd::StreamingError::Pending) => return Ok(()),
                Err(_) => return Err(()),
                Ok(()) => {}
            }
            let (first, size) = self.queue.key(&self.player, i);
            if self.queue.catalog {
                match self
                    .player
                    .check_cached_start(disk, &mut self.stage, first, size)
                {
                    None => return Ok(()),
                    Some(false) => return Err(()),
                    Some(true) => {}
                }
            }
            let file = disk
                .file_cursor(Entry::from_file(first, size))
                .map_err(|_| ())?;
            self.track = Some(Track::new(file));
            self.native.probing = true;
        }
        self.poll_track_format()?;
        if let Some(plan) = self.track.as_ref().and_then(|t| t.native) {
            self.native.chain(plan);
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn poll_track_format(&mut self) -> Result<(), ()> {
        let v = self.volume.as_mut().ok_or(())?;
        let t = self.track.as_mut().ok_or(())?;

        if t.native.is_some() {
            return Ok(());
        }

        if !t.format_checked {
            let FileStep::Read(n) =
                probe_read(v, &mut t.file, 0, &mut self.stage[..42]).map_err(|_| ())?
            else {
                return Ok(());
            };
            t.format_checked = true;
            if self.stage[..n].starts_with(b"fLaC") {
                let info = opendac_board::flac::StreamInfo::parse(&self.stage[..n]).ok_or(())?;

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
            }

            {
                t.mp3_admission = mp3::Admission::new(&self.stage[..n], t.file.byte_len() as u32);
                if t.mp3_admission.is_some() {
                    return Ok(());
                }
            }
        }

        if let Some(admission) = &mut t.mp3_admission {
            if let Some((plan, frames)) = admission.poll(v, &mut t.file, &mut self.stage)? {
                t.native = Some(TrackPlan::Compressed(plan, frames));
                t.mp3_admission = None;
            }
            return Ok(());
        }

        {
            if let Some(range) = t
                .header
                .poll(t.file.byte_len(), |offset, dst| {
                    match probe_read(v, &mut t.file, offset, dst)? {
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
    }
}

// SAFETY: player.ld provides these aligned codec partition boundaries.
#[expect(unsafe_code)]
unsafe extern "C" {
    static mut __flac_frame: u32;
    static __flac_ring: u32;
    static mut __flac_fat: u32;
    static __flac_end: u32;
}

pub(super) struct FlacArena {
    words: usize,
    checking: bool,
    failed: bool,
}

const fn size_in_words() -> usize {
    (opendac::nano_layout::CODEC_FRAME_BYTES as usize
        + opendac::nano_layout::COMPRESSED_RING_BYTES as usize
        + opendac::nano_layout::FAT_BYTES as usize)
        / 4
}

impl FlacArena {
    pub(super) const EMPTY: Self = Self {
        words: 0,
        checking: false,
        failed: false,
    };

    pub(super) fn restart_incomplete_probe(&mut self) {
        if !self.failed && self.words != size_in_words() {
            *self = Self::EMPTY;
        }
    }

    // Run on the first compressed track start, in foreground slices. Distinct patterns
    // across the entire allocation detect readable aliases between banks.
    // The native bench profile requires exclusive CPU ownership at handoff.
    #[inline(never)]
    fn poll(&mut self) -> Result<bool, ()> {
        const FRAME: usize = size_of::<opendac_board::flac::Workspace>();
        const RING: usize = opendac::nano_layout::COMPRESSED_RING_BYTES as usize;
        const FAT: usize = 2 * 1024;
        const WORDS: usize = size_in_words();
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
        // Keep each slice short enough to return promptly to USB polling.
        let batch = 512;
        let end = (self.words + batch).min(WORDS);
        for i in self.words..end {
            let pattern = 0x6c61_4300 ^ i as u32;
            // SAFETY: raw accesses to the linker-owned, checked allocation.
            // No typed reference exists until all words have been initialized.
            #[expect(unsafe_code)]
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

fn poll_native_input(native: &mut Player, disk: &mut Volume, track: &mut Track, cap: u32) {
    let fat = (&raw mut __flac_fat).cast::<fat::FatLinkCache>();
    // SAFETY: exclusive native file polling owns this cache after
    // initialization by native_start.
    #[expect(unsafe_code)]
    let fat = unsafe { &mut *fat };
    let budget = native.input_budget().min(cap);
    disk.device().playback_sd_peak.set(0);
    let start = ticks();
    // Drain the SD FIFO and publish CAL input in the same slice, including
    // when only the mailbox makes progress. Bound the slice for controls and USB.
    for _ in 0..32 {
        if !native.input(|offset, dst| {
            native_file(disk, &mut track.file, offset.into(), dst, fat)
                .map(|count| count.unwrap_or(0))
        }) {
            break;
        }
        if start.wrapping_sub(ticks()) & 0xffffff >= budget {
            break;
        }
    }
    native.note_sd_peak(disk.device().playback_sd_peak.replace(u32::MAX));
}

impl super::Media {
    pub(super) fn peq_write_admitted(&self, ui: &Ui) -> bool {
        let paused = ui.transport() == Some(Transport::Paused);
        self.native.can_browse(paused)
            && !native_stop(ui, self.player.request)
            && !self.native.track_end
            && self.native.peq_write_reserve(paused)
            && same_insertion()
            && self
                .volume
                .as_ref()
                .is_some_and(|disk| !disk.device().internal() && !disk.device().browsing.get())
            && self.track.is_some()
    }

    // The outer loop owns stop handling, successor handoff, USB and
    // retirement. During an Internal transfer we only service the current
    // track and its renderer. In particular, this cannot reset SDMMC0.
    pub(super) fn peq_write_pump(&mut self, paused: bool, volume: u8) -> bool {
        if !same_insertion() || self.native.status()[0] != 2 {
            return false;
        }
        self.native.service(false, paused, volume);
        if self.native.status()[0] != 2 {
            return false;
        }
        if !paused
            && !self.native.track_end
            && let (Some(disk), Some(track)) = (&mut self.volume, &mut self.track)
        {
            // Return to the eMMC command before its next FIFO deadline.
            poll_native_input(&mut self.native, disk, track, 80 * 48);
        }
        !self.native.track_end
    }
}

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

fn native_browse(
    disk: &mut Volume,
    folders: &mut Folders,
    ui: &mut Ui,
    stage: &mut [u8; 512],
    native: &mut Player,
    paused: bool,
) -> (bool, bool) {
    let volume = ui.music_volume();
    let eligible = ui.music_open() && !ui.music_now_playing() && native.can_discover(paused);
    let pending = || {
        disk.device()
            .card
            .borrow()
            .as_ref()
            .and_then(storage::Source::pending_lba)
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

pub(super) fn native_stop(ui: &Ui, request: Option<MusicCommand>) -> bool {
    !ui.music_playback_open()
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

    pub fn native_peaks(&mut self) -> [u16; 2] {
        self.media
            .as_mut()
            .map_or([0; 2], |m| m.native.take_peaks())
    }

    pub fn native_cal_stack_watermark(&self) -> u16 {
        self.media
            .as_ref()
            .map_or(0, |m| m.native.cal_stack_watermark())
    }

    pub fn overlay_profile(&self) -> [u32; 6] {
        #[cfg(all(target_os = "none", feature = "split-player"))]
        if self.session.owns(SessionMode::Music) {
            return self.window.report;
        }
        self.media.as_ref().map_or([0; 6], |m| m.native.overlay)
    }

    pub fn native_profile(&self) -> [u32; 4] {
        self.media
            .as_ref()
            .map_or([u32::MAX; 4], |m| m.native.profile())
    }

    pub fn native_set_peq(&mut self, request: crate::native::PeqRequest) -> bool {
        self.media
            .as_mut()
            .is_some_and(|media| media.native.set_peq(request))
    }

    pub fn native_peq_status(&self) -> crate::native::PeqStatus {
        self.media
            .as_ref()
            .map_or_else(crate::native::PeqStatus::default, |media| {
                media.native.peq_status()
            })
    }

    pub fn native_peq_profile(&self) -> [u32; 14] {
        self.media
            .as_ref()
            .map_or([0; 14], |media| media.native.peq_profile())
    }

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

    pub fn native_quarantined(&self) -> bool {
        self.session.blocked()
            || self
                .media
                .as_ref()
                .is_some_and(|m| m.native.status()[0] == 6)
    }

    pub fn native_busy(&self) -> bool {
        self.media.as_ref().is_some_and(|m| m.native.busy())
    }

    #[inline(never)]
    pub fn native_start(&mut self, ui: &mut Ui, now: u64) -> bool {
        if !self.session.owns(SessionMode::Music)
            || self.running
            || now < self.start_at
            || ui.transport() != Some(Transport::Playing)
        {
            return false;
        }
        if !self.peq_quiesce() {
            return false;
        }
        let Some(m) = self.media.as_mut() else {
            return false;
        };
        let Some(plan) = m.track.as_ref().and_then(|t| t.native) else {
            return false;
        };
        if matches!(
            self.arena,
            Some(Err(highram::Failure::Readback | highram::Failure::Restore))
        ) {
            m.track = None;
            ui.music_status(Transport::Failed);
            return false;
        }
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
        // SAFETY: Music owns the verified arena until native teardown and
        // checked SD retirement. USB must acquire the same owner first.
        #[expect(unsafe_code)]
        let started = unsafe {
            m.native.start(
                scratch,
                plan,
                self.native_output_mode,
                ui.music_successor().is_some(),
            )
        };
        match started {
            Ok(()) => {
                let fat = (&raw mut __flac_fat).cast::<fat::FatLinkCache>();
                // SAFETY: the initialized FAT cache is disjoint from native DMA
                // scratch. Clear its keys because the cache belongs to this mount.
                #[expect(unsafe_code)]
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
            publish_format(ui, plan);
        } else {
            m.track = None;
            ui.music_status(Transport::Failed);
        }
        if m.native.status()[0] == 6 {
            self.abandon_arena();
        }
        self.running
    }

    pub fn native_tool_start(&mut self, signal: opendac::signal::Signal) -> Result<bool, u8> {
        if !self.peq_quiesce() {
            return Err(0xf2);
        }
        let catalog_ready = self.media.is_none() && self.arena_ready();
        let m = Self::ensure_media(&mut self.media, catalog_ready);
        self.native_fault = 0;
        let result = (|| {
            // No storage operation may overlap the APLL transition.
            if self.session.owns(SessionMode::Music) {
                let verified = shutdown_card_after_unmount(m);
                self.session.release(verified);
                if !verified {
                    return Err(0xf2);
                }
                self.native_remount = true;
            }
            if !self.session.acquire(SessionMode::LiveTools) {
                return Err(0xf2);
            }
            if !m.arena.poll().map_err(|_| 0xf0u8)? {
                self.session.release(true);
                return Ok(false);
            }
            let scratch = (&raw mut __flac_frame).cast::<Scratch>();
            // SAFETY: LiveTools owns the verified arena after SD retirement.
            #[expect(unsafe_code)]
            unsafe {
                m.native.start(
                    scratch,
                    TrackPlan::Tool(signal),
                    self.native_output_mode,
                    false,
                )
            }?;
            Ok(true)
        })();
        if let Err(fault) = result {
            self.native_fault = fault;
            if !m.native.busy() {
                if self.session.owns(SessionMode::LiveTools) {
                    self.session.release(fault != 0xe7);
                }
                return Err(fault);
            }
        }
        self.running = m.native.busy();
        if m.native.status()[0] == 6 {
            self.abandon_arena();
        }
        Ok(self.running)
    }

    pub fn release_native(&mut self) {
        let Some(m) = self.media.as_ref() else { return };
        if m.native.status()[0] == 6 {
            self.session.release(false);
        } else if m.volume.is_none() && !m.native.busy() {
            self.session.release(true);
        }
    }

    pub fn native_tool_audio(
        &mut self,
        ui: &Ui,
        signal: opendac::signal::Signal,
        stop: bool,
        capture: &mut dyn FnMut(),
    ) -> bool {
        let m = self.media.as_mut().unwrap();
        m.native.service_tool(
            signal,
            stop,
            ui.live_tool_paused(),
            ui.music_volume(),
            capture,
        );
        m.native.storage_idle();
        !m.native.failed()
    }

    #[inline(never)]
    pub fn native_audio(&mut self, ui: &Ui, stop: bool) {
        let m = self.media.as_mut().unwrap();
        m.native.service(
            stop || native_stop(ui, m.player.request),
            ui.transport() == Some(Transport::Paused),
            ui.music_volume(),
        );
    }

    #[inline(never)]
    pub fn native_service(&mut self, ui: &mut Ui, stop: bool) -> bool {
        let m = self.media.as_mut().unwrap();
        let removed =
            m.volume.as_ref().is_some_and(|v| !v.device().internal()) && !same_insertion();
        if removed {
            self.native_fault = 0xf1;
        }
        let stop = stop || self.native_fault != 0 || native_stop(ui, m.player.request);
        let paused = ui.transport() == Some(Transport::Paused);
        let volume = ui.music_volume();
        m.native.service(stop, paused, volume);
        if m.native.status()[0] == 7 {
            // The mount's detect latch stays armed until the following mount.
            if !self.session.blocked() && shutdown_card_after_unmount(m) {
                m.native.storage_idle();
            } else {
                m.native.storage_failed();
            }
            if m.native.status()[0] == 6 {
                self.abandon_arena();
            }
            return false;
        }
        if !stop
            && m.native.status()[0] == 2
            && let (Some(disk), Some(track)) = (&mut m.volume, &mut m.track)
        {
            if let Some(peq) = self.peq.as_mut().filter(|peq| peq.playback_pending()) {
                let (dirty, failed) = peq.playback_poll(ui, disk, m.native.can_discover(paused));
                if failed {
                    self.native_fault = 0xf2;
                }
                return dirty;
            }
            if disk.device().browsing.get() {
                let (dirty, failed) =
                    native_browse(disk, &mut m.player, ui, &mut m.stage, &mut m.native, paused);
                if failed {
                    self.native_fault = 0xf2;
                }
                return dirty;
            }
            if !paused
                && let Some(plan) = track.native
                && m.native.crossed(plan)
            {
                ui.music_status(Transport::Finished);
                ui.take_music();
                publish_format(ui, plan);
                m.native.chaining = ui.music_successor().is_some();
                return true;
            }
            if m.native.track_end {
                if !paused && m.native.chaining && m.successor(ui).is_err() {
                    m.native.chaining = false;
                }
                return false;
            }
            poll_native_input(&mut m.native, disk, track, u32::MAX);
            if (!ui.music_open() || ui.music_now_playing())
                && let Some(peq) = self.peq.as_mut()
            {
                let (dirty, failed) = peq.playback_poll(ui, disk, m.native.can_discover(paused));
                if failed {
                    self.native_fault = 0xf2;
                }
                return dirty;
            }
            // An outstanding browser sector was handled above. Keep the
            // decoder fed while the player owns the display.
            if ui.music_now_playing() {
                return false;
            }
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

    pub fn native_finish(&mut self, ui: &mut Ui, now: u64) {
        if self.native_quarantined() {
            self.abandon_arena();
            self.running = false;
            self.restore_after_stop = None;
            ui.music_status(Transport::Failed);
            return;
        }
        self.peq_mount_changed();
        let m = self.media.as_mut().unwrap();
        if self.native_fault == 0xf1 {
            self.running = false;
            self.restore_after_stop = None;
            m.track = None;
            m.player.reset(ui, Directory::Missing);
        } else {
            if m.volume.is_none() && ui.music_open() {
                self.native_remount = true;
                self.due = Some(now + 20_000);
            }
            let failed = self.native_fault != 0 || m.native.status()[0] != 4;
            self.finish(ui, failed);
        }
    }

    pub fn native_can_refresh(&self, ui: &Ui) -> bool {
        self.media.as_ref().is_none_or(|m| {
            m.native
                .can_refresh(ui.transport() == Some(Transport::Paused))
        })
    }

    // A page layout can outlast the SD FIFO. Finish servicing the pending
    // sector before borrowing the foreground for a new frame.
    pub fn native_read_pending(&self) -> bool {
        self.media
            .as_ref()
            .and_then(|m| m.volume.as_ref())
            .is_some_and(|disk| {
                disk.device()
                    .card
                    .borrow()
                    .as_ref()
                    .and_then(storage::Source::pending_lba)
                    .is_some()
            })
    }

    pub fn native_render(&mut self, ui: &Ui, frame: &mut opendac::ui::Framebuffer, stop: bool) {
        if self.retaining(ui, frame) {
            return;
        }
        #[cfg(all(target_os = "none", feature = "split-player"))]
        if !stop && !ui.music_open() && self.render_screen(ui, frame) {
            return;
        }
        let m = self.media.as_mut().unwrap();
        if !ui.music_open() {
            ui.render_during_playback(frame, &mut || {
                m.native.service(
                    stop,
                    ui.transport() == Some(Transport::Paused),
                    ui.music_volume(),
                )
            });
            return;
        }
        let stop = stop || native_stop(ui, m.player.request);
        let paused = ui.transport() == Some(Transport::Paused);
        let volume = ui.music_volume();
        render_music(ui, frame, Some((&m.player, &m.queue)), &mut || {
            m.native.service(stop, paused, volume)
        });
    }

    pub fn finish(&mut self, ui: &mut Ui, failed: bool) {
        self.running = false;
        let restore = self.restore_after_stop.take();
        if let Some(m) = self.media.as_mut() {
            m.track = None;
            if let Some(i) = restore {
                m.queue.restore(&mut m.player, ui, i);
            }
            if failed {
                m.player.request = None;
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

fn shutdown_card_after_unmount(media: &mut Media) -> bool {
    media.volume = None;
    shutdown_card(media.native_card).is_ok()
}
