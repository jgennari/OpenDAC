use super::*;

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
            if request[..2] == [1, 0x21] && request[4..].iter().all(|&b| b == 0) {
                let mut reply = *request;
                reply[1] = 0xa1;
                reply[4..8].copy_from_slice(b"PRF1");
                for (word, value) in reply[8..]
                    .chunks_exact_mut(4)
                    .zip(self.menu.tools.slot.native_profile())
                {
                    word.copy_from_slice(&value.to_le_bytes());
                }
                return reply;
            }

            if request[..2] == [1, 0x22] && request[4..].iter().all(|&b| b == 0) {
                let mut reply = *request;
                reply[1] = 0xa2;
                reply[4..8].copy_from_slice(b"CFG1");
                for (word, value) in reply[8..16]
                    .chunks_exact_mut(4)
                    .zip(self.preferences.save_counts)
                {
                    word.copy_from_slice(&value.to_le_bytes());
                }
                return reply;
            }

            if request[..2] == [1, 0x23] && request[4..].iter().all(|&b| b == 0) {
                let mut reply = *request;
                reply[1] = 0xa3;
                reply[4..8].copy_from_slice(b"CAT1");
                reply[8..12].copy_from_slice(&self.menu.tools.slot.catalog_qualification());
                return reply;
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
            if request[..2] == [1, 0x19] && request[5..].iter().all(|&b| b == 0) {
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
                && request[9..].iter().all(|&b| b == 0)
            {
                self.next_read_probe = request[8];
                let mut reply = *request;
                reply[1] |= 0x80;
                return reply;
            }
            if request[..2] == [1, 0x1f] && request[4] < 3 && request[5..].iter().all(|&b| b == 0) {
                let mut reply = *request;
                reply[1] |= 0x80;
                reply[4..8].copy_from_slice(b"IO01");
                reply[56] = self.file_internal_mhz;
                reply[57] = request[4];
                reply[58] = self.file_sd_width;
                reply[60..].copy_from_slice(&self.file_resets.to_le_bytes());
                for (word, value) in reply[8..]
                    .chunks_exact_mut(4)
                    .zip(self.file_profile[usize::from(request[4])].as_flattened())
                {
                    word.copy_from_slice(&value.to_le_bytes());
                }
                return reply;
            }

            if request[..2] == [1, 0x1e] && request[4..].iter().all(|&b| b == 0) {
                let mut reply = *request;
                reply[1] |= 0x80;
                reply[4..8].copy_from_slice(b"USB1");
                usb::Usb::link_report(&mut reply);
                return reply;
            }

            if request[..2] == [1, 0x14] && request[4..].iter().all(|&b| b == 0) {
                let mut reply = *request;
                reply[1] |= 0x80;
                let words = self.menu.tools.slot.native_status();
                reply[4..8].copy_from_slice(b"NTV1");
                for (word, value) in reply[8..].chunks_exact_mut(4).zip(words) {
                    word.copy_from_slice(&value.to_le_bytes());
                }
                return reply;
            }

            if request[..2] == [1, 0x15]
                && matches!(request[4], 0..=2 | 0xff)
                && request[5..].iter().all(|&b| b == 0)
            {
                let t = &mut self.menu.tools;
                let mut reply = *request;
                reply[1] = 0x95;
                reply[4..8].copy_from_slice(b"NTC1");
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

            if request[..2] == [1, 19] && request[4..].iter().all(|&b| b == 0) {
                let mut reply = *request;
                reply[1] = 0x93;
                reply[4..8].copy_from_slice(b"IDX1");
                for (chunk, value) in reply[8..]
                    .chunks_exact_mut(4)
                    .zip(self.menu.tools.slot.index_progress())
                {
                    chunk.copy_from_slice(&value.to_le_bytes());
                }
                return reply;
            }

            if request[..2] == [1, 18] && request[4..].iter().all(|&b| b == 0) {
                let mut reply = *request;
                reply[1] = 0x92;
                // Keep the legacy report readable. Local playback counters use NTV1.
                reply[4..8].copy_from_slice(b"PCM1");
                return reply;
            }

            {
                // Selector 1 preserves both stack watermarks in the IRQ profile.
                let stack_only = request[4] == 1;
                if request[..2] == [1, 17]
                    && (request[4] == 0 || stack_only)
                    && request[5..].iter().all(|&b| b == 0)
                    && !self.menu.tools.active
                    && !self.menu.tools.slot.running
                {
                    let mut reply = media::status(request);
                    if !stack_only {
                        for (chunk, v) in reply[44..60]
                            .chunks_exact_mut(4)
                            .zip(self.menu.tools.slot.metrics)
                        {
                            chunk.copy_from_slice(&v.to_le_bytes());
                        }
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
