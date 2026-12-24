use super::{Menu, UsbMode};
use opendac::{battery::Gauge, device_protocol::battery::Log};
use opendac_board::registers::GRF_BASE;

#[derive(Default)]
pub(super) struct Monitor {
    gauge: Gauge,
    pub(super) log: Log,
    next_check_us: u64,
}

impl Menu {
    pub(super) fn usb_present() -> bool {
        // SAFETY: aligned read of GRF USB status. No charger or mux writes.
        #[expect(unsafe_code)]
        unsafe {
            ((GRF_BASE + 0xe8) as *const u32).read_volatile() & 2 != 0
        }
    }

    pub(super) fn poll_adc(&mut self, pins: u32) {
        self.poll_adc_step(pins);
        let monitor = &mut self.battery;
        if self.now_us < monitor.next_check_us && self.battery_sample.is_none() {
            return;
        }
        monitor.next_check_us = self.now_us + 20_000;
        let usb = Self::usb_present();
        self.tools.update_idle_shutdown(self.now_us, usb);
        let gpio = pins & (1 << 3) != 0;
        let sample = self.battery_sample.take();
        monitor.log.observe(sample, usb, gpio);
        let ms = (self.now_us / 1000) as u32;
        monitor.gauge.observe(ms, sample.map(|s| s.0), usb, gpio);
        let battery = monitor.gauge.factory_display(ms);
        self.dirty |= self.tools.ui.set_battery(battery);
        // Only commit a fresh low event outside host ownership. Keep sampling
        // during sharing so recovery, stale data or USB can withdraw it.
        if battery.low && !self.tools.ui.usb_file_busy() {
            self.power_due = true;
            self.tools.ui.set_usb_mode(UsbMode::Control);
        }
    }
}
