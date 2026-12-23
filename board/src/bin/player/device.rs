use super::*;
use opendac_board::registers::{
    GPIO0_DATA, GPIO0_DIRECTION, GPIO0_EXT_PORT, GRF_GPIO0D_IOMUX, GRF_INTER_CON, PMU_BASE,
    SCB_AIRCR, SCB_VTOR, SYSTICK_CTRL, SYSTICK_LOAD, SYSTICK_VAL, USB_BASE, USB_GINTSTS,
};

use opendac::device_protocol;

use opendac::ui::Event;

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
        // Exclusive converter ownership, PRIMASK stays set. See docs/adc.md.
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

    #[inline(never)]
    fn wait_for_sample(limit: usize) -> Result<u16, u8> {
        // SAFETY: called only with the ADC powered and owned by this module.
        #[expect(unsafe_code)]
        unsafe {
            let mut ctrl = 0;
            for _ in 0..limit {
                ctrl = CONTROL.read_volatile();
                if ctrl & (1 << 6) != 0 && STATUS.read_volatile() & 1 == 0 {
                    return Ok((DATA.read_volatile() & 0x3ff) as u16);
                }
            }
            Err(ctrl as u8)
        }
    }

    #[inline(never)]
    fn retry_if_idle(ctrl: u8) {
        // SAFETY: same exclusive ownership as sample, channel still powered.
        #[expect(unsafe_code)]
        unsafe {
            if ctrl == 0x29 && STATUS.read_volatile() & 1 == 0 {
                CONTROL.write_volatile(0x39);
            }
        }
    }

    // One conversion phase per music control tick. Never busy-wait while
    // the DAC consumes a 16-frame FIFO. Leave the ADC off on every exit.

    pub fn music_sample(phase: &mut u8, cancel: bool) -> Option<u16> {
        // SAFETY: same converter ownership and SOC interlock as sample().
        #[expect(unsafe_code)]
        unsafe {
            if cancel {
                if *phase != 0 {
                    CONTROL.write_volatile(0);
                }
                *phase = 0;
            } else if *phase == 0 {
                CONTROL.write_volatile(0x29);
                *phase = 1;
            } else if let Ok(value) = wait_for_sample(1) {
                CONTROL.write_volatile(0);
                *phase = 0;
                return Some(value);
            } else if *phase == 1 {
                retry_if_idle(CONTROL.read_volatile() as u8);
                *phase = 2;
            } else {
                CONTROL.write_volatile(0);
                *phase = 0;
            }
        }
        None
    }

    pub fn sample() -> Result<u16, u8> {
        // SAFETY: aligned SARADC registers after setup. TRM §§17.4–17.6.
        #[expect(unsafe_code)]
        unsafe {
            CONTROL.write_volatile(0x29);
            let result = wait_for_sample(1024).or_else(|ctrl| {
                // Only issue SOC on an idle, powered channel.
                retry_if_idle(ctrl);
                wait_for_sample(7168)
            });
            // Clear completion, disable interrupt source and power down.
            CONTROL.write_volatile(0);
            result
        }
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

#[derive(Default)]
struct Menu {
    tools: tools::Tools,
    controls: Controls,
    last: u32,
    remainder: u32,
    now_us: u64,
    sub_ms_us: u32,

    next_tx_input_us: u64,
    power: StartupKey,
    wheel_pressed_at: Option<u64>,
    standby_due: bool,
    play: StartupKey,

    ladder: Ladder,

    next_sample: u64,

    adc_failures: u8,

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

        self.poll_ladder(pins);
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

        // Time the physical press across Back, screen wake and USB teardown.
        // Latch the request so release during disconnect cannot cancel it.
        if inputs.wheel {
            let start = *self.wheel_pressed_at.get_or_insert(self.now_us);
            if self.now_us - start >= 5_000_000 {
                self.standby_due = true;
                // Let the current USB owner unwind before requesting power changes.
                self.tools.ui.set_usb_mode(UsbMode::Control);
            }
        } else {
            self.wheel_pressed_at = None;
        }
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

                self.tools.input(event, self.now_us);

                self.dirty = true;
            }
        });
    }

    fn poll_tx_keys(&mut self) {
        // Keep the TX callback bounded to GPIO and the existing key decoder.
        if self.now_us >= self.next_tx_input_us {
            self.next_tx_input_us = self.now_us + 500;
            self.poll_keys(Self::pins(), true);
        }
    }

    fn poll_ladder(&mut self, pins: u32) {
        if pins & (1 << 1) == 0 {
            self.ladder.inhibit();
            return;
        }
        if self.now_us < self.next_sample {
            return;
        }
        let Ok(raw) = sar::sample() else {
            // A missing sample invalidates any pending press. Require a
            // new stable idle period before accepting another gesture.
            self.ladder.inhibit();
            self.adc_failures += 1;
            self.next_sample = if self.adc_failures >= 3 {
                u64::MAX
            } else {
                self.now_us + 50_000
            };
            return;
        };
        // Match the original working menu's 480,000-cycle scan spacing.
        self.adc_failures = 0;
        self.next_sample = self.now_us + 10_000;
        if let Some(event) = self.ladder.sample(raw) {
            self.tools.input(event, self.now_us);
            self.dirty = true;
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
    tools: &'a mut super::tools::Tools,
    stop: bool,
    low_writes: u8,
}

impl Registers for NativePanel<'_> {
    fn read(&mut self, address: u32) -> u32 {
        PanelPins.read(address)
    }

    fn write(&mut self, address: u32, value: u32) {
        PanelPins.write(address, value);
        // Extend SCL low every other bit without sampling input or SD.
        if value & (1 << 25) != 0 {
            self.low_writes += 1;
            if self.low_writes == 4 {
                self.low_writes = 0;
                self.tools.native_audio(self.stop);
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
    shutdown: shutdown::Shutdown,
    proof: size::Proof,
    #[cfg(feature = "ram-observe")]
    boot_ram: ram_observe::Sample,

    menu: Menu,
    usb: usb::Usb,
    frame: Framebuffer,
    revision: u32,
    oled_healthy: bool,
    panel_bank: bool,
    inputs: u32,
    loader_at_us: Option<u64>,

    usb_switch_at_us: Option<u64>,

    dac_id: Option<[u8; 3]>,
}

#[cfg(feature = "ram-observe")]
#[path = "device/ram_observe.rs"]
mod ram_observe;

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

fn start() -> Menu {
    let mut menu = Menu {
        controls: Controls::two_edges_per_detent(),
        ..Menu::default()
    };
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
    menu.poll();
    menu
}

#[inline(never)]
fn initialize(#[cfg(feature = "ram-observe")] boot_ram: ram_observe::Sample) -> DeviceMenu {
    let (ready, dac_id) = dac_control::probe_ready();

    let proof = size::run();

    let ready = ready && proof.passed();
    let dev = DeviceMenu {
        shutdown: Default::default(),
        proof,
        #[cfg(feature = "ram-observe")]
        boot_ram,

        menu: start(),
        usb: usb::Usb::new(),

        frame: Framebuffer::default(),
        revision: 1,
        oled_healthy: false,
        panel_bank: false,
        inputs: 0,
        loader_at_us: None,

        usb_switch_at_us: None,

        dac_id,
    };

    let mut dev = dev;
    dev.menu.tools.slot.session.publish();
    // The USB mirror keeps the UI orientation. Rotate only the panel copy.

    {
        dev.menu.tools.ready = ready;
    }

    {
        dev.menu.tools.ui.enable_usb();
        dev.show_control_status();
    }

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

            self.run_native();

            *media_deadline = self.menu.now_us + 3000;
        }
    }
}

extern "C" fn run() -> bool {
    // Reset has installed the stacks and exception vectors. Capture the
    // handoff before DAC probing, the RX proof, and peripheral setup.
    #[cfg(feature = "ram-observe")]
    let boot_ram = ram_observe::sample();
    let mut dev = initialize(
        #[cfg(feature = "ram-observe")]
        boot_ram,
    );

    dev.menu.render(&mut dev.frame);
    update_panel(&mut dev, true);

    let mut media_deadline = 0;
    loop {
        if !dev.power_stopping() {
            dev.menu.poll();
        }
        dev.poll_usb();
        dev.request_wheel_standby();
        if dev.poll_power() {
            continue;
        }

        if dev.menu.tools.slot.native_quarantined() {
            if dev.menu.dirty {
                update_panel(&mut dev, false);
            }
            continue;
        }
        dev.switch_usb();

        dev.poll_media(&mut media_deadline);
        if dev.power_stopping() {
            continue;
        }

        if dev.loader_at_us.is_some_and(|at| dev.menu.now_us >= at) {
            enter_loader();
        }
        if dev.menu.dirty {
            update_panel(&mut dev, false);
        }
    }
}

// Keep the second framebuffer off the stack during PCM service.

#[inline(never)]
fn update_panel(dev: &mut DeviceMenu, initial: bool) {
    if dev.menu.skip_panel() {
        return;
    }
    let mut panel_frame = dev.frame.clone();
    if initial {
        panel_frame.rotate_180();
        dev.oled_healthy = show_with(dev, &panel_frame);
    } else {
        dev.menu.dirty = false;
        dev.menu.render(&mut panel_frame);
        if panel_frame != dev.frame {
            let mut refresh = Refresh::display(
                panel_frame.changed_pages(&dev.frame),
                dev.menu.tools.ui.stage_navigation(),
                dev.panel_bank,
            );
            dev.frame.clone_from(&panel_frame);
            dev.revision = dev.revision.wrapping_add(1);
            if dev.oled_healthy {
                while dev.oled_healthy && !refresh.complete() {
                    dev.oled_healthy = refresh.step(dev, &panel_frame);
                }
                if dev.oled_healthy {
                    dev.panel_bank = refresh.target_bank();
                }
            }
        }
    }
}

fn enter_loader() -> ! {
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
        PMU_SYS_REG3.write_volatile(0xffff_18af);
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
        bl {run}


        .global idle
        .thumb_func
    idle:
    0:  b 0b

        "#,
        crash_session_offset = const opendac::nano_layout::CRASH_SESSION_OFFSET,
        vtor = const SCB_VTOR,
        stack_fill = const opendac::nano_layout::STACK_FILL,
        process_stack_bytes = const opendac::nano_layout::PROCESS_STACK_BYTES,
        run = sym run,
    );
}
