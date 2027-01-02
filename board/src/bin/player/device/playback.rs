use super::*;
use opendac::signal::Signal;
use opendac_board::controls::POLL_INTERVAL_US;

// Keep GPIO reads short inside the generator and replay changes in order
// once the audio service releases its borrow of Tools.
#[derive(Default)]
pub(super) struct WheelCapture {
    samples: [u8; 32],
    len: usize,
    overflow: bool,
}

impl WheelCapture {
    pub(super) fn sample(&mut self) {
        let pins = Menu::pins();
        let sample = ((pins >> 14) & 3) as u8 | (u8::from(pins & WHEEL_PIN != 0) << 2);
        if self.len != 0 && self.samples[self.len - 1] == sample {
            return;
        }
        if self.len == self.samples.len() {
            self.overflow = true;
            self.len = 0;
        }
        self.samples[self.len] = sample;
        self.len += 1;
    }

    fn deliver(&mut self, menu: &mut Menu) {
        let levels = |sample: u8, power_armed: bool| {
            Inputs {
                wheel: power_armed && sample & 4 != 0,
                ..Inputs::default()
            }
            .with_gpio2(u32::from(sample) << 14)
        };
        for &sample in &self.samples[..self.len] {
            let input = levels(sample, menu.power.armed);
            if core::mem::take(&mut self.overflow) {
                menu.controls.rebase_turn(input);
            } else if let Some(event) = menu.controls.sample_turn(input) {
                menu.hold.cancel();
                menu.tools.input(
                    opendac_board::controls::orient_event(event, menu.tools.ui.wheel_right()),
                    menu.now_us,
                );
                menu.dirty = true;
            }
        }
        self.len = 0;
    }
}

impl DeviceMenu {
    #[inline(never)]
    pub(super) fn service_peq(&mut self) -> bool {
        let t = &mut self.menu.tools;
        let visible = t.ui.equalizer_visible();
        let update = self
            .peq
            .service(&mut t.slot, t.ui.equalizer(), self.menu.now_us, visible);
        self.menu.dirty |= update.dirty;
        if let Some(peq::Preference {
            id,
            profile,
            enabled,
            policy,
        }) = update.preference
        {
            t.slot.peq_preference(id, profile, enabled, policy);
        }
        update.suspend
    }

    #[inline(never)]
    pub(super) fn run_native(&mut self) {
        if self.power_stopping() || self.loader_at_us.is_some() || !self.menu.tools.ready {
            return;
        }
        let t = &mut self.menu.tools;
        t.stop = false;
        let tool = t.pending;
        if let Some(signal) = tool {
            if self.menu.now_us < t.start_us {
                return;
            }
            match t.slot.native_tool_start(signal) {
                Ok(false) => return,
                Ok(true) => t.active = true,
                Err(fault) => {
                    t.finish(signal, 0, fault);
                    self.menu.dirty = true;
                    return;
                }
            }
        } else {
            let before = t.ui.transport();
            if !t.slot.native_start(&mut t.ui, self.menu.now_us) {
                self.menu.dirty |= t.ui.transport() != before;
                return;
            }
        }
        // Publish the detected format immediately, before the first paced refresh.
        self.menu.dirty = true;
        let mut panel: Option<Refresh> = None;
        let mut panel_base = Framebuffer::default();
        let mut panel_input = None;
        // Keep music on its existing foreground budget for SD and panel work.
        let control_interval = if tool.is_some() {
            POLL_INTERVAL_US
        } else {
            1_000
        };
        let mut last_tick = self.menu.now_us;
        let mut capture = WheelCapture::default();
        if tool.is_none() {
            self.prime_native_peq(&mut capture);
        }
        let mut next_peq = self.menu.now_us + 250;
        let mut next_controls = 0;
        let mut next_refresh = 0;
        let mut next_panel_byte = 0;
        let mut shown_preview = 0;

        while self.menu.tools.slot.native_busy() {
            let t = &mut self.menu.tools;
            let stop = t.stop || self.loader_at_us.is_some();
            if tool.is_some() {
                t.native_audio(stop, &mut || capture.sample());
            } else {
                self.menu.dirty |= t.slot.native_service(&mut t.ui, stop);
            }
            if t.slot.native_quarantined() {
                if self.loader_at_us.take().is_some() {
                    self.usb.refuse_loader();
                }
                break;
            }
            if !t.slot.native_busy() {
                break;
            }
            self.menu.advance_clock();
            capture.deliver(&mut self.menu);
            self.poll_usb();
            if self.power_stopping() {
                self.menu.cancel_adc();
                if let Some(mut transfer) = panel.take() {
                    self.oled_healthy &= transfer.finish(&mut PanelPins);
                }
                continue;
            }
            let now = self.menu.now_us;
            let controls_due = now >= next_controls;
            if controls_due {
                next_controls = now + control_interval;
                self.poll_native_controls(now, &mut last_tick, &mut capture);
                self.request_pending_power();
                if self.power_stopping() {
                    continue;
                }
                let t = &mut self.menu.tools;
                if tool.is_none() && !t.stop && self.loader_at_us.is_none() && t.slot.native_busy()
                {
                    // The slot arbitrates SD discovery in native_service.
                    let rate = t.slot.native_peq_status().rate;
                    self.menu.dirty |= t.slot.peq_service(&mut t.ui, now, rate);
                }
            }
            // Finish the finite DMA drain before beginning another OLED transfer.
            if self.menu.tools.slot.native_status()[0] == 3 {
                continue;
            }
            let input = self.menu.tools.input_revision;
            if panel_input.is_some_and(|revision| input != revision)
                && let Some(transfer) = &mut panel
                && transfer.staged()
            {
                // A superseded hidden frame has never reached the display.
                self.oled_healthy &= transfer.finish(&mut PanelPins);
                panel = None;
                self.frame.clone_from(&panel_base);
            }
            // Hold feedback is a single OLED page. Keep it responsive even
            // when high-rate playback rarely fills two spare PCM blocks.
            let preview = self.menu.tools.ui.hold_preview_step();
            let refresh_reserve =
                tool.is_some() || self.menu.tools.slot.native_can_refresh(&self.menu.tools.ui);
            let short_step = preview == 0 && !refresh_reserve;
            if short_step && !panel.as_ref().is_some_and(Refresh::staged) {
                continue;
            }
            if !short_step
                && tool.is_none()
                && now >= next_peq
                && !self.menu.tools.stop
                && self.loader_at_us.is_none()
                && !self.menu.tools.slot.native_read_pending()
            {
                next_peq = now + 250;
                if self.service_peq() {
                    self.menu.tools.stop = true;
                }
            }
            if (preview == 0) != (shown_preview == 0)
                && let Some(mut transfer) = panel.take()
            {
                self.oled_healthy &= transfer.finish(&mut PanelPins);
            }
            if let Some(transfer) = &mut panel {
                if now < next_panel_byte {
                    continue;
                }
                let staged =
                    transfer.staged() || preview != 0 || self.menu.tools.ui.equalizer_visible();
                if self.step_native_panel(transfer, short_step, &mut capture) {
                    panel = None;
                }
                // Reserve time for source polling after the byte transfer
                // and its audio callbacks, even when the byte ran long.
                self.menu.advance_clock();
                next_panel_byte = self.menu.now_us + if staged { 0 } else { 125 };
            } else if preview != 0 {
                if preview != shown_preview {
                    self.native_audio(&mut capture);
                    let t = &mut self.menu.tools;
                    t.slot.reading.remember_preview(&self.frame);
                    let stop = t.stop || self.loader_at_us.is_some();
                    t.ui.render_hold_preview_serviced(&mut self.frame, &mut || {
                        if let Some(signal) = tool {
                            t.slot
                                .native_tool_audio(&t.ui, signal, stop, &mut || capture.sample());
                        } else {
                            t.slot.native_audio(&t.ui, stop);
                        }
                    });
                    self.revision = self.revision.wrapping_add(1);
                    panel = self.oled_healthy.then(|| {
                        Refresh::display(1, false, self.panel_bank)
                            .oriented(self.menu.tools.ui.wheel_right())
                    });
                    shown_preview = preview;
                }
            } else if shown_preview != 0 || self.menu.dirty || now >= next_refresh {
                if tool.is_none() && self.menu.tools.slot.native_read_pending() {
                    continue;
                }
                let interrupted = shown_preview != 0;
                shown_preview = 0;
                if now >= next_refresh {
                    let meters = tool.is_none()
                        && self.menu.tools.ui.music_now_playing()
                        && !self.menu.tools.ui.asleep();
                    next_refresh = now + if meters { 125_000 } else { 400_000 };
                    if tool.is_none() {
                        let t = &mut self.menu.tools;
                        self.menu.dirty |= t.ui.set_music_peaks(t.slot.native_peaks());
                    }
                }
                // A preview can have left part of the visible page on the
                // wire. Finish the full repair before superseding it.
                panel_input = (!interrupted).then_some(input);
                panel = self.render_native_frame(tool, interrupted, &mut capture, &mut panel_base);
            }
        }
        self.menu.cancel_adc();
        // The transport can complete before the usual USB poll in the loop.
        // Service pending Control reports before native_finish can queue work.
        if self.usb.control_pending() {
            self.poll_usb();
        }
        if let Some(mut transfer) = panel {
            // Back can render the library while teardown is still in progress.
            // The idle renderer compares against this mirror and will skip
            // an identical frame, so finish publishing it before returning.
            // Four pages of three 3-byte commands and one 130-byte data packet.
            for _ in 0..4 * (3 * 3 + 130) {
                if self.power_stopping() || !self.oled_healthy || transfer.complete() {
                    break;
                }
                self.oled_healthy = transfer.step(&mut PanelPins, &self.frame);
            }
            if self.oled_healthy && transfer.complete() {
                self.panel_bank = transfer.target_bank();
            }
            let released = transfer.finish(&mut PanelPins);
            self.oled_healthy &= released && (transfer.complete() || self.power_stopping());
        }

        let t = &mut self.menu.tools;
        if let Some(signal) = tool {
            let status = t.slot.native_status();
            t.slot.running = false;
            t.finish(signal, status[2], status[4] as u8);
        } else if self.shutdown.requested() {
            t.slot.running = false;
        } else {
            t.slot.native_finish(&mut t.ui, self.menu.now_us);
        }
        t.slot.release_native();
        // Observe rate zero before the next start, even at the same rate.
        // A quarantined renderer must retain its existing ownership.
        if tool.is_none()
            && !self.power_stopping()
            && self.loader_at_us.is_none()
            && !self.menu.tools.slot.native_quarantined()
        {
            self.service_peq();
        }
        self.menu.controls.discard_partial_turn();
        self.menu.dirty = true;
        self.menu.advance_clock();
    }

    #[inline(never)]
    fn prime_native_peq(&mut self, capture: &mut WheelCapture) {
        // Native service can dispatch the first CAL command and start DMA.
        // Finish preparing that command while the renderer is still fresh.
        loop {
            if self.service_peq() {
                self.menu.tools.stop = true;
                break;
            }
            if !self.peq.priming() {
                break;
            }
            // Input handlers can service native audio while sorting the
            // library. Capture wheel changes now and deliver them afterward.
            self.menu.advance_clock();
            capture.sample();
        }
    }

    fn poll_native_controls(&mut self, now: u64, last_tick: &mut u64, capture: &mut WheelCapture) {
        // Capture the pins at the scheduled poll before SD or codec work
        // can delay sampling. Service audio before advancing the marquee.
        let pins = Menu::pins();
        self.native_audio(capture);
        let elapsed = ((now - *last_tick) / 1000) as u32;
        *last_tick += u64::from(elapsed) * 1000;
        self.menu.dirty |= self.menu.tools.advance_ms(elapsed);

        self.menu.poll_keys(pins, false);
        capture.deliver(&mut self.menu);

        self.menu.poll_adc(pins);
        self.native_audio(capture);
    }

    fn step_native_panel(
        &mut self,
        transfer: &mut Refresh,
        short_step: bool,
        capture: &mut WheelCapture,
    ) -> bool {
        let staged = transfer.staged() || self.menu.tools.ui.equalizer_visible();
        let preview = self.menu.tools.ui.hold_preview_step() != 0;
        // The hidden bank holds an immutable frame. Make bounded progress
        // even with low PCM reserve, yielding sooner to refill it.
        let (bytes, service_interval) = if staged && short_step {
            (4, 72)
        } else if staged {
            (16, 72)
        } else if !preview
            && self.menu.tools.ui.music_now_playing()
            && self.menu.tools.ui.music_scroll_step() > 0
        {
            (2, 8)
        } else if preview {
            (3, 14)
        } else {
            (1, 4)
        };
        let mut pins = NativePanel {
            service_interval,
            stop: self.menu.tools.stop || self.loader_at_us.is_some(),
            tools: &mut self.menu.tools,
            low_writes: 0,
            capture,
        };
        // Amortize storage and USB polling over the burst. Sample the wheel
        // at byte boundaries independently of the audio callback cadence.
        for _ in 0..bytes {
            self.oled_healthy = transfer.step(&mut pins, &self.frame);
            if staged {
                pins.capture.sample();
            }
            if !self.oled_healthy || transfer.complete() {
                break;
            }
        }
        if self.oled_healthy && transfer.complete() {
            self.panel_bank = transfer.target_bank();
        }
        transfer.complete() || !self.oled_healthy
    }

    fn render_native_frame(
        &mut self,
        tool: Option<Signal>,
        interrupted: bool,
        capture: &mut WheelCapture,
        previous: &mut Framebuffer,
    ) -> Option<Refresh> {
        let t = &mut self.menu.tools;
        let status = t.slot.native_status();
        let changed = if let Some(signal) = tool {
            if signal == opendac::signal::Signal::BenchTest {
                t.ui.set_bench_elapsed(status[2] / 48);
                true
            } else {
                false
            }
        } else {
            let rate = status[1].max(1);
            let millis = |frames: u32| (frames / rate) * 1000 + (frames % rate) * 1000 / rate;
            t.ui.set_music_progress(millis(status[2]), millis(status[3]))
        };
        if (interrupted || changed || self.menu.dirty) && !self.menu.skip_panel() {
            let t = &mut self.menu.tools;
            previous.clone_from(&self.frame);
            if let Some((stage, bars)) = self.menu.preview {
                opendac::ui::display::draw_wheel_hold_serviced(
                    &mut self.frame,
                    stage,
                    bars,
                    &mut || t.native_audio(false, &mut || capture.sample()),
                );
            } else if tool.is_some() {
                t.render(&mut self.frame);
            } else {
                t.slot.native_render(
                    &t.ui,
                    &mut self.frame,
                    t.stop || self.loader_at_us.is_some(),
                );
            }
            self.revision = self.revision.wrapping_add(1);
            self.menu.dirty = false;
            // A preview may have interrupted a previous frame mid-page.
            let right = t.ui.wheel_right();
            let pages = if interrupted || right != self.panel_right {
                15
            } else {
                self.frame.changed_pages(previous)
            };
            self.panel_right = right;
            return (self.oled_healthy && pages != 0).then(|| {
                Refresh::display(
                    pages,
                    t.ui.asleep()
                        || previous.is_blank()
                        || t.ui.stage_navigation()
                        || tool.is_some() && t.ui.stage_live_frequency(),
                    self.panel_bank,
                )
                .oriented(t.ui.wheel_right())
            });
        }
        None
    }

    fn native_audio(&mut self, capture: &mut WheelCapture) {
        let t = &mut self.menu.tools;
        t.native_audio(t.stop || self.loader_at_us.is_some(), &mut || {
            capture.sample()
        });
    }
}
