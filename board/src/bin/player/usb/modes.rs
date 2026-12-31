use super::*;
use opendac::nano_layout::{FileBanks, USB_BYTES};
use usb::{ERROR, STARTS, STOP};

use crate::session::SessionMode;
use opendac::ui::{UsbDacCause, UsbDacError, UsbStatus};

const PACKET_TIMEOUT: u8 = 90;

// DAC1 stop reasons. Zero means that no route attempt has ended.
const DAC_EXIT: u32 = 1;
const DAC_STREAM_ENDED: u32 = 2;
const DAC_TIMEOUT: u32 = 3;
const DAC_ROUTE_FAULT: u32 = 4;
const DAC_UNAVAILABLE: u32 = 5;

#[expect(unsafe_code)]
unsafe extern "C" {
    // SAFETY: only the UsbDac or UsbFile session can borrow this overlay.
    static mut __usb_work: [u32; USB_BYTES as usize / 4];
}

const _: () =
    assert!(size_of::<usb::Audio>() <= USB_BYTES as usize && align_of::<usb::Audio>() <= 32);

impl DeviceMenu {
    fn usb_selected(&self, mode: UsbMode) -> bool {
        self.menu.tools.ui.usb_mode() == mode
    }

    fn usb_status(&mut self, mode: UsbMode, status: UsbStatus) {
        self.menu.tools.ui.set_usb_status(mode, status);
        self.menu.dirty = true;
    }

    fn disconnect_usb(&mut self) -> bool {
        self.menu.cancel_adc();
        if !self.usb.disconnect() {
            return false;
        }
        let until = self.menu.now_us + 250_000;
        // Each pass consumes at least one CPU cycle. Retain a hard cap if
        // the timebase stops, without shortening the interval at 48 MHz.
        for _ in 0..250_000 * CYCLES_PER_US {
            self.menu.advance_clock();
            if self.menu.now_us >= until {
                break;
            }
        }
        true
    }

    pub(super) fn show_control_status(&mut self) {
        let status = if self.usb.operational() {
            UsbStatus::Active
        } else {
            UsbStatus::Error
        };
        self.usb_status(UsbMode::Control, status);
    }

    #[inline(never)]
    pub(super) fn switch_usb(&mut self) {
        let mode = self.menu.tools.ui.usb_mode();
        if mode == UsbMode::Control || self.loader_at_us.is_some() {
            self.usb_switch_at_us = None;
            return;
        }
        // Allow the HID input acknowledgement to complete before disconnect.
        let at = self
            .usb_switch_at_us
            .get_or_insert(self.menu.now_us + 30_000);
        if self.menu.now_us < *at {
            return;
        }
        if !self.proof.passed() {
            self.usb_switch_at_us = Some(u64::MAX);
            self.usb_status(mode, UsbStatus::Unavailable);
            return;
        }
        self.usb_switch_at_us = None;
        self.menu.tools.cancel();
        let owner = match mode {
            UsbMode::Dac => SessionMode::UsbDac,
            UsbMode::File => SessionMode::UsbFile,
            UsbMode::Control => return,
        };
        let t = &mut self.menu.tools;
        if !t.slot.audio_released() {
            t.slot.session.release(false);
            self.usb_status(mode, UsbStatus::Error);
            return;
        }
        if !t.slot.close(&mut t.ui, opendac::ui::Directory::Missing)
            || !self
                .preferences
                .poll(&mut t.slot, &t.ui, self.menu.now_us, true)
            || !t.slot.session.acquire(owner)
        {
            self.usb_status(mode, UsbStatus::Error);
            return;
        }
        t.slot.prepare_usb_overlay();
        if !self.disconnect_usb() {
            self.menu.tools.slot.session.release(false);
            self.usb_status(mode, UsbStatus::Error);
            return;
        }
        self.usb_status(mode, UsbStatus::Waiting);
        update_panel(self, false);
        let verified = !self.usb_selected(mode)
            || match mode {
                UsbMode::Dac => self.usb_dac(),
                UsbMode::File => self.usb_file(),
                UsbMode::Control => true,
            };
        let disconnected = self.disconnect_usb();
        self.menu
            .tools
            .slot
            .session
            .release(verified && disconnected);
        if disconnected {
            self.usb = usb::Usb::new();
        }
        self.menu.controls.discard_partial_turn();
        self.menu.tools.ui.set_usb_mode(UsbMode::Control);
        if verified && disconnected {
            if mode == UsbMode::File {
                self.menu.tools.slot.peq_rescan();
            }
            self.show_control_status();
        } else {
            self.usb_status(UsbMode::Control, UsbStatus::Error);
        }
    }

    #[inline(never)]
    fn usb_dac(&mut self) -> bool {
        let mode = UsbMode::Dac;
        self.usb = usb::Usb::connect(mode);
        let ptr = (&raw mut __usb_work).cast::<usb::Audio>();
        // SAFETY: UsbDac owns the overlay until the PCM producer returns
        // after codec mute and route retirement.
        #[expect(unsafe_code)]
        let audio = unsafe {
            ptr.write(usb::Audio::new(self.menu.tools.ui.music_volume()));
            &mut *ptr
        };
        let mut failed = !self.menu.tools.ready || !self.usb.operational();
        if failed {
            audio.profile[STOP] = DAC_UNAVAILABLE;
        }
        let mut verified = true;
        let mut previous = UsbStatus::Waiting;
        let mut timed_out = false;
        while self.usb_selected(mode) {
            self.menu.poll();
            self.usb.poll_audio(audio);
            let connected = self.usb.configured() && self.usb.session();
            // A new host stream or fresh PCM also recovers without a click.
            if timed_out
                && (self.menu.tools.ui.take_usb_request().is_some()
                    || !self.usb.streaming()
                    || audio.prefilled())
            {
                timed_out = false;
            }
            let status = if failed || timed_out {
                UsbStatus::Error
            } else if connected {
                UsbStatus::Connected
            } else {
                UsbStatus::Waiting
            };
            if status != previous {
                if previous == UsbStatus::Connected
                    && status == UsbStatus::Waiting
                    && !self.usb.session()
                {
                    self.menu.tools.ui.set_usb_dac_error(UsbDacError {
                        cause: Some(UsbDacCause::ConnectionLost),
                        ..Default::default()
                    });
                    self.menu.dirty = true;
                } else {
                    self.usb_status(mode, status);
                }
                previous = status;
            }
            if self.menu.dirty {
                update_panel(self, false);
            }
            if !failed && self.usb_selected(mode) && self.usb.streaming() && audio.prefilled() {
                audio.profile[STARTS] = audio.profile[STARTS].wrapping_add(1);
                // Do not send packets collected before the rail settled.
                audio.clear();
                audio.set_volume(self.menu.tools.ui.music_volume());
                let mut panel = None;
                let mut next_panel = 0;
                let mut next_peaks = 0;
                let mut last_tick = self.menu.now_us;
                let mut fault = 0;
                let mut idle_since = self.menu.now_us;
                let mut packet = audio.packets();
                let mut packet_polls = 0;
                let mut stalls = 0;
                let feed = |audio: &mut usb::Audio| dac_control::feed_music(|| audio.sample());
                let (power_fault, _) = dac_control::play_music(&mut [0; 11], |active| {
                    self.menu.advance_clock();
                    if active {
                        match feed(audio) {
                            Ok(words) => {
                                stalls = if words >= 31 { stalls + 1 } else { 0 };
                                if stalls >= 20_000 {
                                    fault = 34;
                                    return true;
                                }
                            }
                            Err(error) => {
                                fault = error;
                                return true;
                            }
                        }
                    }
                    if self.menu.poll_tx_keys() {
                        let elapsed = ((self.menu.now_us - last_tick) / 1000) as u32;
                        last_tick += u64::from(elapsed) * 1000;
                        self.menu.dirty |= self.menu.tools.advance_ms(elapsed);
                        audio.set_volume(self.menu.tools.ui.music_volume());
                    }
                    // The muted shutdown guard still calls us after Play exits DAC.
                    if !self.usb_selected(mode) {
                        return true;
                    }
                    self.usb.poll_audio(audio);
                    // Codec startup can exceed the packet timeout while
                    // the guarded route is still muted.
                    if !active || audio.packets() != packet {
                        packet = audio.packets();
                        idle_since = self.menu.now_us;
                        packet_polls = 0;
                    } else {
                        packet_polls += 1;
                    }
                    let now = self.menu.now_us;
                    if !self.usb.streaming() {
                        return true;
                    }
                    if now - idle_since >= 100_000 || packet_polls >= 100_000 {
                        timed_out = true;
                        return true;
                    }
                    if !active {
                        return false;
                    }
                    if now >= next_peaks {
                        next_peaks = now + 125_000;
                        self.menu.dirty |= self
                            .menu
                            .tools
                            .ui
                            .set_usb_dac_peaks(Some(audio.take_peaks()));
                    }
                    if let Some(transfer) = &mut panel {
                        if now >= next_panel {
                            next_panel = now + 125;
                            if self.step_dac_panel(transfer) {
                                panel = None;
                            }
                        }
                    } else if self.menu.dirty {
                        panel = render_panel(
                            self,
                            Some(&mut |usb| {
                                if fault == 0 {
                                    match feed(audio) {
                                        Ok(_) => usb.poll_audio(audio),
                                        Err(error) => fault = error,
                                    }
                                }
                            }),
                        );
                        if fault != 0 {
                            return true;
                        }
                    }
                    false
                });
                self.menu.cancel_adc();
                while let Some(transfer) = &mut panel {
                    if self.step_dac_panel(transfer) {
                        panel = None;
                    }
                }
                audio.clear();
                self.menu.dirty |= self.menu.tools.ui.set_usb_dac_peaks(None);
                verified = power_fault == 0 && native::audio_idle();
                failed = !verified || fault != 0;
                self.menu.tools.ready &= !failed;
                timed_out &= !failed;
                audio.profile[STOP] = if failed {
                    DAC_ROUTE_FAULT
                } else if timed_out {
                    DAC_TIMEOUT
                } else if self.usb_selected(mode) {
                    DAC_STREAM_ENDED
                } else {
                    DAC_EXIT
                };
                let code = [
                    power_fault,
                    fault,
                    if timed_out { PACKET_TIMEOUT } else { 0 },
                ]
                .into_iter()
                .find(|&value| value != 0);
                audio.profile[ERROR] = u32::from(code.unwrap_or(0));
                if failed || timed_out {
                    previous = UsbStatus::Error;
                    self.menu.tools.ui.set_usb_dac_error(UsbDacError {
                        cause: None,
                        code,
                        retry: timed_out,
                    });
                    self.menu.dirty = true;
                }
            }
        }
        audio.finish(&mut self.dac_profile);
        verified
    }

    #[inline(never)]
    fn step_dac_panel(&mut self, transfer: &mut Refresh) -> bool {
        self.oled_healthy = transfer.step(&mut PanelPins, &self.frame);
        if self.oled_healthy && transfer.complete() {
            self.panel_bank = transfer.target_bank();
        }
        transfer.complete() || !self.oled_healthy
    }

    #[inline(never)]
    fn usb_file(&mut self) -> bool {
        let mode = UsbMode::File;
        let sector = (&raw mut __usb_work).cast::<FileBanks>();
        // SAFETY: UsbFile owns the overlay after the previous card owner
        // completed checked retirement.
        #[expect(unsafe_code)]
        let sector = unsafe {
            sector.write_bytes(0, 1);
            &mut *sector
        };
        let mut file = usb::File::new(sector);
        self.file_internal_mhz = file.internal_mhz();
        self.file_sd_width = file.sd_width();
        file.read_probe = core::mem::take(&mut self.next_read_probe);
        file.begin_mount();
        let mut last_owned = self.menu.now_us;
        self.menu.advance_clock();
        let started = self.menu.now_us;
        self.usb = usb::Usb::connect(mode);
        let mut previous = UsbStatus::Waiting;
        while self.usb_selected(mode) {
            self.menu.poll();
            // Once exit is selected, never accept another CBW before disconnect.
            if !self.usb_selected(mode) {
                break;
            }
            file.advance_mount(self.menu.now_us.wrapping_sub(started));
            // Drain a bounded burst between menu samples. Each poll still
            // checks bus reset and services EP0 before advancing BOT.
            for _ in 0..4 {
                self.usb.poll_file(&mut file);
            }
            let session = self.usb.session();
            // TEST UNIT READY and REQUEST SENSE can continue indefinitely.
            // Keep the grace period running, then exit between commands.
            if !session || !file.safe_exit() {
                last_owned = self.menu.now_us;
            } else if self.menu.now_us.wrapping_sub(last_owned) >= 750_000
                && file.auto_return()
                && (!file.recovering_sd_loss() || self.usb.file_bus_idle())
            {
                break;
            }
            // DWC2 can retain B-session valid after the cable is removed.
            let status = if file.blocks_exit(session)
                && (!file.recovering_sd_loss() || Menu::usb_present())
            {
                UsbStatus::Sharing
            } else if !self.usb.operational() || !file.present() {
                UsbStatus::Error
            } else if session && file.safe_exit() {
                UsbStatus::Active
            } else {
                UsbStatus::Waiting
            };
            if status != previous {
                previous = status;
                self.usb_status(mode, status);
            }
            if self.menu.dirty {
                update_panel(self, false);
            }
        }
        // Withdraw the LUN before powering off the SD controller. Still
        // attempt SD retirement if USB disconnect readback failed.
        let disconnected = self.usb.disconnect();
        let released = file.release();
        self.file_profile = [file.profile, [[0; 3]; 4], [[0; 3]; 4]];
        if let Some(diag) = file.diagnostics() {
            let pages = &mut self.file_profile[1..];
            for (dst, t) in pages.as_flattened_mut().iter_mut().zip(diag.timings()) {
                *dst = [t.count, t.total_us, t.max_us];
            }
            let (cmd, error) = if let Some(f) = diag.first_failure {
                pages[1][3] = [f.raw_interrupt, f.status, f.response];
                (f.trace, [1, f.phase as u8, f.kind as u8, 0])
            } else {
                (diag.last, [0; 4])
            };
            pages[1][2] = [
                cmd.argument,
                u32::from(cmd.index)
                    | (u32::from(cmd.blocks) << 8)
                    | (u32::from(cmd.fifo_words) << 16),
                u32::from_le_bytes(error),
            ];
        }
        self.file_resets = file.resets;
        released && disconnected
    }
}
