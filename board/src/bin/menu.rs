#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

use echolab::ui::Framebuffer;
#[cfg(all(feature = "audio-engine-irq", feature = "live-dma-trial"))]
compile_error!("select either the IRQ player or the TXR2 monitor");
#[cfg(all(feature = "live-edit64", feature = "live-matrix64"))]
compile_error!("select only one buffered source");
#[cfg(all(feature = "live-buffer64", feature = "live-gain"))]
compile_error!("buffer qualification requires muted baseline only");

#[cfg(all(
    feature = "live-wide",
    any(feature = "legacy-menu", feature = "live-stock")
))]
compile_error!("64 KiB requires a native Live image");

#[cfg(all(target_os = "none", feature = "live-wide"))]
#[path = "menu/size.rs"]
mod size;
#[cfg(all(feature = "live-dma64", feature = "live-rx"))]
compile_error!("DMA handoff requires a profile without audio startup");
#[cfg(all(target_os = "none", feature = "live-dma64"))]
#[path = "menu/handoff.rs"]
mod handoff;
#[cfg(all(
    any(target_os = "none", not(feature = "probe")),
    any(not(feature = "live-menu"), feature = "legacy-menu")
))]
use echolab::ui::Ui;

#[cfg(all(target_os = "none", feature = "live-rx", not(feature = "legacy-menu")))]
#[allow(dead_code)] // This binary uses the upright proof frame.
#[path = "hello/ack.rs"]
mod ack;

#[cfg(all(target_os = "none", feature = "live-native"))]
#[path = "menu/native.rs"]
mod native;
#[cfg(all(target_os = "none", feature = "live-native"))]
#[path = "menu/native_output.rs"]
mod native_output;

#[cfg(all(target_os = "none", not(feature = "legacy-menu")))]
#[path = "menu/usb.rs"]
mod usb;

#[cfg(all(feature = "live-menu", not(feature = "legacy-menu")))]
#[path = "menu/tools.rs"]
mod tools;

#[cfg(all(
    target_os = "none",
    feature = "live-menu",
    not(feature = "legacy-menu")
))]
#[path = "menu/media.rs"]
mod media;
#[cfg(all(
    target_os = "none",
    feature = "live-menu",
    not(feature = "legacy-menu")
))]
#[path = "menu/pcm.rs"]
mod pcm;
#[cfg(all(
    target_os = "none",
    feature = "live-menu",
    not(feature = "legacy-menu")
))]
#[path = "menu/queue.rs"]
mod queue;

#[cfg(all(
    target_os = "none",
    feature = "live-stock",
    not(feature = "legacy-menu")
))]
#[path = "menu/stock.rs"]
mod stock;

#[cfg(all(
    target_os = "none",
    feature = "live-stock",
    not(feature = "legacy-menu")
))]
core::arch::global_asm!(
    include_str!(concat!(env!("OUT_DIR"), "/stock.S")),
    options(raw)
);

#[cfg(not(target_os = "none"))]
fn main() {
    #[cfg(feature = "probe")]
    {
        let mut args = std::env::args().skip(1);
        let raw = args.next().unwrap();
        let sample = match raw.strip_prefix("err") {
            Some(ctrl) => Err(ctrl.parse().unwrap()),
            None => Ok(raw.parse().unwrap()),
        };
        let mut frame = Framebuffer::default();
        frame.input_probe(sample, args.next().unwrap().parse().unwrap());
        print_frame(frame);
    }
    #[cfg(not(feature = "probe"))]
    {
        use echolab::ui::Event;
        #[cfg(any(not(feature = "live-menu"), feature = "legacy-menu"))]
        let mut ui = Ui::default();
        #[cfg(all(feature = "live-menu", not(feature = "legacy-menu")))]
        let mut tools = tools::Tools::default();
        let mut fault = false;
        for arg in std::env::args().skip(1) {
            if arg == "adc-fault" {
                fault = true;
                continue;
            }
            let event = match arg.as_str() {
                "right" => Event::Rotate(1),
                "left" => Event::Rotate(-1),
                "select" => Event::Select,
                "back" => Event::Back,
                "play" => Event::Play,
                #[cfg(feature = "rocker")]
                "next" => Event::Next,
                #[cfg(feature = "rocker")]
                "previous" => Event::Previous,
                _ => panic!("unknown event: {arg}"),
            };
            #[cfg(any(not(feature = "live-menu"), feature = "legacy-menu"))]
            ui.input(ui.rocker_event(event));
            #[cfg(all(feature = "live-menu", not(feature = "legacy-menu")))]
            tools.input(event, 0);
        }
        let mut frame = Framebuffer::default();
        #[cfg(any(not(feature = "live-menu"), feature = "legacy-menu"))]
        ui.render(&mut frame);
        #[cfg(all(feature = "live-menu", not(feature = "legacy-menu")))]
        tools.render(&mut frame);
        if fault && cfg!(any(not(feature = "live-menu"), feature = "legacy-menu")) {
            frame.rocker_fault();
        }
        print_frame(frame);
    }
}

#[cfg(not(target_os = "none"))]
fn print_frame(frame: Framebuffer) {
    for page in 0..4 {
        for x in 0..128 {
            let byte = (0..8).fold(0u8, |value, bit| {
                value | (u8::from(frame.pixel(x, page * 8 + bit)) << bit)
            });
            print!("{byte:02x}");
        }
    }
    println!();
}

#[cfg(target_os = "none")]
mod target {
    use super::*;
    #[cfg(not(feature = "legacy-menu"))]
    use echolab::live;
    #[cfg(all(feature = "live-menu", not(feature = "legacy-menu")))]
    use echolab::ui::Event;
    #[cfg(feature = "rocker")]
    use echolab_board::adc::Ladder;
    use echolab_board::controls::{Controls, Inputs};
    use echolab_board::panel_bus::{Registers, refresh_with, show_with};
    use echolab_board::registers::{GPIO_EXT_PORT_OFFSET, GPIO2_BASE};

    // hello.ld emits SP and Reset. Cover the architectural maximum of 240 IRQs.
    // Privileged Thread entry. No Rust prologue until MSP and VTOR are in place.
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
        .if {dma_irq}
        .word txr2_irq
        .elseif {engine_irq}
        .word engine_dma_irq
        .else
        .word fault
        .endif
        .rept 233
        .word fault
        .endr

        .section .text.startup, "ax"
        .if {engine_irq}
        .global ENGINE_IRQ
        .set ENGINE_IRQ, 1
        .endif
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
        ldr r1, =0xe000ed08
        str r0, [r1]
        dsb
        isb
        .if {paint}
        mov r1, sp
        ldr r0, =__stack_floor
        ldr r2, =0xa5a5a5a5
    3:  str r2, [r0], #4
        cmp r0, r1
        blo 3b
        .endif
        .if {engine_irq}
        ldr r1, =__engine_psp_top
        sub.w r0, r1, #8192
    4:  str r2, [r0], #4
        cmp r0, r1
        blo 4b
        msr psp, r1
        movs r1, #2
        msr control, r1
        isb
        .endif
        bl {run}
        cbz r0, 1f

        .global idle
        .thumb_func
    idle:
    0:  b 0b

        .global fault
        .thumb_func
    fault:
    1:  cpsid i
    2:  b 2b
        "#,
        dma_irq = const cfg!(feature = "live-dma-trial") as u8,
        engine_irq = const cfg!(feature = "audio-engine-irq") as u8,
        paint = const cfg!(any(feature="live-buffer64",feature="live-menu")) as u8,
        run = sym run,
    );

    const CTRL: *mut u32 = 0xe000_e010usize as *mut u32;
    const LOAD: *mut u32 = 0xe000_e014usize as *mut u32;
    const VAL: *mut u32 = 0xe000_e018usize as *mut u32;
    const MASK: u32 = 0xff_ffff;
    const CYCLES_PER_US: u32 = 48; // HW 1.0.0 USB handoff. See docs/audio-hardware.md.

    #[cfg(feature = "rocker")]
    mod sar {
        const CONTROL: *mut u32 = 0x400d_0008usize as *mut u32;
        const STATUS: *const u32 = 0x400d_0004usize as *const u32;
        const DATA: *const u32 = 0x400d_0000usize as *const u32;

        pub fn setup() {
            // SAFETY: aligned masked writes from installed M1+a4e..a74.
            // Exclusive converter ownership, PRIMASK stays set. See docs/adc.md.
            unsafe {
                (0x4018_002cusize as *mut u32).write_volatile(0x00ff_0017);
                let reference = 0x5001_00ccusize as *mut u32;
                reference.write_volatile(0x000e_0006);
                reference.write_volatile(0x0070_0050);
                reference.write_volatile(0x0001_0001);
                (0x4018_0080usize as *mut u32).write_volatile(1 << 26);
                (0x4018_00a4usize as *mut u32).write_volatile(1 << 19);
                CONTROL.write_volatile(0);
            }
        }

        #[inline(never)]
        fn wait_for_sample(limit: usize) -> Result<u16, u8> {
            // SAFETY: called only with the ADC powered and owned by this module.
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
            unsafe {
                if ctrl == 0x29 && STATUS.read_volatile() & 1 == 0 {
                    CONTROL.write_volatile(0x39);
                }
            }
        }

        // One conversion phase per music control tick. Never busy-wait while
        // the DAC consumes a 16-frame FIFO. Leave the ADC off on every exit.
        #[cfg(all(feature = "live-menu", not(feature = "legacy-menu")))]
        pub fn music_sample(phase: &mut u8, cancel: bool) -> Option<u16> {
            // SAFETY: same converter ownership and SOC interlock as sample().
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
        #[cfg(any(not(feature = "live-menu"), feature = "legacy-menu"))]
        ui: Ui,
        #[cfg(all(feature = "live-menu", not(feature = "legacy-menu")))]
        tools: tools::Tools,
        controls: Controls,
        last: u32,
        remainder: u32,
        now_us: u64,
        sub_ms_us: u32,
        #[cfg(all(feature = "live-menu", not(feature = "legacy-menu")))]
        next_tx_input_us: u64,
        power: StartupKey,
        play: StartupKey,
        #[cfg(feature = "rocker")]
        ladder: Ladder,
        #[cfg(feature = "rocker")]
        next_sample: u64,
        #[cfg(feature = "rocker")]
        adc_failures: u8,
        #[cfg(feature = "probe")]
        reading: Option<(Result<u16, u8>, u16)>,
        #[cfg(feature = "probe")]
        next_frame: u64,
        dirty: bool,
        low_writes: u8,
    }

    impl Menu {
        fn render(&self, frame: &mut Framebuffer) {
            #[cfg(feature = "probe")]
            if let Some((sample, pins)) = self.reading {
                frame.input_probe(sample, pins);
                return;
            }
            #[cfg(any(not(feature = "live-menu"), feature = "legacy-menu"))]
            {
                self.ui.render(frame);
                #[cfg(feature = "rocker")]
                if self.adc_failures >= 3 && !self.ui.asleep() {
                    frame.rocker_fault();
                }
            }
            #[cfg(all(feature = "live-menu", not(feature = "legacy-menu")))]
            self.tools.render(frame);
        }

        fn advance_clock(&mut self) -> u32 {
            // SAFETY: aligned SysTick current value, initialized by start().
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
            #[cfg(feature = "probe")]
            if cfg!(feature = "probe") {
                if self.now_us >= self.next_sample {
                    // Bypass both the Play interlock and the decoder. A timeout
                    // still disables all further ADC access until reboot.
                    let raw = match self.reading {
                        Some((Err(ctrl), _)) => Err(ctrl),
                        _ => sar::sample(),
                    };
                    self.next_sample = self.now_us + 5_000;
                    let reading = (raw, pins as u16);
                    // Latch a first timeout even between display refreshes.
                    let failed = raw.is_err() && matches!(self.reading, Some((Ok(_), _)));
                    if failed || self.reading.is_none() || self.now_us >= self.next_frame {
                        self.dirty |= self.reading.is_some() && self.reading != Some(reading);
                        self.reading = Some(reading);
                        self.next_frame = self.now_us + 150_000;
                    }
                }
                return;
            }
            self.sub_ms_us += us;
            let elapsed = self.sub_ms_us / 1000;
            self.sub_ms_us %= 1000;
            if elapsed != 0 {
                #[cfg(any(not(feature = "live-menu"), feature = "legacy-menu"))]
                {
                    let asleep = self.ui.asleep();
                    self.ui.tick(elapsed);
                    self.dirty |= asleep != self.ui.asleep();
                }
                #[cfg(all(feature = "live-menu", not(feature = "legacy-menu")))]
                {
                    self.dirty |= self.tools.advance_ms(elapsed);
                }
            }

            self.poll_keys(pins, false);
            #[cfg(feature = "rocker")]
            self.poll_ladder(pins);
        }

        #[cfg_attr(
            all(feature = "live-menu", not(feature = "legacy-menu")),
            inline(never)
        )]
        fn pins() -> u32 {
            // SAFETY: aligned GPIO2 external port read.
            unsafe { ((GPIO2_BASE + GPIO_EXT_PORT_OFFSET) as *const u32).read_volatile() }
        }

        fn poll_keys(
            &mut self,
            pins: u32,
            #[cfg(all(feature = "live-menu", not(feature = "legacy-menu")))] tx: bool,
            #[cfg(any(not(feature = "live-menu"), feature = "legacy-menu"))] _tx: bool,
        ) {
            let inputs = Inputs {
                wheel: self.power.down(self.now_us, pins & (1 << 5) != 0),
                play: self.play.down(self.now_us, pins & (1 << 1) == 0),
                ..Inputs::default()
            }
            .with_gpio2(pins);
            #[cfg(all(feature = "live-menu", not(feature = "legacy-menu")))]
            let mut selected = false;
            self.controls.sample(self.now_us, inputs, |event| {
                #[cfg(any(not(feature = "live-menu"), feature = "legacy-menu"))]
                {
                    self.ui.input(event);
                    self.dirty = true;
                }
                #[cfg(all(feature = "live-menu", not(feature = "legacy-menu")))]
                {
                    if tx && !matches!(event, Event::Play | Event::Back) {
                        return;
                    }
                    // A chord cannot supply both gestures in the same sample.
                    if event == Event::Select {
                        selected = true;
                        if pins & (1 << 1) == 0 {
                            return;
                        }
                    }
                    if selected && event == Event::Play {
                        return;
                    }
                    #[cfg(feature = "live-player")]
                    let exit_usb = self.tools.ui.usb_mode() != UsbMode::LiveControl
                        && matches!(event, Event::Back | Event::Play);
                    self.tools.input(event, self.now_us);
                    #[cfg(feature = "live-player")]
                    if exit_usb {
                        self.tools.ui.set_usb_mode(UsbMode::LiveControl);
                    }
                    self.dirty = true;
                }
            });
        }

        #[cfg(all(feature = "live-menu", not(feature = "legacy-menu")))]
        fn poll_tx_keys(&mut self) {
            // Keep the TX callback bounded to GPIO and the existing key decoder.
            if self.now_us >= self.next_tx_input_us {
                self.next_tx_input_us = self.now_us + 500;
                self.poll_keys(Self::pins(), true);
            }
        }

        #[cfg(feature = "rocker")]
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
                #[cfg(any(not(feature = "live-menu"), feature = "legacy-menu"))]
                self.ui.input(self.ui.rocker_event(event));
                #[cfg(all(feature = "live-menu", not(feature = "legacy-menu")))]
                self.tools.input(event, self.now_us);
                self.dirty = true;
            }
        }
    }

    impl Menu {
        fn write_panel(&mut self, address: u32, value: u32) -> bool {
            match address {
                // SAFETY: aligned GPIO0 data, direction and display mux only.
                0x4016_0000 | 0x4016_0004 | 0x5001_000c => unsafe {
                    (address as *mut u32).write_volatile(value)
                },
                _ => panic!(),
            }
            // Extend only low clock periods. The frame in flight stays immutable.
            if address == 0x4016_0004 && value & (1 << 25) != 0 {
                self.low_writes += 1;
                if self.low_writes == 32 {
                    self.low_writes = 0;
                    self.poll();
                    return true;
                }
            }
            false
        }
    }

    // Avoid recursive USB polling and ADC scans inside the sliced writer.
    #[cfg(any(feature = "live-buffer64", feature = "live-flac"))]
    struct PanelPins;
    #[cfg(any(feature = "live-buffer64", feature = "live-flac"))]
    impl Registers for PanelPins {
        fn read(&mut self, address: u32) -> u32 {
            assert!(matches!(address, 0x4016_0004 | 0x4016_0050));
            // SAFETY: checked GPIO0 direction or external input.
            unsafe { (address as *const u32).read_volatile() }
        }
        fn write(&mut self, address: u32, value: u32) {
            assert_eq!(address, 0x4016_0004);
            // SAFETY: same exclusive GPIO0 direction access as Menu.
            unsafe { (address as *mut u32).write_volatile(value) }
        }
    }

    #[cfg(feature = "live-native")]
    struct NativePanel<'a> {
        tools: &'a mut super::tools::Tools,
        stop: bool,
        low_writes: u8,
    }

    #[cfg(feature = "live-native")]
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
                    self.tools.slot.native_audio(&self.tools.ui, self.stop);
                }
            }
        }
    }

    impl Registers for Menu {
        fn read(&mut self, address: u32) -> u32 {
            match address {
                // SAFETY: aligned GPIO0 data, direction and external port.
                0x4016_0000 | 0x4016_0004 | 0x4016_0050 => unsafe {
                    (address as *const u32).read_volatile()
                },
                _ => panic!(),
            }
        }

        fn write(&mut self, address: u32, value: u32) {
            self.write_panel(address, value);
        }
    }

    #[cfg(not(feature = "legacy-menu"))]
    struct LiveMenu {
        #[cfg(feature = "live-wide")]
        proof: size::Proof,
        #[cfg(feature = "live-dma64")]
        handoff: handoff::Handoff,
        #[cfg(feature = "live-buffer64")]
        stats: ack::buffered::Stats,
        #[cfg(feature = "live-matrix64")]
        matrix_id: u8,
        menu: Menu,
        usb: usb::Usb,
        frame: Framebuffer,
        revision: u32,
        oled_healthy: bool,
        inputs: u32,
        loader_at_us: Option<u64>,
        #[cfg(feature = "live-player")]
        usb_switch_at_us: Option<u64>,
        #[cfg(all(feature = "live-sustain", not(feature = "live-menu")))]
        muted: live::muted::Status,
        #[cfg(all(feature = "live-rail", not(feature = "live-menu")))]
        rail_state: u8,
        #[cfg(all(feature = "live-rail", not(feature = "live-menu")))]
        rail_error: u8,
        #[cfg(all(feature = "live-amp", not(feature = "live-menu")))]
        observed: u8,
        #[cfg(all(feature = "live-amp", not(feature = "live-menu")))]
        recovery: ack::AmpRecovery,
        #[cfg(all(feature = "live-observe", not(feature = "live-amp")))]
        observation: Option<[u8; 6]>,
        #[cfg(all(feature = "live-sustain", not(feature = "live-menu")))]
        start_at_us: u64,
        #[cfg(feature = "live-rx")]
        dac_id: Option<[u8; 3]>,
    }

    #[cfg(not(feature = "legacy-menu"))]
    impl LiveMenu {
        #[cfg(all(feature = "live-rail", not(feature = "live-menu")))]
        fn run_rail(&mut self) {
            if self.rail_state != 1 {
                return;
            }
            if self.loader_at_us.is_some() {
                self.rail_state = 5;
                self.rail_error = 39;
                return;
            }
            if self.menu.now_us < self.start_at_us {
                return;
            }
            self.rail_state = 2;
            match ack::rail(
                #[cfg(feature = "live-amp")]
                &mut self.observed,
                #[cfg(feature = "live-amp")]
                &mut self.recovery,
            ) {
                Ok(()) => self.rail_state = 4,
                Err(code) => {
                    self.rail_state = 5;
                    self.rail_error = code;
                }
            }
        }

        #[cfg(all(feature = "live-sustain", not(feature = "live-amp")))]
        fn run_muted(&mut self) {
            // Only enter from the outer loop, never recursively from EP0 or OLED I/O.
            if self.muted.state != 1
                || self.loader_at_us.is_some()
                || self.menu.now_us < self.start_at_us
            {
                return;
            }
            self.muted.state = 2;
            let start = self.menu.now_us;
            #[cfg(feature = "live-observe")]
            let mut observation = [0; 6];
            #[cfg(feature = "live-buffer64")]
            let result = self.buffered();
            #[cfg(not(feature = "live-buffer64"))]
            let result = ack::sustained(
                &mut |frames| {
                    self.muted.frames = frames;
                    // Defer ADC, rendering and physical input until TX has stopped.
                    // Keep the wrapping core timer and the USB endpoint serviced.
                    self.menu.advance_clock();
                    self.poll_usb();
                    self.muted.state == 3 || self.loader_at_us.is_some()
                },
                #[cfg(feature = "live-observe")]
                &mut observation,
            );
            self.menu.sub_ms_us += (self.menu.now_us - start) as u32;
            match result {
                Ok(flags) => {
                    #[cfg(feature = "live-observe")]
                    if flags == [0; 4] {
                        self.observation = Some(observation);
                    }
                    self.muted.flags = flags;
                    self.muted.state = if flags == [0; 4] { 4 } else { 5 };
                }
                Err(code) => {
                    self.muted.error = code;
                    self.muted.state = 5;
                }
            }
        }

        #[cfg(feature = "live-menu")]
        #[inline(never)]
        fn run_tool(&mut self) {
            if self.menu.now_us < self.menu.tools.start_us {
                return;
            }
            let Some(signal) = self.menu.tools.pending.take() else {
                return;
            };
            if self.loader_at_us.is_some() || !self.menu.tools.ready {
                return;
            }
            self.menu.tools.active = true;
            self.menu.tools.stop = false;
            let mut recovery = [0; 11];
            let (fault, frames, _) = ack::play_tool(signal, &mut recovery, |_| {
                self.menu.advance_clock();
                self.poll_usb();
                self.menu.poll_tx_keys();
                self.menu.tools.stop
            });
            // Never retry a failed power transition on the next key press.
            self.menu.tools.finish(signal, frames, fault);
            self.menu.dirty = true;
            self.menu.advance_clock();
        }

        #[cfg(all(feature = "live-menu", not(feature = "audio-engine")))]
        #[inline(never)]
        fn run_music(&mut self) {
            use echolab::ui::Transport;
            let t = &mut self.menu.tools;
            if self.loader_at_us.is_some() || !t.ready {
                return;
            }
            let Some(pcm) = t.slot.prepared(&mut t.ui, self.menu.now_us) else {
                return;
            };
            t.slot.running = true;
            t.stop = false;
            let mut next = 0;
            let mut controls = 0;
            #[cfg(feature = "rocker")]
            let mut phase = 0;
            let mut last_tick = self.menu.now_us;
            let mut stopping = false;
            let mut refresh = 0;
            #[cfg(feature = "live-flac")]
            let mut panel: Option<echolab_board::panel_bus::Refresh> = None;
            let mut recovery = [0; 11];
            let (fault, timed) = ack::play_music(&mut recovery, |active| {
                let now = self.menu.now_us;
                self.menu.advance_clock();
                if active {
                    let mut p = pcm.borrow_mut();
                    p.active = true;
                    if p.pump() {
                        p.active = false;
                        return true;
                    }
                    if p.sent < next && !p.paused && !stopping {
                        return false;
                    }
                    next = p.sent + 2;
                }
                self.poll_usb();
                if !active {
                    self.menu.poll_tx_keys();
                } else if now >= controls {
                    controls = now + 1000;
                    let pins = Menu::pins();
                    self.menu.poll_keys(pins, false);
                    pcm.borrow_mut().pump();
                    #[cfg(feature = "rocker")]
                    if pins & 2 == 0 {
                        sar::music_sample(&mut phase, true);
                        self.menu.ladder.inhibit();
                    } else if now >= self.menu.next_sample {
                        if let Some(raw) = sar::music_sample(&mut phase, false)
                            && let Some(event) = self.menu.ladder.sample(raw)
                        {
                            self.menu.tools.input(event, now);
                            self.menu.dirty = true;
                        }
                        if phase == 0 {
                            self.menu.next_sample = now + 10000;
                        }
                    }
                    let elapsed = (now - last_tick) / 1000;
                    last_tick += elapsed * 1000;
                    let elapsed = elapsed as u32;
                    self.menu.dirty |= self
                        .menu
                        .tools
                        .ui
                        .next_change_ms()
                        .is_some_and(|ms| ms <= elapsed);
                    self.menu.dirty |= self.menu.tools.advance_ms(elapsed);
                }
                let t = &mut self.menu.tools;
                if !active {
                    return self.loader_at_us.is_some()
                        || t.stop
                        || t.ui.music_playing_index().is_none();
                }
                {
                    let mut p = pcm.borrow_mut();
                    p.controls(
                        t.ui.music_volume(),
                        !stopping && t.ui.transport() == Some(Transport::Paused),
                    );
                    p.pump();
                    t.slot.stats[0] = p.sent;
                    t.slot.stats[2] = p.min_words;
                }
                // Keep the mirror frozen for the OLED while servicing the PCM FIFO.
                #[cfg(feature = "live-flac")]
                if let Some(transfer) = &mut panel {
                    self.oled_healthy = transfer.step(&mut PanelPins, &self.frame);
                    if transfer.complete() || !self.oled_healthy {
                        panel = None;
                    }
                    pcm.borrow_mut().pump();
                }
                if !stopping
                    && (self.loader_at_us.is_some()
                        || t.stop
                        || !t
                            .slot
                            .refill(&mut t.ui, &mut self.usb, &mut self.menu.dirty))
                {
                    stopping = true;
                    pcm.borrow_mut().drain();
                }
                // Refill detects track replacement before the old clock can be published.
                #[cfg(feature = "live-flac")]
                let panel_idle = panel.is_none();
                #[cfg(not(feature = "live-flac"))]
                let panel_idle = true;
                if !stopping
                    && panel_idle
                    && t.ui.music_playing_index().is_some()
                    && (self.menu.dirty || now >= refresh && t.ui.music_now_playing())
                {
                    refresh = now + 400_000;
                    let changed =
                        t.ui.set_music_progress(t.slot.stats[0] / 48, t.slot.stats[1] / 48);
                    if changed || self.menu.dirty {
                        t.ui.render_music_serviced(&mut self.frame, t.slot.title(&t.ui), || {
                            pcm.borrow_mut().pump();
                        });
                        self.revision = self.revision.wrapping_add(1);
                        self.menu.dirty = false;
                        #[cfg(feature = "live-flac")]
                        if self.oled_healthy {
                            panel = Some(Default::default());
                        }
                    }
                }
                false
            });
            #[cfg(feature = "live-flac")]
            if let Some(mut transfer) = panel {
                while self.oled_healthy && !transfer.complete() {
                    self.oled_healthy = transfer.step(&mut PanelPins, &self.frame);
                }
            }
            #[cfg(feature = "rocker")]
            sar::music_sample(&mut phase, true);
            let t = &mut self.menu.tools;
            let mut p = pcm.borrow_mut();
            p.active = false;
            t.slot.stats[0] = p.sent;
            t.slot.stats[5] = u32::from(fault);
            t.slot.stats[6] = u32::from(p.error);
            t.slot.stats[7] = u32::from(timed);
            t.slot.recovery = recovery;
            t.ready &= fault == 0 && p.error == 0;
            t.slot.finish(&mut t.ui, !t.ready);
            self.menu.dirty = true;
            self.menu.advance_clock();
        }

        #[cfg(feature = "live-native")]
        #[inline(never)]
        fn run_native_music(&mut self) {
            use echolab_board::panel_bus::Refresh;
            if self.loader_at_us.is_some() || !self.menu.tools.ready {
                return;
            }
            let t = &mut self.menu.tools;
            t.stop = false;
            let before = t.ui.transport();
            if !t.slot.native_start(&mut t.ui, self.menu.now_us) {
                self.menu.dirty |= t.ui.transport() != before;
                return;
            }
            let mut panel: Option<Refresh> = None;
            let mut next_controls = 0;
            let mut next_refresh = 0;
            let mut last_tick = self.menu.now_us;
            #[cfg(feature = "rocker")]
            let mut phase = 0;
            while self.menu.tools.slot.native_busy() {
                let t = &mut self.menu.tools;
                self.menu.dirty |= t
                    .slot
                    .native_service(&mut t.ui, t.stop || self.loader_at_us.is_some());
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
                    let pins = Menu::pins();
                    self.menu.poll_keys(pins, false);
                    #[cfg(feature = "rocker")]
                    if pins & 2 == 0 {
                        sar::music_sample(&mut phase, true);
                        self.menu.ladder.inhibit();
                    } else if now >= self.menu.next_sample {
                        if let Some(raw) = sar::music_sample(&mut phase, false)
                            && let Some(event) = self.menu.ladder.sample(raw)
                        {
                            self.menu.tools.input(event, now);
                            self.menu.dirty = true;
                        }
                        if phase == 0 {
                            self.menu.next_sample = now + 10000;
                        }
                    }
                    let elapsed = ((now - last_tick) / 1000) as u32;
                    last_tick += u64::from(elapsed) * 1000;
                    let t = &mut self.menu.tools;
                    self.menu.dirty |= t.ui.next_change_ms().is_some_and(|ms| ms <= elapsed);
                    self.menu.dirty |= t.advance_ms(elapsed);
                    self.native_audio();
                }
                if let Some(transfer) = &mut panel {
                    if !controls_due {
                        continue;
                    }
                    let mut pins = NativePanel {
                        stop: self.menu.tools.stop || self.loader_at_us.is_some(),
                        tools: &mut self.menu.tools,
                        low_writes: 0,
                    };
                    self.oled_healthy = transfer.step(&mut pins, &self.frame);
                    if transfer.complete() || !self.oled_healthy {
                        panel = None;
                    }
                } else if self.menu.dirty || now >= next_refresh {
                    next_refresh = now + 400_000;
                    let t = &mut self.menu.tools;
                    let status = t.slot.native_status();
                    let rate = status[1].max(1);
                    let millis = |frames: u32| {
                        // Native rates are 88.2 or 96 kHz. Scale the
                        // remainder separately to keep this in 32 bits.
                        (frames / rate) * 1000 + (frames % rate) * 1000 / rate
                    };
                    let changed =
                        t.ui.set_music_progress(millis(status[2]), millis(status[3]));
                    if changed || self.menu.dirty {
                        t.slot.native_render(
                            &t.ui,
                            &mut self.frame,
                            t.stop || self.loader_at_us.is_some(),
                        );
                        self.revision = self.revision.wrapping_add(1);
                        self.menu.dirty = false;
                        if self.oled_healthy {
                            panel = Some(Refresh::default());
                        }
                    }
                }
            }
            if let Some(mut transfer) = panel {
                self.oled_healthy &= transfer.finish(&mut PanelPins);
            }
            #[cfg(feature = "rocker")]
            sar::music_sample(&mut phase, true);
            let t = &mut self.menu.tools;
            t.slot.native_finish(&mut t.ui, self.menu.now_us);
            self.menu.dirty = true;
            self.menu.advance_clock();
        }

        #[cfg(feature = "live-native")]
        fn native_audio(&mut self) {
            let t = &mut self.menu.tools;
            t.slot
                .native_audio(&t.ui, t.stop || self.loader_at_us.is_some());
        }

        #[cfg(feature = "live-menu")]
        fn check_usb_stop(&mut self) {
            const GOTGCTL: *const u32 = 0x6008_0000usize as *const u32;
            const GINTSTS: *const u32 = 0x6008_0014usize as *const u32;
            let check = self.usb.configured();
            #[cfg(feature = "live-native")]
            let check = check || (self.usb.running() && self.menu.tools.slot.native_busy());
            if check {
                // SAFETY: aligned USB core status registers. USB is running.
                let (session, irq) = unsafe { (GOTGCTL.read_volatile(), GINTSTS.read_volatile()) };
                if (self.usb.configured() && session & (1 << 19) == 0) || irq & (1 << 12) != 0 {
                    self.menu.tools.cancel();
                    #[cfg(feature = "live-native")]
                    if self.menu.tools.slot.native_busy() {
                        self.menu.tools.stop = true;
                    }
                }
            }
        }

        #[cfg(feature = "live-buffer64")]
        #[inline(never)]
        fn buffered(&mut self) -> Result<[u8; 4], u8> {
            use echolab_board::{panel_bus::Refresh, stream::dma::Block};
            unsafe extern "C" {
                static mut __pcm_blocks: [Block; 2];
            }
            if !self.proof.passed() || !self.usb.configured() {
                return Err(1);
            }
            // SAFETY: boot proof initialized the pool. Only this foreground
            // entry owns it, with no recursive starts, DMA or interrupts.
            let base = &raw mut __pcm_blocks;
            let blocks = unsafe { &mut *base };
            let mut refresh = Refresh::default();
            let mut stats = ack::buffered::Stats::default();
            let inputs = self.inputs;
            self.stats = Default::default();
            let result = ack::sustained(&mut ack::buffered::Run::prime(
                #[cfg(feature = "live-matrix64")]
                self.matrix_id,
                blocks,
                &mut stats,
                &mut |frames,
                      #[cfg(feature = "live-edit64")] source,
                      #[cfg(feature = "live-edit64")] produced| {
                    self.muted.frames = frames;
                    self.menu.advance_clock();
                    #[cfg(feature = "live-edit64")]
                    {
                        self.stats.edit.capture(source, produced);
                        self.poll_usb_inner(Some(source));
                    }
                    #[cfg(not(feature = "live-edit64"))]
                    self.poll_usb();
                    self.menu.poll_keys(Menu::pins(), true);
                    if self.oled_healthy {
                        self.oled_healthy = refresh.step(&mut PanelPins, &self.frame);
                    }
                    self.muted.state == 3 || self.loader_at_us.is_some() || !self.usb.configured()
                },
            ));
            self.oled_healthy &= refresh.finish(&mut PanelPins);
            stats.oled = refresh.bytes;
            stats.inputs = self.inputs.wrapping_sub(inputs);
            stats.fifo_errors = u32::from(result == Err(35));
            self.muted.frames = stats.frames;
            // SAFETY: reset painted the stack before Rust entry. Read only
            // the unused prefix below the current SP, capped at the stack top.
            let mut p = 0x0300_3000usize;
            while p < 0x0300_4000 && unsafe { (p as *const u32).read_volatile() } == 0xa5a5_a5a5 {
                p += 4
            }
            stats.stack = (0x0300_4000 - p) as u32;
            self.stats = stats;
            result
        }

        fn poll_usb(&mut self) {
            #[cfg(feature = "live-player")]
            if !self.usb.is_live() {
                return;
            }
            self.poll_usb_inner(
                #[cfg(feature = "live-edit64")]
                None,
            );
        }
        fn poll_usb_inner(
            &mut self,
            #[cfg(feature = "live-edit64")] mut source: Option<
                &mut echolab::diagnostics::transition::Source,
            >,
        ) {
            #[cfg(feature = "live-menu")]
            self.check_usb_stop();
            #[cfg(feature = "live-native")]
            let native_active = self.menu.tools.slot.native_busy();
            #[cfg(feature = "live-native")]
            let defer_reset = native_active && !self.menu.tools.slot.native_quarantined();
            let serve = |request: &live::Report| {
                #[cfg(feature = "live-wide")]
                if let Some(reply) = self.proof.reply(request) {
                    return reply;
                }
                #[cfg(feature = "live-native")]
                if request[0] == 1
                    && (request[1] == 0x14
                        || (cfg!(not(feature = "live-native-full")) && request[1] == 0x17))
                    && request[4..].iter().all(|&b| b == 0)
                {
                    let mut reply = *request;
                    reply[1] |= 0x80;
                    let slot = &self.menu.tools.slot;
                    #[cfg(feature = "live-native-full")]
                    let (magic, words) = (b"NTV1", slot.native_status());
                    #[cfg(not(feature = "live-native-full"))]
                    let (magic, words) = if request[1] == 0x14 {
                        (b"NTV1", slot.native_status())
                    } else {
                        (b"NTM1", slot.native_throughput())
                    };
                    reply[4..8].copy_from_slice(magic);
                    for (word, value) in reply[8..].chunks_exact_mut(4).zip(words) {
                        word.copy_from_slice(&value.to_le_bytes());
                    }
                    return reply;
                }
                #[cfg(feature = "live-native")]
                if request[..2] == [1, 0x15]
                    && (matches!(request[4], 0 | 1 | 0xff)
                        || (cfg!(feature = "audio-engine-output-irq") && request[4] == 2))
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
                        } else {
                            t.slot.native_output_mode =
                                native::OutputMode::from_request(request[4]);
                        }
                    }
                    reply[8] = t.slot.native_output_mode as u8;
                    return reply;
                }
                #[cfg(feature = "live-menu")]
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
                #[cfg(feature = "live-menu")]
                if request[..2] == [1, 18] && request[4..].iter().all(|&b| b == 0) {
                    let mut reply = *request;
                    reply[1] = 0x92;
                    reply[4..8].copy_from_slice(b"PCM1");
                    reply[40..51].copy_from_slice(&self.menu.tools.slot.recovery);
                    for (chunk, value) in reply[8..]
                        .chunks_exact_mut(4)
                        .zip(self.menu.tools.slot.stats)
                    {
                        chunk.copy_from_slice(&value.to_le_bytes());
                    }
                    #[cfg(feature = "live-player")]
                    self.menu.tools.slot.pcm_reserve(&mut reply[52..64]);
                    return reply;
                }
                #[cfg(feature = "live-menu")]
                {
                    // Selector 1 preserves both stack watermarks in the IRQ profile.
                    let stack_only = cfg!(feature = "audio-engine-irq") && request[4] == 1;
                    if request[..2] == [1, 17]
                        && (request[4] == 0 || stack_only)
                        && request[5..].iter().all(|&b| b == 0)
                        && !self.menu.tools.active
                        && !self.menu.tools.slot.running
                    {
                        let mut reply = super::media::status(request);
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
                #[cfg(feature = "live-dma64")]
                if let Some(reply) = self.handoff.reply(request, self.loader_at_us.is_some()) {
                    return reply;
                }
                #[cfg(feature = "live-edit64")]
                if request[1] == 15 {
                    let active = if self.muted.state == 2 && self.loader_at_us.is_none() {
                        source.as_deref_mut()
                    } else {
                        None
                    };
                    let hash = if self.muted.state == 4 {
                        self.stats.hash
                    } else {
                        0
                    };
                    if let Some(reply) =
                        self.stats
                            .edit
                            .reply(request, self.muted.frames, hash, active)
                    {
                        return reply;
                    }
                }
                #[cfg(feature = "live-matrix64")]
                if let Some(reply) = self.stats.matrix_reply(
                    request,
                    &mut self.matrix_id,
                    matches!(self.muted.state, 0 | 4),
                ) {
                    return reply;
                }
                #[cfg(feature = "live-buffer64")]
                if let Some(reply) = self.stats.reply(request) {
                    return reply;
                }
                #[cfg(all(feature = "live-rail", not(feature = "live-menu")))]
                {
                    #[cfg(feature = "live-tone")]
                    let (opcode, token) = (10, b"EchoLab 18dB");
                    #[cfg(all(feature = "live-amp", not(feature = "live-tone")))]
                    let (opcode, token) = (9, b"EchoLab Amps");
                    #[cfg(not(feature = "live-amp"))]
                    let (opcode, token) = (8, b"EchoLab Rail");
                    if request[..2] == [1, opcode] {
                        let valid = match request[4] {
                            0 => request[5..].iter().all(|&byte| byte == 0),
                            1 => {
                                &request[5..17] == token
                                    && request[17..].iter().all(|&byte| byte == 0)
                            }
                            _ => false,
                        };
                        if valid {
                            // Muted state zero also requires the startup RX proof to pass.
                            if request[4] == 1
                                && self.rail_state == 0
                                && self.muted.state == 0
                                && self.loader_at_us.is_none()
                            {
                                self.rail_state = 1;
                                self.start_at_us = self.menu.now_us + 20_000;
                            }
                            let mut reply = [0; live::REPORT_LEN];
                            reply[..6].copy_from_slice(&[
                                1,
                                0x80 | opcode,
                                request[2],
                                request[3],
                                self.rail_state,
                                self.rail_error,
                            ]);
                            #[cfg(feature = "live-amp")]
                            {
                                if (42..=54).contains(&(self.rail_error & 0x7f)) {
                                    reply[6] = self.observed;
                                }
                                if self.rail_state == 5 {
                                    reply[7..18].copy_from_slice(&self.recovery);
                                }
                            }
                            return reply;
                        }
                    }
                }
                #[cfg(all(feature = "live-rail", not(feature = "live-amp")))]
                let muted_start_allowed = self.rail_state == 0;
                #[cfg(all(feature = "live-sustain", not(feature = "live-rail")))]
                let muted_start_allowed = true;
                #[cfg(all(feature = "live-sustain", not(feature = "live-amp")))]
                if let Some(cmd) = live::muted::parse(request) {
                    use live::muted::{Command, Status};
                    match (cmd, self.muted.state) {
                        (Command::Start, 0 | 4)
                            if muted_start_allowed && self.loader_at_us.is_none() =>
                        {
                            // Let EP0 finish the command and return the queued reply
                            // before the synchronous DAC wake and format checks.
                            self.start_at_us = self.menu.now_us + 20_000;
                            #[cfg(feature = "live-observe")]
                            {
                                self.observation = None;
                            }
                            self.muted = Status {
                                state: 1,
                                ..Status::default()
                            };
                        }
                        (Command::Stop, 1) => self.muted.state = 4,
                        (Command::Stop, 2) => self.muted.state = 3,
                        _ => {}
                    }
                    return live::muted::response(request, self.muted);
                }
                #[cfg(all(feature = "live-observe", not(feature = "live-amp")))]
                if request[..2] == [1, 7] && request[4..].iter().all(|&x| x == 0) {
                    let mut reply = *request;
                    reply[1] = 0x87;
                    if let Some(row) = self.observation {
                        reply[4] = 1;
                        reply[5..11].copy_from_slice(&row);
                    }
                    return reply;
                }

                let flags = if self.oled_healthy {
                    live::FLAG_OLED_HEALTHY
                } else {
                    0
                };
                #[cfg(feature = "live-menu")]
                let flags = flags
                    | if self.menu.tools.ready {
                        live::FLAG_AUDIO_AVAILABLE
                    } else {
                        0
                    };
                let diagnostics = live::diagnostic::Diagnostics {
                    uptime_ms: (self.menu.now_us / 1000) as u32,
                    inputs: self.inputs,
                    revision: self.revision,
                    flags,
                    #[cfg(feature = "live-rx")]
                    dac_id: self.dac_id,
                    #[cfg(not(feature = "live-rx"))]
                    dac_id: None,
                };
                if let Some((reply, enter_loader)) =
                    live::diagnostic::response(request, diagnostics)
                {
                    if enter_loader {
                        #[cfg(feature = "live-native")]
                        if self.menu.tools.slot.native_quarantined() {
                            self.loader_at_us = None;
                            let mut reply = reply;
                            reply[1] = 0xe5;
                            return reply;
                        }
                        // Leave EP0 running so the host can retrieve the acknowledgement.
                        self.loader_at_us.get_or_insert(self.menu.now_us + 200_000);
                        #[cfg(feature = "live-menu")]
                        {
                            self.menu.tools.cancel();
                        }
                    }
                    return reply;
                }
                let (reply, event) = live::serve(request, &self.frame, self.revision, flags);
                if let Some(event) = event {
                    #[cfg(not(feature = "live-menu"))]
                    self.menu.ui.input(self.menu.ui.rocker_event(event));
                    #[cfg(feature = "live-menu")]
                    self.menu.tools.input(event, self.menu.now_us);
                    self.menu.dirty = true;
                    self.inputs = self.inputs.wrapping_add(1);
                }
                reply
            };
            #[cfg(feature = "live-native")]
            self.usb.poll_native(native_active, defer_reset, serve);
            #[cfg(not(feature = "live-native"))]
            self.usb.poll(serve);
        }
    }

    #[cfg(not(feature = "legacy-menu"))]
    impl Registers for LiveMenu {
        fn read(&mut self, address: u32) -> u32 {
            self.menu.read(address)
        }

        fn write(&mut self, address: u32, value: u32) {
            if self.menu.write_panel(address, value) {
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
        unsafe {
            CTRL.write_volatile(0);
            LOAD.write_volatile(MASK);
            VAL.write_volatile(0);
            CTRL.write_volatile(5);
        }
        #[cfg(feature = "rocker")]
        sar::setup();
        menu.poll();
        menu
    }

    #[cfg(feature = "legacy-menu")]
    extern "C" fn run() -> bool {
        let mut menu = start();
        let mut frame = Framebuffer::default();
        menu.render(&mut frame);
        frame.rotate_180();
        if !show_with(&mut menu, &frame) {
            return false;
        }
        loop {
            menu.poll();
            if menu.dirty {
                menu.dirty = false;
                menu.render(&mut frame);
                frame.rotate_180();
                if !refresh_with(&mut menu, &frame) {
                    return false;
                }
            }
        }
    }

    #[cfg(not(feature = "legacy-menu"))]
    #[cfg_attr(any(feature = "live-buffer64", feature = "live-menu"), inline(never))]
    fn initialize() -> LiveMenu {
        #[cfg(feature = "live-dma64")]
        let handoff = handoff::Handoff::capture();
        #[cfg(feature = "live-stock")]
        let (frame, dac_id) = if stock::run() {
            ack::rxproof()
        } else {
            (Framebuffer::ack_status(0xe1), None)
        };
        #[cfg(feature = "live-menu")]
        let (ready, dac_id) = ack::menu_ready();
        #[cfg(all(
            feature = "live-rx",
            not(any(feature = "live-stock", feature = "live-menu"))
        ))]
        let (frame, dac_id) = ack::rxproof();
        #[cfg(all(feature = "live-sustain", not(feature = "live-menu")))]
        let ready = dac_id.is_some() && frame == Framebuffer::rx_status([0; 4]);
        #[cfg(feature = "live-wide")]
        let proof = size::run();
        #[cfg(all(
            feature = "live-wide",
            any(feature = "live-menu", feature = "live-buffer64")
        ))]
        let ready = ready && proof.passed();
        let dev = LiveMenu {
            #[cfg(feature = "live-wide")]
            proof,
            #[cfg(feature = "live-dma64")]
            handoff,
            #[cfg(feature = "live-buffer64")]
            stats: Default::default(),
            #[cfg(feature = "live-matrix64")]
            matrix_id: 1,
            menu: start(),
            usb: usb::Usb::new(),
            #[cfg(all(feature = "live-sustain", not(feature = "live-menu")))]
            start_at_us: 0,
            #[cfg(all(feature = "live-observe", not(feature = "live-amp")))]
            observation: None,
            #[cfg(all(feature = "live-rail", not(feature = "live-menu")))]
            rail_state: 0,
            #[cfg(all(feature = "live-rail", not(feature = "live-menu")))]
            rail_error: 0,
            #[cfg(all(feature = "live-amp", not(feature = "live-menu")))]
            observed: 0,
            #[cfg(all(feature = "live-amp", not(feature = "live-menu")))]
            recovery: [0; 11],
            #[cfg(all(feature = "live-sustain", not(feature = "live-menu")))]
            muted: if ready {
                live::muted::Status::default()
            } else {
                live::muted::Status {
                    state: 5,
                    error: 1,
                    ..Default::default()
                }
            },
            #[cfg(all(feature = "live-rx", not(feature = "live-menu")))]
            frame,
            #[cfg(any(not(feature = "live-rx"), feature = "live-menu"))]
            frame: Framebuffer::default(),
            revision: 1,
            oled_healthy: false,
            inputs: 0,
            loader_at_us: None,
            #[cfg(feature = "live-player")]
            usb_switch_at_us: None,
            #[cfg(feature = "live-rx")]
            dac_id,
        };
        #[cfg(any(feature = "live-menu", not(feature = "live-rx")))]
        let mut dev = dev;
        // The USB mirror keeps the UI orientation. Rotate only the panel copy.
        #[cfg(feature = "live-menu")]
        {
            dev.menu.tools.ready = ready;
        }
        #[cfg(feature = "live-player")]
        {
            dev.menu.tools.ui.enable_usb();
            dev.show_live_status();
        }
        #[cfg(not(feature = "live-rx"))]
        dev.menu.render(&mut dev.frame);
        dev
    }

    #[cfg(feature = "live-player")]
    include!("menu/usb/modes.rs");

    #[cfg(not(feature = "legacy-menu"))]
    extern "C" fn run() -> bool {
        let mut dev = initialize();
        #[cfg(feature = "live-menu")]
        dev.menu.render(&mut dev.frame);
        update_panel(&mut dev, true);
        #[cfg(feature = "live-menu")]
        let mut media_deadline = 0;
        loop {
            dev.menu.poll();
            dev.poll_usb();
            #[cfg(feature = "live-player")]
            dev.switch_usb();
            #[cfg(all(feature = "live-rail", not(feature = "live-menu")))]
            dev.run_rail();
            #[cfg(feature = "live-menu")]
            {
                let t = &mut dev.menu.tools;
                if dev.loader_at_us.is_some() {
                    t.slot.close(&mut t.ui, echolab::ui::Directory::Missing);
                } else if dev.proof.passed()
                    && (!dev.usb.control_pending() || dev.menu.now_us >= media_deadline)
                {
                    // Avoid blocking EP0 partway through a handshake during
                    // mount or prefill. Bound the delay even on USB disconnect.
                    dev.menu.dirty |= t.slot.poll(&mut t.ui, dev.menu.now_us, t.ready);
                    #[cfg(feature = "live-native")]
                    dev.run_native_music();
                    #[cfg(not(feature = "audio-engine"))]
                    dev.run_music();
                    media_deadline = dev.menu.now_us + 3000;
                }
                dev.run_tool();
            }
            #[cfg(all(feature = "live-sustain", not(feature = "live-amp")))]
            dev.run_muted();
            if dev.loader_at_us.is_some_and(|at| dev.menu.now_us >= at) {
                #[cfg(feature = "live-dma64")]
                if dev.handoff.quarantined() {
                    dev.loader_at_us = None;
                }
                if dev.loader_at_us.is_some() {
                    enter_loader();
                }
            }
            if dev.menu.dirty {
                update_panel(&mut dev, false);
            }
        }
    }

    // Keep the second framebuffer off the stack during PCM service.
    #[cfg(not(feature = "legacy-menu"))]
    #[cfg_attr(any(feature = "live-buffer64", feature = "live-menu"), inline(never))]
    fn update_panel(dev: &mut LiveMenu, initial: bool) {
        let mut panel_frame = dev.frame.clone();
        if initial {
            panel_frame.rotate_180();
            dev.oled_healthy = show_with(dev, &panel_frame);
        } else {
            dev.menu.dirty = false;
            dev.menu.render(&mut panel_frame);
            if panel_frame != dev.frame {
                dev.frame.clone_from(&panel_frame);
                dev.revision = dev.revision.wrapping_add(1);
                if dev.oled_healthy {
                    panel_frame.rotate_180();
                    dev.oled_healthy = refresh_with(dev, &panel_frame);
                }
            }
        }
    }

    #[cfg(not(feature = "legacy-menu"))]
    fn enter_loader() -> ! {
        const REMAP: *mut u32 = 0x5001_00c4 as *mut u32;
        const VTOR: *mut u32 = 0xe000_ed08 as *mut u32;
        const PMU_SYS_REG3: *mut u32 = 0x5002_004c as *mut u32;
        const AIRCR: *mut u32 = 0xe000_ed0c as *mut u32;

        // SAFETY: aligned MMIO in privileged Thread mode with interrupts masked.
        // Apply the stock ROM remap and request, documented in usb-loader-return.md.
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

    #[panic_handler]
    fn panic(_: &core::panic::PanicInfo) -> ! {
        // SAFETY: the local assembly handler never returns or uses the stack.
        unsafe { core::arch::asm!("b fault", options(noreturn, nostack)) }
    }
}
