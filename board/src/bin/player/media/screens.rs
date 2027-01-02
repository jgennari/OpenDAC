//! Foreground-only playback screens. The slot owns the window. No entry
//! address is stored and the only callback is synchronous audio service.
#![allow(unsafe_code)]
use super::{Framebuffer, SessionMode, Slot, Ui, peq_store, ticks};
use opendac::playback_store::{BASE, BYTES, DIRECTORY, ENTRY, EXTENT, OFFSET, Screen};
use opendac::ui::{EqSnapshot, SettingsSnapshot};
use opendac_board::{emmc::app_slot::PrimarySlot, preferences::peq::Error};

#[used]
#[unsafe(link_section = ".play_store")]
static STORE: [u8; BYTES] = *include_bytes!("../../../../../target/signal-overlay/play_store");
static INDEX: [u8; DIRECTORY] = *include_bytes!("../../../../../target/signal-overlay/directory");

#[derive(Default)]
pub(super) struct Window {
    ready: Option<Screen>,
    pub(super) report: [u32; 6],
}

extern "C" fn service(context: u32) {
    // SAFETY: call() keeps this mutable reference live through return.
    unsafe { (&mut *(context as *mut &mut dyn FnMut()))() }
}

impl Slot {
    #[inline(never)]
    fn replace_screen(&mut self, screen: Screen, ui: &Ui) -> bool {
        // Revoke before any attempted write. A failed load cannot republish
        // either the previous module or the partially written replacement.
        self.window.ready = None;
        let start = ticks();
        let len = screen.length(&INDEX);
        let result = peq_store::with_sd_transaction(self, ui, |internal, admit, _| {
            if !(34..=EXTENT).contains(&len) || !admit.get() {
                return Err(Error::Storage);
            }
            // SAFETY: split layout only, synchronous foreground owns this
            // whole window. No module or IRQ can run here while loading.
            let window = unsafe { &mut *(BASE as *mut [u8; EXTENT]) };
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
        });
        let elapsed = start.wrapping_sub(ticks()) & 0xffffff;
        let report = &mut self.window.report;
        report[3] = elapsed;
        report[4] = 0;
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
        if !self.session.owns(SessionMode::Music) || self.native_fault != 0 {
            return false;
        }
        if self.window.ready != Some(screen) && !self.replace_screen(screen, ui) {
            return false;
        }
        // SAFETY: render_screen selects the matching build-paired type.
        // Service cannot enter the screen scheduler. All borrows end here.
        type Render = unsafe extern "C" fn(*const (), *mut Framebuffer, extern "C" fn(u32), u32);
        let mut pump = || self.native_audio(ui, false);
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
                ui.render_hold_preview_serviced(frame, &mut || self.native_audio(ui, false));
                return true;
            }
        }
        false
    }
}
