use super::*;
use opendac::signal::Signal;
use opendac_board::panel_bus::Refresh;

impl DeviceMenu {
    #[inline(never)]
    pub(super) fn run_native(&mut self) {
        if self.loader_at_us.is_some() || !self.menu.tools.ready {
            return;
        }
        let t = &mut self.menu.tools;
        t.stop = false;
        let tool = t.pending;
        let _mode = (tool.is_some() || t.ui.transport() == Some(opendac::ui::Transport::Playing))
            .then(crash::local_session);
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
        let mut next_controls = 0;
        let mut next_refresh = 0;
        let mut last_tick = self.menu.now_us;

        let mut phase = 0;
        while self.menu.tools.slot.native_busy() {
            // Poll at least once per 128-frame decoder publication even at
            // 96 kHz, and resume sooner on DMA retirement or an IRQ.
            #[cfg(virtual_nano_irq)]
            self.menu.tools.slot.wait_for_service();
            let t = &mut self.menu.tools;
            let stop = t.stop || self.loader_at_us.is_some();
            if tool.is_some() {
                t.native_audio(stop);
                if t.slot.native_quarantined() {
                    if self.loader_at_us.take().is_some() {
                        self.usb.refuse_loader();
                    }
                    break;
                }
            } else {
                self.menu.dirty |= t.slot.native_service(&mut t.ui, stop);
            }
            if !t.slot.native_busy() {
                break;
            }
            self.menu.advance_clock();
            if self.loader_at_us.is_some() && self.menu.tools.slot.native_quarantined() {
                self.loader_at_us = None;
                self.usb.refuse_loader();
            }
            self.poll_usb();
            let now = self.menu.now_us;
            let controls_due = now >= next_controls;
            if controls_due {
                next_controls = now + 1000;
                self.poll_native_controls(now, &mut phase, &mut last_tick);
            }
            if let Some(transfer) = &mut panel {
                if !controls_due {
                    continue;
                }
                if self.step_native_panel(transfer) {
                    panel = None;
                }
            } else if self.menu.dirty || now >= next_refresh {
                next_refresh = now + 400_000;
                panel = self.render_native_frame(tool);
            }
        }
        if let Some(mut transfer) = panel {
            // Back can render the library while teardown is still in progress.
            // The idle renderer compares against this mirror and will skip
            // an identical frame, so finish publishing it before returning.
            while self.oled_healthy && !transfer.complete() {
                self.oled_healthy = transfer.step(&mut PanelPins, &self.frame);
            }
        }

        sar::music_sample(&mut phase, true);
        let t = &mut self.menu.tools;
        if let Some(signal) = tool {
            let status = t.slot.native_status();
            t.slot.running = false;
            t.finish(signal, status[2], status[4] as u8);
        } else {
            t.slot.native_finish(&mut t.ui, self.menu.now_us);
        }
        self.menu.dirty = true;
        self.menu.advance_clock();
    }

    fn poll_native_controls(&mut self, now: u64, phase: &mut u8, last_tick: &mut u64) {
        let pins = Menu::pins();
        self.menu.poll_keys(pins, false);

        if pins & 2 == 0 {
            sar::music_sample(phase, true);
            self.menu.ladder.inhibit();
        } else if now >= self.menu.next_sample {
            if let Some(raw) = sar::music_sample(phase, false)
                && let Some(event) = self.menu.ladder.sample(raw)
            {
                self.menu.tools.input(event, now);
                self.menu.dirty = true;
            }
            if *phase == 0 {
                self.menu.next_sample = now + 10000;
            }
        }
        let elapsed = ((now - *last_tick) / 1000) as u32;
        *last_tick += u64::from(elapsed) * 1000;
        let t = &mut self.menu.tools;
        self.menu.dirty |= t.advance_ms(elapsed);
        self.native_audio();
    }

    fn step_native_panel(&mut self, transfer: &mut Refresh) -> bool {
        let mut pins = NativePanel {
            stop: self.menu.tools.stop || self.loader_at_us.is_some(),
            tools: &mut self.menu.tools,
            low_writes: 0,
        };
        // The virtual I²C shifter accepts a short burst between
        // control polls. Keep physical transfers at one byte.
        let burst = if cfg!(virtual_nano_irq) { 16 } else { 1 };
        for _ in 0..burst {
            self.oled_healthy = transfer.step(&mut pins, &self.frame);
            if transfer.complete() || !self.oled_healthy {
                return true;
            }
        }
        false
    }

    fn render_native_frame(&mut self, tool: Option<Signal>) -> Option<Refresh> {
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
        if changed || self.menu.dirty {
            if tool.is_some() {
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
            return self.oled_healthy.then(Refresh::default);
        }
        None
    }

    fn native_audio(&mut self) {
        let t = &mut self.menu.tools;
        t.native_audio(t.stop || self.loader_at_us.is_some());
    }
}
