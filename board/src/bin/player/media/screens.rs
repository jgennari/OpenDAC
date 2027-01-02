//! Foreground-only playback screens. The slot owns the window. No entry
//! address is stored and the only callback is synchronous audio service.
#![allow(unsafe_code)]
use super::{Framebuffer, SessionMode, Slot, Ui, peq_store, ticks};
use opendac::playback_store::{BASE, BYTES, CACHE, DIRECTORY, ENTRY, EXTENT, OFFSET, RUN, Screen};
use opendac::ui::{EqSnapshot, SettingsSnapshot};
use opendac_board::{emmc::app_slot::PrimarySlot, preferences::peq::Error};

#[used]
#[unsafe(link_section = ".play_store")]
static STORE: [u8; BYTES] = *include_bytes!("../../../../../target/signal-overlay/play_store");
static INDEX: [u8; DIRECTORY] = *include_bytes!("../../../../../target/signal-overlay/directory");

#[derive(Default)]
pub(super) struct Window {
    pub(super) qualified: bool,
    ready: Option<Screen>,
    staged: bool,
    pub(super) report: [u32; 6],
}

extern "C" fn service(context: u32) {
    // SAFETY: call() keeps this mutable reference live through return.
    unsafe { (&mut *(context as *mut &mut dyn FnMut()))() }
}

// Two data-only copies for internal playback. Both execute exclusively
// at BASE after copying and rechecking. SD demand loads write only the execution prefix.

impl Window {
    #[inline(never)]
    pub(super) fn stage(
        &mut self,
        device: &mut opendac_board::emmc::Emmc<super::Bus>,
    ) -> Result<(), opendac_board::emmc::app_slot::Error> {
        self.staged = false;
        self.ready = None;
        self.report = [0; 6];
        // SAFETY: the exclusive mount transaction precedes FAT and playback.
        let bytes = unsafe { &mut *(BASE as *mut [u8; EXTENT]) };
        let cache = &mut bytes[RUN..];
        let mut slot = PrimarySlot::verify(
            device,
            crate::dynamic::HEADER,
            (&mut cache[..512]).try_into().unwrap(),
        )?;
        for (screen, dst) in Screen::ALL.into_iter().zip(cache.chunks_exact_mut(CACHE)) {
            let len = screen.length(&INDEX);
            if !(34..=CACHE).contains(&len) {
                return Ok(());
            }
            let first = (OFFSET + screen.offset()) / 512;
            for (i, sector) in dst
                .chunks_exact_mut(512)
                .take(len.div_ceil(512))
                .enumerate()
            {
                slot.read_sector((first + i) as u32, sector.try_into().unwrap())?;
            }
            if !screen.matches(&INDEX, &dst[..len], || {}) {
                return Ok(());
            }
        }
        self.staged = true;
        Ok(())
    }
}

impl Slot {
    // Run after the startup proof and before mounting any user volume.
    // Failure disables the cached path without preventing normal startup.
    #[inline(never)]
    pub(super) fn preload_screens(&mut self) {
        if !self.session.acquire(SessionMode::Screens) {
            return;
        }
        let retired = match opendac_board::emmc::Emmc::open_tools(super::Bus::new()) {
            Ok(mut device) => {
                let _ = self.window.stage(&mut device);
                device.release()
            }
            Err(retired) => retired,
        };
        self.window.staged &= retired;
        self.session.release(retired);
    }

    fn screen_service(&mut self, ui: &Ui) {
        if self.running {
            self.native_audio(ui, false);
        }
    }

    #[inline(never)]
    fn restore_screen(&mut self, screen: Screen, ui: &Ui) -> Result<(), peq_store::AccessError> {
        let len = screen.length(&INDEX);
        let paused = ui.transport() == Some(super::Transport::Paused);
        if !self.window.staged
            || self.running
                && !self
                    .media
                    .as_ref()
                    .is_some_and(|m| m.native.can_browse(paused))
        {
            return Err(peq_store::AccessError::Busy);
        }
        // SAFETY: stage() checked both lengths. The source does not overlap
        // the executable prefix. The service callback never enters the UI.
        let bytes = unsafe { &mut *(BASE as *mut [u8; EXTENT]) };
        let (run, cache) = bytes.split_at_mut(RUN);
        let src = &cache[(screen as usize - 1) * CACHE..][..len];
        for (out, input) in run[..len].chunks_mut(512).zip(src.chunks(512)) {
            out.copy_from_slice(input);
            self.screen_service(ui);
        }
        unsafe { core::arch::asm!("dsb sy", options(nostack)) };
        if !screen.matches(&INDEX, &run[..len], || self.screen_service(ui)) {
            // The other staged image can still be checked independently.
            return Err(peq_store::AccessError::Store(Error::Storage));
        }
        Ok(())
    }

    #[inline(never)]
    fn replace_screen(&mut self, screen: Screen, ui: &Ui) -> bool {
        // Revoke before any attempted write. A failed load cannot republish
        // either the previous module or the partially written replacement.
        self.window.ready = None;
        let start = ticks();
        let len = screen.length(&INDEX);
        let result = if self.window.staged || self.internal || !self.running {
            self.restore_screen(screen, ui)
        } else {
            self.window.staged = false;
            peq_store::with_sd_transaction(self, ui, |internal, admit, _| {
                if !(34..=CACHE).contains(&len) || !admit.get() {
                    return Err(Error::Storage);
                }
                // SAFETY: split layout only, synchronous foreground owns this
                // whole window. No module or IRQ can run here while loading.
                let window = unsafe { &mut *(BASE as *mut [u8; RUN]) };
                let mut slot = PrimarySlot::verify(
                    &mut internal.device,
                    crate::dynamic::HEADER,
                    (&mut window[..512]).try_into().unwrap(),
                )
                .map_err(|_| Error::Storage)?;
                let sector = (OFFSET + screen.offset()) / 512;
                for (i, chunk) in window
                    .chunks_exact_mut(512)
                    .take(len.div_ceil(512))
                    .enumerate()
                {
                    slot.checkpoint();
                    if !admit.get() {
                        return Err(Error::Storage);
                    }
                    slot.read_sector((sector + i) as u32, chunk.try_into().unwrap())
                        .map_err(|_| Error::Storage)?;
                }
                unsafe { core::arch::asm!("dsb sy", options(nostack)) };
                if !screen.matches(&INDEX, &window[..len], || slot.checkpoint()) || !admit.get() {
                    return Err(Error::Storage);
                }
                Ok(())
            })
        };
        let elapsed = start.wrapping_sub(ticks()) & 0xffffff;
        let report = &mut self.window.report;
        *report = [0, 0, 0, elapsed, 0, 0];
        if let Err(reason) = result {
            report[5] = match reason {
                peq_store::AccessError::Busy => 1,
                peq_store::AccessError::Store(_) => 2,
                peq_store::AccessError::Retire => 3,
            };
            return false;
        }
        // Publish only after storage retirement and instruction synchronization.
        unsafe { core::arch::asm!("dsb sy", "isb sy", options(nostack)) };
        self.window.ready = Some(screen);
        *report = [
            screen as u32,
            len as u32,
            screen.checksum(&INDEX),
            elapsed,
            1,
            0,
        ];
        true
    }

    #[inline(never)]
    fn call(&mut self, screen: Screen, input: *const (), ui: &Ui, frame: &mut Framebuffer) -> bool {
        if !self.window.qualified || self.session.blocked() || self.native_fault != 0 {
            return false;
        }
        if self.window.ready != Some(screen) && !self.replace_screen(screen, ui) {
            return false;
        }
        // SAFETY: render_screen selects the matching build-paired type.
        // Service cannot enter the screen scheduler. All borrows end here.
        type Render = unsafe extern "C" fn(*const (), *mut Framebuffer, extern "C" fn(u32), u32);
        let mut pump = || self.screen_service(ui);
        let mut callback: &mut dyn FnMut() = &mut pump;
        unsafe {
            let render: Render = core::mem::transmute(BASE + ENTRY);
            render(
                input,
                frame,
                service,
                (&mut callback as *mut &mut dyn FnMut()) as u32,
            );
        }
        true
    }

    #[inline(never)]
    pub(super) fn render_screen(&mut self, ui: &Ui, frame: &mut Framebuffer) -> bool {
        if let Some(input) = SettingsSnapshot::capture(ui) {
            return self.call(
                Screen::Settings,
                core::ptr::from_ref(&input).cast(),
                ui,
                frame,
            );
        }
        if let Some(input) = EqSnapshot::capture(ui) {
            if self.call(Screen::Eq, core::ptr::from_ref(&input).cast(), ui, frame) {
                ui.render_hold_preview_serviced(frame, &mut || self.screen_service(ui));
                return true;
            }
        }
        false
    }
}
