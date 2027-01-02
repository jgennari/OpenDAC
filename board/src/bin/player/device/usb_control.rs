use super::*;

use device_protocol::Report;

// Keep the repeated diagnostic request checks and reply assembly shared.
#[inline(never)]
fn empty_request(request: &Report, command: u8) -> bool {
    request[..2] == [1, command] && zero_tail(&request[4..])
}

#[inline(never)]
fn zero_tail(bytes: &[u8]) -> bool {
    bytes.iter().all(|&byte| byte == 0)
}

#[inline(never)]
fn tagged_reply(request: &Report, tag: &[u8; 4]) -> Report {
    let mut reply = *request;
    reply[1] |= 0x80;
    reply[4..8].copy_from_slice(tag);
    reply
}

#[inline(never)]
fn write_words(bytes: &mut [u8], words: &[u32]) {
    for (chunk, word) in bytes.chunks_exact_mut(4).zip(words) {
        chunk.copy_from_slice(&word.to_le_bytes());
    }
}

#[inline(never)]
fn word_reply(request: &Report, tag: &[u8; 4], words: &[u32]) -> Report {
    let mut reply = tagged_reply(request, tag);
    write_words(&mut reply[8..], words);
    reply
}

impl DeviceMenu {
    fn check_usb_stop(&mut self) {
        const GOTGCTL: *const u32 = USB_BASE as usize as *const u32;
        const GINTSTS: *const u32 = USB_GINTSTS as usize as *const u32;
        let check = self.usb.configured();

        let check = check || (self.usb.running() && self.menu.tools.slot.native_busy());
        if check {
            // SAFETY: aligned USB core status registers. USB is running.
            #[expect(unsafe_code)]
            let (session, irq) = unsafe { (GOTGCTL.read_volatile(), GINTSTS.read_volatile()) };
            if (self.usb.configured() && session & (1 << 19) == 0) || irq & (1 << 12) != 0 {
                self.menu.tools.cancel();

                if self.menu.tools.slot.native_busy() {
                    self.menu.tools.stop = true;
                }
            }
        }
    }

    pub(super) fn poll_usb(&mut self) {
        if !self.usb.is_control() {
            return;
        }

        if !self.power_stopping() {
            self.check_usb_stop();
        }

        let native_active = self.menu.tools.slot.native_busy();

        let defer_reset = native_active && !self.menu.tools.slot.native_quarantined();
        let serve = |request: &device_protocol::Report| {
            if let Some(reply) = self.shutdown.reply(request) {
                if self.shutdown.requested() {
                    self.menu.tools.cancel();
                    self.menu.tools.stop = true;
                    self.loader_at_us = None;
                }
                return reply;
            }
            if request[0] == 1 && (0x21..=0x26).contains(&request[1]) && zero_tail(&request[4..]) {
                return match request[1] {
                    0x21 => word_reply(request, b"PRF1", &self.menu.tools.slot.native_profile()),
                    0x22 => word_reply(request, b"CFG1", &self.preferences.save_counts),
                    0x23 => {
                        let mut reply = tagged_reply(request, b"CAT1");
                        reply[8..12].copy_from_slice(&self.menu.tools.slot.catalog_qualification());
                        reply
                    }
                    0x26 => word_reply(request, b"OVL1", &self.menu.tools.slot.overlay_profile()),
                    0x24 => word_reply(request, b"DAC1", &self.dac_profile),
                    _ => word_reply(request, b"PEQ1", &self.menu.tools.slot.native_peq_profile()),
                };
            }

            if self.shutdown.requested() {
                // Preserve read-only status and frame pages. No UI events, reset,
                // gain/route changes or other operations are committed here.
                let (mut reply, input) =
                    device_protocol::serve(request, &self.frame, self.revision, 0);
                if input.is_some() {
                    reply[1] = 0xff;
                }
                return reply;
            }
            if let Some(reply) = self.menu.battery.log.response(request, self.menu.now_us) {
                return reply;
            }
            if let Some(reply) = crash::response(request) {
                return reply;
            }
            if let Some(reply) = self.proof.reply(request) {
                return reply;
            }
            #[cfg(feature = "bench-gain")]
            if request[..2] == [1, 0x19] && zero_tail(&request[5..]) {
                let t = &mut self.menu.tools;
                let [target, applied, result] =
                    t.slot
                        .bench_gain(&t.ui, request[4], t.stop || self.loader_at_us.is_some());
                let mut reply = [0; 64];
                reply[..4].copy_from_slice(&request[..4]);
                reply[1] = 0x99;
                reply[4..8].copy_from_slice(b"NTG2");
                reply[8..13].copy_from_slice(&[
                    target,
                    applied,
                    t.ui.music_volume(),
                    result,
                    t.slot.native_output_mode as u8,
                ]);
                return reply;
            }

            // One File session only. Zero cancels the read-only probe.
            if request[..2] == [1, 0x20]
                && &request[4..8] == b"IRD1"
                && matches!(request[8], 0 | 1 | 2 | 4 | 8 | 0x80)
                && zero_tail(&request[9..])
            {
                self.next_read_probe = request[8];
                let mut reply = *request;
                reply[1] |= 0x80;
                return reply;
            }
            if request[..2] == [1, 0x1f] && request[4] < 3 && zero_tail(&request[5..]) {
                let mut reply = tagged_reply(request, b"IO01");
                reply[56] = self.file_internal_mhz;
                reply[57] = request[4];
                reply[58] = self.file_sd_width;
                reply[60..].copy_from_slice(&self.file_resets.to_le_bytes());
                write_words(
                    &mut reply[8..],
                    self.file_profile[usize::from(request[4])].as_flattened(),
                );
                return reply;
            }

            if empty_request(request, 0x1e) {
                let mut reply = tagged_reply(request, b"USB1");
                usb::Usb::link_report(&mut reply);
                return reply;
            }

            if empty_request(request, 0x14) {
                return word_reply(request, b"NTV1", &self.menu.tools.slot.native_status());
            }

            if request[..2] == [1, 0x15]
                && matches!(request[4], 0..=2 | 0xff)
                && zero_tail(&request[5..])
            {
                let t = &mut self.menu.tools;
                let mut reply = tagged_reply(request, b"NTC1");
                if request[4] != 0xff {
                    if t.active
                        || t.slot.running
                        || t.slot.native_busy()
                        || self.loader_at_us.is_some()
                    {
                        reply[9] = 1;
                    } else if let Some(mode) = native::OutputMode::from_request(request[4]) {
                        t.slot.native_output_mode = mode;
                    } else {
                        reply[9] = 1;
                    }
                }
                reply[8] = t.slot.native_output_mode as u8;
                return reply;
            }

            if empty_request(request, 19) {
                return word_reply(request, b"IDX1", &self.menu.tools.slot.index_progress());
            }

            if empty_request(request, 18) {
                // Keep the legacy report readable. Local playback counters use NTV1.
                return tagged_reply(request, b"PCM1");
            }

            {
                // Selector 1 preserves both stack watermarks in the IRQ profile.
                let stack_only = request[4] == 1;
                if request[..2] == [1, 17]
                    && (request[4] == 0 || stack_only)
                    && zero_tail(&request[5..])
                    && !self.menu.tools.active
                    && !self.menu.tools.slot.running
                {
                    let mut reply = media::status(request);
                    if stack_only {
                        let cal = self.menu.tools.slot.native_cal_stack_watermark();
                        if cal != 0 {
                            reply[44..48].copy_from_slice(b"CAL1");
                            reply[48..52].copy_from_slice(&u32::from(cal).to_le_bytes());
                        }
                    } else {
                        write_words(&mut reply[44..60], &self.menu.tools.slot.metrics);
                    }
                    return reply;
                }
            }

            let flags = if self.oled_healthy {
                device_protocol::FLAG_OLED_HEALTHY
            } else {
                0
            };

            let flags = flags
                | if self.menu.tools.ready {
                    device_protocol::FLAG_AUDIO_AVAILABLE
                } else {
                    0
                };
            let diagnostics = device_protocol::diagnostic::Diagnostics {
                uptime_ms: (self.menu.now_us / 1000) as u32,
                inputs: self.inputs,
                revision: self.revision,
                flags,

                dac_id: self.dac_id,
            };
            if let Some((reply, enter_loader)) =
                device_protocol::diagnostic::response(request, diagnostics)
            {
                if enter_loader {
                    if self.menu.tools.slot.native_quarantined() {
                        self.loader_at_us = None;
                        let mut reply = reply;
                        reply[1] = 0xe5;
                        return reply;
                    }
                    // Leave EP0 running so the host can retrieve the acknowledgement.
                    self.loader_at_us.get_or_insert(self.menu.now_us + 200_000);

                    {
                        self.menu.tools.cancel();
                    }
                }
                return reply;
            }
            let (reply, event) = device_protocol::serve(request, &self.frame, self.revision, flags);
            if let Some(event) = event {
                self.menu.tools.input(event, self.menu.now_us);
                self.menu.dirty = true;
                self.inputs = self.inputs.wrapping_add(1);
            }
            reply
        };

        self.usb.poll_native(native_active, defer_reset, serve);
    }
}
