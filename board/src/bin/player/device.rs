use super::*;
use opendac_board::registers::{
    GPIO0_DATA, GPIO0_DIRECTION, GPIO0_EXT_PORT, GRF_GPIO0D_IOMUX, GRF_INTER_CON, PMU_BASE,
    SCB_AIRCR, SCB_VTOR, SYSTICK_CTRL, SYSTICK_LOAD, SYSTICK_VAL, USB_BASE, USB_GINTSTS,
};

use opendac::device_protocol;

use opendac::ui::{
    Event,
    display::{WheelStage, draw_wheel_hold},
    hold::{Action, Gesture, Hold},
};

use opendac_board::adc::Ladder;
use opendac_board::controls::{Controls, Inputs};
use opendac_board::panel_bus::{Refresh, Registers, show_with};
use opendac_board::registers::{GPIO_EXT_PORT_OFFSET, GPIO2_BASE};

// player.ld emits SP and Reset. Cover the architectural maximum of 240 IRQs.
// Privileged Thread entry. No Rust prologue until MSP and VTOR are in place.

const CTRL: *mut u32 = SYSTICK_CTRL as usize as *mut u32;
const LOAD: *mut u32 = SYSTICK_LOAD as usize as *mut u32;
const VAL: *mut u32 = SYSTICK_VAL as usize as *mut u32;
const MASK: u32 = 0xff_ffff;
const WHEEL_PIN: u32 = 1 << 5; // GPIO2.5, top Power switch, active high.
const CYCLES_PER_US: u32 = 48; // HW 1.0.0 USB handoff. See docs/audio-hardware.md.

mod sar {
    use opendac_board::registers::{CRU_BASE, GRF_BASE, SARADC_BASE};

    const CONTROL: *mut u32 = (SARADC_BASE + 0x8) as usize as *mut u32;
    const STATUS: *const u32 = (SARADC_BASE + 0x4) as usize as *const u32;
    const DATA: *const u32 = SARADC_BASE as usize as *const u32;

    pub fn setup() {
        // SAFETY: aligned masked writes from installed M1+a4e..a74.
        // Exclusive converter ownership, PRIMASK stays set. See docs/history/adc.md.
        #[expect(unsafe_code)]
        unsafe {
            ((CRU_BASE + 0x2c) as usize as *mut u32).write_volatile(0x00ff_0017);
            let reference = (GRF_BASE + 0xcc) as usize as *mut u32;
            reference.write_volatile(0x000e_0006);
            reference.write_volatile(0x0070_0050);
            reference.write_volatile(0x0001_0001);
            ((CRU_BASE + 0x80) as usize as *mut u32).write_volatile(1 << 26);
            ((CRU_BASE + 0xa4) as usize as *mut u32).write_volatile(1 << 19);
            CONTROL.write_volatile(0);
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum Channel {
        Battery,
        Rocker,
    }

    impl Channel {
        fn control(self) -> u32 {
            0x28 | self as u32
        }
    }

    pub fn start(channel: Channel) {
        // SAFETY: the menu owns the aligned SARADC registers after setup.
        #[expect(unsafe_code)]
        unsafe {
            CONTROL.write_volatile(channel.control());
        }
    }

    pub fn stop() {
        // SAFETY: same ownership as start. Clear completion and power down.
        #[expect(unsafe_code)]
        unsafe {
            CONTROL.write_volatile(0);
        }
    }

    pub fn poll(channel: Channel, retry: bool) -> Option<u16> {
        // SAFETY: one outstanding conversion on this channel, owned by the menu.
        #[expect(unsafe_code)]
        unsafe {
            let ctrl = CONTROL.read_volatile();
            if STATUS.read_volatile() & 1 == 0 {
                if ctrl & 0x47 == ((channel as u32) | (1 << 6)) {
                    return Some((DATA.read_volatile() & 0x3ff) as u16);
                }
                if retry && ctrl == channel.control() {
                    CONTROL.write_volatile(ctrl | (1 << 4));
                }
            }
        }
        None
    }
}

// Ignore a key held at entry. An absent or stuck key must not mask its peer.
#[derive(Default)]
struct StartupKey {
    released_since: Option<u64>,
    armed: bool,
}

impl StartupKey {
    fn down(&mut self, now: u64, down: bool) -> bool {
        if self.armed {
            return down;
        }
        if down {
            self.released_since = None;
        } else {
            self.armed = now - *self.released_since.get_or_insert(now) >= 10_000;
        }
        false
    }
}

struct Menu {
    tools: tools::Tools,
    controls: Controls,
    last: u32,
    remainder: u32,
    now_us: u64,
    sub_ms_us: u32,

    next_tx_input_us: u64,
    power: StartupKey,
    hold: Hold,
    preview: Option<(WheelStage, u8)>,
    power_due: bool,
    play: StartupKey,

    ladder: Ladder,

    next_rocker_us: u64,
    next_battery_us: u64,
    battery: battery::Monitor,
    // Pending channel 0 count and observation time in now_us units.
    battery_sample: Option<(u16, u64)>,
    adc_channel: Option<sar::Channel>,
    adc_phase_at: u32,
    adc_retried: bool,
    rocker_failures: u8,

    dirty: bool,
    panel_asleep: bool,
    low_writes: u8,
}

impl Menu {
    fn skip_panel(&mut self) -> bool {
        let asleep = self.tools.ui.asleep();
        let skip = asleep && self.panel_asleep;
        self.panel_asleep = asleep;
        if skip {
            self.dirty = false;
        }
        skip
    }

    fn render(&mut self, frame: &mut Framebuffer) {
        self.tools.render(frame);
    }

    fn advance_clock(&mut self) -> u32 {
        // SAFETY: aligned SysTick current value, initialized by start().
        #[expect(unsafe_code)]
        let counter = unsafe { VAL.read_volatile() };
        let cycles = (self.last.wrapping_sub(counter) & MASK) + self.remainder;
        self.last = counter;
        self.remainder = cycles % CYCLES_PER_US;
        let us = cycles / CYCLES_PER_US;
        self.now_us += u64::from(us);
        us
    }

    fn poll(&mut self) {
        let us = self.advance_clock();
        let pins = Self::pins();

        self.sub_ms_us += us;
        let elapsed = self.sub_ms_us / 1000;
        self.sub_ms_us %= 1000;
        if elapsed != 0 {
            {
                self.dirty |= self.tools.advance_ms(elapsed);
            }
        }

        self.poll_keys(pins, false);

        self.poll_adc(pins);
    }

    #[inline(never)]
    fn pins() -> u32 {
        // SAFETY: aligned GPIO2 external port read.
        #[expect(unsafe_code)]
        unsafe {
            ((GPIO2_BASE + GPIO_EXT_PORT_OFFSET) as *const u32).read_volatile()
        }
    }

    fn poll_keys(&mut self, pins: u32, tx: bool) {
        let inputs = Inputs {
            wheel: self.power.down(self.now_us, pins & WHEEL_PIN != 0),
            play: self.play.down(self.now_us, pins & (1 << 1) == 0),
            ..Inputs::default()
        }
        .with_gpio2(pins);

        let now = self.now_us / 1000;
        let mut release = None;
        let mut selected = false;
        self.controls.sample(self.now_us, inputs, |event| {
            {
                if tx
                    && !matches!(
                        event,
                        Event::Play
                            | Event::WheelPress
                            | Event::WheelRelease
                            | Event::WheelHold
                            | Event::WheelPreview(_)
                            | Event::Rotate(_)
                    )
                {
                    return;
                }
                match event {
                    Event::WheelPress
                        if !self.tools.ui.asleep() && !self.tools.ui.usb_file_busy() =>
                    {
                        self.hold.begin(Gesture::Wheel, now)
                    }
                    Event::WheelRelease => release = Some(Gesture::Wheel),
                    Event::Rotate(_) | Event::Play => self.hold.cancel(),
                    _ => {}
                }
                // A chord cannot supply both gestures in the same sample.
                if event == Event::WheelClick {
                    selected = true;
                    if pins & (1 << 1) == 0 {
                        return;
                    }
                }
                if selected && event == Event::Play {
                    return;
                }

                self.tools.input(
                    opendac_board::controls::orient_event(event, self.tools.ui.wheel_right()),
                    self.now_us,
                );

                self.dirty = true;
            }
        });
        if self.tools.ui.usb_file_busy() {
            self.hold.cancel();
        }
        if self.hold.advance(now, release) == Some(Action::Shutdown) {
            self.power_due = true;
            self.tools.ui.set_usb_mode(UsbMode::Control);
        }
        let preview = self.hold.preview(now);
        self.dirty |= preview != self.preview;
        self.preview = preview;
    }

    fn poll_tx_keys(&mut self) -> bool {
        if self.now_us >= self.next_tx_input_us {
            self.next_tx_input_us = self.now_us + 500;
            let pins = Self::pins();
            self.poll_keys(pins, true);
            self.poll_adc(pins);
            return true;
        }
        false
    }

    fn cancel_adc(&mut self) {
        if self.adc_channel.take().is_some() {
            sar::stop();
        }
    }

    #[inline(never)]
    fn poll_adc_step(&mut self, pins: u32) {
        use sar::Channel::{Battery, Rocker};

        // The physical Play key has priority over the rocker only.
        let play_down = pins & (1 << 1) == 0;
        if play_down {
            self.ladder.inhibit();
            if self.adc_channel == Some(Rocker) {
                self.cancel_adc();
                return;
            }
        }

        let now = self.now_us;
        let tick = now as u32;
        if let Some(channel) = self.adc_channel {
            // Wait between observations using the foreground clock. Each
            // service call performs at most one conversion phase.
            if tick.wrapping_sub(self.adc_phase_at) < 500 {
                return;
            }
            let raw = sar::poll(channel, !self.adc_retried);
            if raw.is_none() && !self.adc_retried {
                self.adc_phase_at = tick;
                self.adc_retried = true;
                return;
            }
            self.cancel_adc();
            match (channel, raw) {
                (Battery, Some(raw)) => self.battery_sample = Some((raw, now)),
                (Battery, None) => (),
                (Rocker, Some(raw)) => {
                    self.rocker_failures = 0;
                    self.next_rocker_us = now + 10_000;
                    if let Some(event) = self.ladder.sample(raw) {
                        self.tools.input(
                            opendac_board::controls::orient_event(
                                event,
                                self.tools.ui.wheel_right(),
                            ),
                            now,
                        );
                        self.dirty = true;
                    }
                }
                (Rocker, None) => {
                    self.ladder.inhibit();
                    self.rocker_failures += 1;
                    self.next_rocker_us = if self.rocker_failures >= 3 {
                        u64::MAX
                    } else {
                        now + 50_000
                    };
                }
            }
        } else {
            let channel = if now >= self.next_battery_us {
                self.next_battery_us = now + 250_000;
                Battery
            } else if !play_down && now >= self.next_rocker_us {
                Rocker
            } else {
                return;
            };
            sar::start(channel);
            self.adc_channel = Some(channel);
            self.adc_phase_at = tick;
            self.adc_retried = false;
        }
    }
}

impl Menu {
    fn write_panel(&mut self, address: u32, value: u32, input_enabled: bool) -> bool {
        match address {
            GPIO0_DATA | GPIO0_DIRECTION | GRF_GPIO0D_IOMUX => {
                // SAFETY: aligned GPIO0 data, direction and display mux only.
                #[expect(unsafe_code)]
                unsafe {
                    (address as *mut u32).write_volatile(value)
                }
            }
            _ => panic!(),
        }
        // Extend only low clock periods. The frame in flight stays immutable.
        if address == GPIO0_DIRECTION && value & (1 << 25) != 0 {
            self.low_writes += 1;
            if self.low_writes == 32 {
                self.low_writes = 0;
                if input_enabled {
                    self.poll();
                } else {
                    self.advance_clock();
                }
                return true;
            }
        }
        false
    }
}

// Avoid recursive USB polling and ADC scans inside the sliced writer.

struct PanelPins;

impl Registers for PanelPins {
    fn read(&mut self, address: u32) -> u32 {
        assert!(matches!(address, GPIO0_DIRECTION | GPIO0_EXT_PORT));
        // SAFETY: checked GPIO0 direction or external input.
        #[expect(unsafe_code)]
        unsafe {
            (address as *const u32).read_volatile()
        }
    }
    fn write(&mut self, address: u32, value: u32) {
        assert_eq!(address, GPIO0_DIRECTION);
        // SAFETY: same exclusive GPIO0 direction access as Menu.
        #[expect(unsafe_code)]
        unsafe {
            (address as *mut u32).write_volatile(value)
        }
    }
}

struct NativePanel<'a> {
    service_interval: u8,
    tools: &'a mut super::tools::Tools,
    stop: bool,
    low_writes: u8,
    capture: &'a mut playback::WheelCapture,
}

impl Registers for NativePanel<'_> {
    fn read(&mut self, address: u32) -> u32 {
        PanelPins.read(address)
    }

    fn write(&mut self, address: u32, value: u32) {
        PanelPins.write(address, value);
        // Service audio at the selected interval, only while SCL is low.
        // Each bit drives SCL low and sets up SDA with SCL still low.
        if value & (1 << 25) != 0 {
            self.low_writes += 1;
            if self.low_writes == self.service_interval {
                self.low_writes = 0;
                self.tools
                    .native_audio(self.stop, &mut || self.capture.sample());
            }
        }
    }
}

impl Registers for Menu {
    fn read(&mut self, address: u32) -> u32 {
        match address {
            GPIO0_DATA | GPIO0_DIRECTION | GPIO0_EXT_PORT => {
                // SAFETY: aligned GPIO0 data, direction and external port.
                #[expect(unsafe_code)]
                unsafe {
                    (address as *const u32).read_volatile()
                }
            }
            _ => panic!(),
        }
    }

    fn write(&mut self, address: u32, value: u32) {
        self.write_panel(address, value, true);
    }
}

struct DeviceMenu {
    preferences: crate::media::preferences::Preferences,
    peq: peq::PeqControl,
    shutdown: shutdown::Shutdown,
    proof: size::Proof,

    menu: Menu,
    usb: usb::Usb,
    next_read_probe: u8,
    file_resets: u32,
    file_internal_mhz: u8,
    file_sd_width: u8,
    file_profile: [[[u32; 3]; 4]; 3],
    dac_profile: usb::DacProfile,
    frame: Framebuffer,
    revision: u32,
    oled_healthy: bool,
    panel_bank: bool,
    panel_right: bool,
    inputs: u32,
    loader_at_us: Option<u64>,

    usb_switch_at_us: Option<u64>,

    dac_id: Option<[u8; 3]>,
}

#[path = "device/battery.rs"]
mod battery;
#[path = "device/peq.rs"]
mod peq;
#[path = "device/playback.rs"]
mod playback;
#[path = "device/session.rs"]
mod session_control;
#[path = "device/shutdown.rs"]
mod shutdown;
#[path = "device/usb_control.rs"]
mod usb_control;

impl Registers for DeviceMenu {
    fn read(&mut self, address: u32) -> u32 {
        self.menu.read(address)
    }

    fn write(&mut self, address: u32, value: u32) {
        if self
            .menu
            .write_panel(address, value, !self.power_stopping())
        {
            // Service EP0 during the panel transfer while SCL is low.
            self.poll_usb();
        }
    }
}

// Require one initializer per field before any reference to the value is made.
macro_rules! initialize_fields {
    ($ptr:ident, $ty:ident { $($field:ident: $init:tt $value:expr),+ $(,)? }) => {{
        let _ = |$ty { $($field: _),+ }| {};
        $(initialize_fields!(@$init (&raw mut (*$ptr).$field), $value);)+
    }};
    (@write $ptr:expr, $value:expr) => { $ptr.write($value) };
    (@with $ptr:expr, $init:expr) => { $init($ptr) };
}

#[expect(unsafe_code)]
unsafe fn start(menu: *mut Menu) {
    // SAFETY: the caller owns uninitialized Menu storage in the foreground arena.
    unsafe {
        initialize_fields!(menu, Menu {
            tools: write tools::Tools::default(),
            controls: write Controls::two_edges_per_detent(),
            last: write 0,
            remainder: write 0,
            now_us: write 0,
            sub_ms_us: write 0,
            next_tx_input_us: write 0,
            power: write StartupKey::default(),
            hold: write Hold::default(),
            preview: write None,
            power_due: write false,
            play: write StartupKey::default(),
            ladder: write Ladder::default(),
            next_rocker_us: write 0,
            next_battery_us: write 0,
            battery: write battery::Monitor::default(),
            battery_sample: write None,
            adc_channel: write None,
            adc_phase_at: write 0,
            adc_retried: write false,
            rocker_failures: write 0,
            dirty: write false,
            panel_asleep: write false,
            low_writes: write 0,
        });
    }
    // SAFETY: Cortex-M3 SysTick, privileged entry with interrupts masked.
    // Free-running core clock, no exception. Start at zero.
    #[expect(unsafe_code)]
    unsafe {
        CTRL.write_volatile(0);
        LOAD.write_volatile(MASK);
        VAL.write_volatile(0);
        CTRL.write_volatile(5);
    }

    sar::setup();
    // SAFETY: all fields were initialized above.
    unsafe { (*menu).poll() };
}

const FOREGROUND_USED: usize = core::mem::size_of::<DeviceMenu>();
const _: () = {
    use opendac::nano_layout::{FOREGROUND_ALIGN, FOREGROUND_BYTES};
    assert!(FOREGROUND_USED <= FOREGROUND_BYTES as usize);
    assert!(core::mem::align_of::<DeviceMenu>() <= FOREGROUND_ALIGN as usize);
};

#[expect(unsafe_code)]
unsafe extern "C" {
    static mut __foreground_start:
        [core::mem::MaybeUninit<u8>; opendac::nano_layout::FOREGROUND_BYTES as usize];
}

/// Called exactly once by Reset after Loader handoff and CAL retention.
#[inline(never)]
#[expect(unsafe_code)]
unsafe fn initialize() -> &'static mut DeviceMenu {
    let (ready, dac_id) = dac_control::probe_ready();
    let proof = size::run();
    let ready = ready && proof.passed();

    let dev = (&raw mut __foreground_start).cast::<DeviceMenu>();
    // SAFETY: the linker reserves aligned space and Reset grants exclusive
    // ownership to this call. Neither CAL nor interrupts use the arena.
    // Initialize every field before creating a reference.
    let dev = unsafe {
        initialize_fields!(dev, DeviceMenu {
            preferences: write Default::default(),
            peq: write Default::default(),
            shutdown: write Default::default(),
            proof: write proof,
            menu: with start,
            usb: write usb::Usb::new(),
            next_read_probe: write 0,
            file_resets: write 0,
            file_internal_mhz: write 0,
            file_sd_width: write 0,
            file_profile: write [[[0; 3]; 4]; 3],
            dac_profile: write Default::default(),
            frame: write Framebuffer::default(),
            revision: write 1,
            oled_healthy: write false,
            panel_bank: write false,
            panel_right: write false,
            inputs: write 0,
            loader_at_us: write None,
            usb_switch_at_us: write None,
            dac_id: write dac_id,
        });
        &mut *dev
    };
    dev.menu.tools.slot.session.publish();
    dev.menu.tools.ready = ready;
    dev.menu.tools.ui.enable_usb();
    dev.show_control_status();
    dev
}

#[path = "usb/modes.rs"]
mod usb_modes;
use opendac::ui::UsbMode;

impl DeviceMenu {
    fn poll_media(&mut self, media_deadline: &mut u64) {
        let t = &mut self.menu.tools;
        if self.loader_at_us.is_some() {
            if !self.request_quiescence() {
                self.loader_at_us = None;
                self.usb.refuse_loader();
            }
        } else if self.proof.passed()
            && (!self.usb.control_pending() || self.menu.now_us >= *media_deadline)
        {
            // Avoid blocking EP0 partway through a handshake during
            // mount or prefill. Bound the delay even on USB disconnect.
            self.menu.dirty |= t.slot.poll(&mut t.ui, self.menu.now_us, t.ready);

            if self.usb.is_control() && self.menu.tools.ui.usb_mode() == UsbMode::Control {
                self.service_peq();
            }
            self.run_native();
            if self.usb.is_control()
                && self.menu.tools.ui.usb_mode() == UsbMode::Control
                && !self.power_stopping()
                && self.loader_at_us.is_none()
                && self.menu.tools.pending.is_none()
                && !self.menu.tools.slot.native_quarantined()
            {
                let t = &mut self.menu.tools;
                self.menu.dirty |= t.slot.peq_service(&mut t.ui, self.menu.now_us, 0);
            }

            *media_deadline = self.menu.now_us + 3000;
        }
    }
}

extern "C" fn run() -> bool {
    // SAFETY: Reset is the only caller and this loop keeps exclusive ownership.
    #[expect(unsafe_code)]
    let dev = unsafe { initialize() };

    if dev.proof.passed() {
        let t = &mut dev.menu.tools;
        dev.preferences.boot(&mut t.slot, &mut t.ui);
        t.slot.peq_boot(&mut t.ui);
        #[cfg(feature = "split-player")]
        t.slot.preload_screens();
        t.ui.equalizer().set_live_preview(true);
    }
    dev.menu.render(&mut dev.frame);
    update_panel(dev, true);

    let mut media_deadline = 0;
    loop {
        if !dev.power_stopping() {
            dev.menu.poll();
        }
        dev.poll_usb();
        dev.request_pending_power();
        if dev.power_stopping() {
            dev.menu.cancel_adc();
        }
        if dev.poll_power() {
            continue;
        }

        if dev.menu.tools.slot.native_quarantined() {
            if dev.menu.dirty {
                update_panel(dev, false);
            }
            continue;
        }
        if !dev.usb.control_pending() && dev.loader_at_us.is_none() {
            let t = &mut dev.menu.tools;
            if !t.slot.native_busy() && t.pending.is_none() {
                dev.preferences
                    .poll(&mut t.slot, &t.ui, dev.menu.now_us, false);
            }
        }
        dev.switch_usb();

        dev.poll_media(&mut media_deadline);
        if dev.power_stopping() {
            continue;
        }

        if dev.loader_at_us.is_some_and(|at| dev.menu.now_us >= at) {
            dev.menu.cancel_adc();
            reset_to_rom(true);
        }
        if dev.menu.dirty {
            update_panel(dev, false);
        }
    }
}

#[inline(never)]
fn render_panel(
    dev: &mut DeviceMenu,
    service: Option<&mut dyn FnMut(&mut usb::Usb)>,
) -> Option<Refresh> {
    if dev.menu.skip_panel() {
        return None;
    }
    let previous = dev.frame.clone();
    dev.menu.dirty = false;
    if let Some((stage, bars)) = dev.menu.preview {
        if let Some(service) = service {
            opendac::ui::display::draw_wheel_hold_serviced(
                &mut dev.frame,
                stage,
                bars,
                &mut || service(&mut dev.usb),
            );
        } else {
            draw_wheel_hold(&mut dev.frame, stage, bars);
        }
    } else if let Some(service) = service {
        dev.menu
            .tools
            .ui
            .render_during_playback(&mut dev.frame, &mut || service(&mut dev.usb));
    } else {
        dev.menu.render(&mut dev.frame);
    }
    let right = dev.menu.tools.ui.wheel_right();
    let pages = if right != dev.panel_right {
        15
    } else {
        dev.frame.changed_pages(&previous)
    };
    if pages == 0 {
        return None;
    }
    dev.revision = dev.revision.wrapping_add(1);
    dev.panel_right = right;
    dev.oled_healthy.then(|| {
        Refresh::display(pages, dev.menu.tools.ui.stage_navigation(), dev.panel_bank)
            .oriented(dev.menu.tools.ui.wheel_right())
    })
}

#[inline(never)]
fn update_panel(dev: &mut DeviceMenu, initial: bool) {
    if initial {
        if !dev.menu.skip_panel() {
            let mut panel_frame = dev.frame.clone();
            if !dev.menu.tools.ui.wheel_right() {
                panel_frame.rotate_180();
            }
            dev.oled_healthy = show_with(dev, &panel_frame);
            dev.panel_right = dev.menu.tools.ui.wheel_right();
        }
    } else if let Some(mut refresh) = render_panel(dev, None) {
        let panel_frame = dev.frame.clone();
        while dev.oled_healthy && !refresh.complete() {
            dev.oled_healthy = refresh.step(dev, &panel_frame);
        }
        if dev.oled_healthy {
            dev.panel_bank = refresh.target_bank();
        }
    }
}

fn reset_to_rom(loader: bool) -> ! {
    const REMAP: *mut u32 = GRF_INTER_CON as *mut u32;
    const VTOR: *mut u32 = SCB_VTOR as *mut u32;
    const PMU_SYS_REG3: *mut u32 = (PMU_BASE + 0x4c) as *mut u32;
    const AIRCR: *mut u32 = SCB_AIRCR as *mut u32;

    // SAFETY: aligned MMIO in privileged Thread mode with interrupts masked.
    // Apply the stock ROM remap and request, documented in usb-loader-return.md.
    #[expect(unsafe_code)]
    unsafe {
        REMAP.write_volatile(1 << 24); // Write-enable for noc_remap, selecting ROM at zero.
        VTOR.write_volatile(0);
        // Only the explicit Loader command requests service mode. Normal
        // restart follows the stock reset path without writing a boot flag.
        if loader {
            PMU_SYS_REG3.write_volatile(0xffff_18af);
        }
        core::arch::asm!("dsb sy", "isb sy", options(nostack, preserves_flags));
        // Cortex-M3 AIRCR key and SYSRESETREQ. Leave the debug-only bits clear.
        AIRCR.write_volatile(0x05fa_0004);
        core::arch::asm!("dsb sy", options(nostack, preserves_flags));
    }
    loop {
        core::hint::spin_loop();
    }
}

// SAFETY: Reset installs MSP, PSP and the exception vectors before entering Rust.
#[expect(unsafe_code)]
mod image_symbols {
    use super::*;

    core::arch::global_asm!(
        r#"
        .section .exceptions, "a"
        .rept 5
        .word fault
        .endr
        .zero 16
        .word fault, fault, 0, fault, fault
        .rept 6
        .word fault
        .endr
        .word engine_dma_irq
        .rept 233
        .word fault
        .endr

        .section .text.startup, "ax"
        .global __foreground_used
        .set __foreground_used, {foreground_used}
        .global ENGINE_IRQ
        .set ENGINE_IRQ, 1
        .thumb
        .global Reset
        .thumb_func
    Reset:
        cpsid i
        ldr r0, =__vectors
        ldr r1, [r0]
        msr msp, r1
        movs r1, #0
        msr control, r1
        isb
        ldr r1, =__crash_base
        movs r2, #0
        str r2, [r1, #{crash_session_offset}]
        ldr r1, ={vtor}
        str r0, [r1]
        dsb
        isb
        mov r1, sp
        ldr r0, =__stack_floor
        ldr r2, = {stack_fill}
    3:  str r2, [r0], #4
        cmp r0, r1
        blo 3b
        ldr r1, =__engine_psp_top
        sub.w r0, r1, #{process_stack_bytes}
    4:  str r2, [r0], #4
        cmp r0, r1
        blo 4b
        msr psp, r1
        movs r1, #2
        msr control, r1
        isb
        .if {split_player}
        movs r0, #0
        bl recheck_companion
        .global companion_validated
        .thumb_func
    companion_validated:
        bl companion_entry
        b idle

        /* Resident entry shared by Reset and the high-RAM probe. */
        .global recheck_companion
        .thumb_func
    recheck_companion:
        cbnz r0, .Lcompanion_rejected
        ldr r0, =__cal_module_load
        ldr r1, =__companion_end
        ldr r2, =0x811c9dc5
        ldr r3, =0x01000193
    5:  ldr r12, [r0], #4
        eor.w r2, r2, r12
        mul r2, r2, r3
        cmp r0, r1
        blo 5b
        ldr r0, =__companion_checksum
        ldr r0, [r0]
        cmp r2, r0
        bne .Lcompanion_rejected
        dsb
        isb
        bx lr

        .global companion_rejected
        .thumb_func
    companion_rejected:
    .Lcompanion_rejected:
        cpsid i
        ldr r0, ={remap}
        ldr r1, =0x01000000
        str r1, [r0]
        ldr r0, ={vtor}
        movs r1, #0
        str r1, [r0]
        ldr r0, ={loader_request}
        ldr r1, =0xffff18af
        str r1, [r0]
        dsb
        isb
        ldr r0, ={aircr}
        ldr r1, =0x05fa0004
        str r1, [r0]
        dsb
        b idle

        .else
        bl {run}
        .endif
        .global idle
        .thumb_func
    idle:
    0:  b 0b

        .if {split_player}
        .section .text.companion_entry, "ax"
        .global companion_entry
        .thumb_func
    companion_entry:
        b.w {run}

        .section .companion_checksum, "a"
        .balign 4
        .global __companion_checksum
    __companion_checksum:
        .word 0
        .endif
        "#,
        crash_session_offset = const opendac::nano_layout::CRASH_SESSION_OFFSET,
        vtor = const SCB_VTOR,
        remap = const GRF_INTER_CON,
        loader_request = const PMU_BASE + 0x4c,
        aircr = const SCB_AIRCR,
        stack_fill = const opendac::nano_layout::STACK_FILL,
        process_stack_bytes = const opendac::nano_layout::PROCESS_STACK_BYTES,
        run = sym run,
        foreground_used = const FOREGROUND_USED,
        split_player = const cfg!(feature = "split-player") as u8,
    );
}
