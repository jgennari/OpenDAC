#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

use echolab::ui::Framebuffer;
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
    any(not(feature = "live-bench"), feature = "legacy-menu")
))]
use echolab::ui::Ui;

#[cfg(all(target_os = "none", feature = "live-rx", not(feature = "legacy-menu")))]
#[allow(dead_code)] // This binary uses the upright proof frame.
#[path = "hello/ack.rs"]
mod ack;

#[cfg(all(target_os = "none", not(feature = "legacy-menu")))]
#[path = "menu/usb.rs"]
mod usb;

#[cfg(all(feature = "live-bench", not(feature = "legacy-menu")))]
#[path = "menu/bench_screen.rs"]
mod bench_screen;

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
        #[cfg(any(not(feature = "live-bench"), feature = "legacy-menu"))]
        let mut ui = Ui::default();
        #[cfg(all(feature = "live-bench", not(feature = "legacy-menu")))]
        let mut bench = {
            let mut bench = bench_screen::BenchScreen::new(true);
            bench.authorize(true);
            bench
        };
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
            #[cfg(any(not(feature = "live-bench"), feature = "legacy-menu"))]
            ui.input(ui.rocker_event(event));
            #[cfg(all(feature = "live-bench", not(feature = "legacy-menu")))]
            bench.input(event, 0);
        }
        let mut frame = Framebuffer::default();
        #[cfg(any(not(feature = "live-bench"), feature = "legacy-menu"))]
        ui.render(&mut frame);
        #[cfg(all(feature = "live-bench", not(feature = "legacy-menu")))]
        bench.render(&mut frame);
        if fault && cfg!(any(not(feature = "live-bench"), feature = "legacy-menu")) {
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
    #[cfg(all(feature = "live-bench", not(feature = "legacy-menu")))]
    use echolab::{bench::device::Bench, ui::Event};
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
        .rept 240
        .word fault
        .endr

        .section .text.startup, "ax"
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
        paint = const cfg!(feature="live-buffer64") as u8,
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
        #[cfg(any(not(feature = "live-bench"), feature = "legacy-menu"))]
        ui: Ui,
        #[cfg(all(feature = "live-bench", not(feature = "legacy-menu")))]
        bench: bench_screen::BenchScreen,
        controls: Controls,
        last: u32,
        remainder: u32,
        now_us: u64,
        sub_ms_us: u32,
        #[cfg(all(feature = "live-bench", not(feature = "legacy-menu")))]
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
            #[cfg(any(not(feature = "live-bench"), feature = "legacy-menu"))]
            {
                self.ui.render(frame);
                #[cfg(feature = "rocker")]
                if self.adc_failures >= 3 && !self.ui.asleep() {
                    frame.rocker_fault();
                }
            }
            #[cfg(all(feature = "live-bench", not(feature = "legacy-menu")))]
            self.bench.render(frame);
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
                #[cfg(any(not(feature = "live-bench"), feature = "legacy-menu"))]
                {
                    let asleep = self.ui.asleep();
                    self.ui.tick(elapsed);
                    self.dirty |= asleep != self.ui.asleep();
                }
                #[cfg(all(feature = "live-bench", not(feature = "legacy-menu")))]
                {
                    self.dirty |= self.bench.advance_ms(elapsed);
                }
            }

            self.poll_keys(pins, false);
            #[cfg(feature = "rocker")]
            self.poll_ladder(pins);
        }

        #[cfg_attr(
            all(feature = "live-bench", not(feature = "legacy-menu")),
            inline(never)
        )]
        fn pins() -> u32 {
            // SAFETY: aligned GPIO2 external port read.
            unsafe { ((GPIO2_BASE + GPIO_EXT_PORT_OFFSET) as *const u32).read_volatile() }
        }

        fn poll_keys(
            &mut self,
            pins: u32,
            #[cfg(all(feature = "live-bench", not(feature = "legacy-menu")))] tx: bool,
            #[cfg(any(not(feature = "live-bench"), feature = "legacy-menu"))] _tx: bool,
        ) {
            let inputs = Inputs {
                wheel: self.power.down(self.now_us, pins & (1 << 5) != 0),
                play: self.play.down(self.now_us, pins & (1 << 1) == 0),
                ..Inputs::default()
            }
            .with_gpio2(pins);
            #[cfg(all(feature = "live-bench", not(feature = "legacy-menu")))]
            let mut selected = false;
            self.controls.sample(self.now_us, inputs, |event| {
                #[cfg(any(not(feature = "live-bench"), feature = "legacy-menu"))]
                {
                    self.ui.input(event);
                    self.dirty = true;
                }
                #[cfg(all(feature = "live-bench", not(feature = "legacy-menu")))]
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
                    self.bench.input(event, self.now_us);
                    self.dirty = true;
                }
            });
        }

        #[cfg(all(feature = "live-bench", not(feature = "legacy-menu")))]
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
                #[cfg(any(not(feature = "live-bench"), feature = "legacy-menu"))]
                self.ui.input(self.ui.rocker_event(event));
                #[cfg(all(feature = "live-bench", not(feature = "legacy-menu")))]
                self.bench.input(event, self.now_us);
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
    #[cfg(feature = "live-buffer64")]
    struct PanelPins;
    #[cfg(feature = "live-buffer64")]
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
        #[cfg(feature = "live-bench")]
        needs_usb_reset: bool,
        #[cfg(all(feature = "live-sustain", not(feature = "live-bench")))]
        muted: live::muted::Status,
        #[cfg(all(feature = "live-rail", not(feature = "live-bench")))]
        rail_state: u8,
        #[cfg(all(feature = "live-rail", not(feature = "live-bench")))]
        rail_error: u8,
        #[cfg(all(feature = "live-amp", not(feature = "live-bench")))]
        observed: u8,
        #[cfg(all(feature = "live-amp", not(feature = "live-bench")))]
        recovery: ack::AmpRecovery,
        #[cfg(all(feature = "live-observe", not(feature = "live-amp")))]
        observation: Option<[u8; 6]>,
        #[cfg(all(feature = "live-sustain", not(feature = "live-bench")))]
        start_at_us: u64,
        #[cfg(feature = "live-rx")]
        dac_id: Option<[u8; 3]>,
    }

    #[cfg(not(feature = "legacy-menu"))]
    impl LiveMenu {
        #[cfg(all(feature = "live-rail", not(feature = "live-bench")))]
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

        #[cfg(feature = "live-bench")]
        #[inline(never)]
        fn run_bench(&mut self) {
            if self.menu.now_us < self.menu.bench.start_at_us {
                return;
            }
            let Some(plan) = self.menu.bench.backend.pending.take() else {
                return;
            };
            let started = self.menu.now_us;
            let mut observed = 0;
            let mut recovery = [0; 11];
            let mut playback = ack::BenchPlayback {
                timed: false,
                renderer: echolab::bench::render::Renderer::new(plan),
                poll: &mut |renderer, waiting| {
                    self.menu.advance_clock();
                    let now = self.menu.now_us;
                    let bench = &mut self.menu.bench.backend;
                    if !bench.stop && bench.pending.is_none() {
                        bench.status.frames = renderer.frames_sent();
                    }
                    if waiting {
                        bench.wait_muted(now, started);
                    }
                    self.poll_usb();
                    self.menu.poll_tx_keys();
                    let bench = &mut self.menu.bench;
                    if waiting
                        && now >= bench.start_at_us
                        && let Some(plan) = bench.backend.pending.take()
                    {
                        renderer.restart(plan);
                    }
                    bench.backend.stop
                },
            };
            let result = ack::rail(Some(&mut playback), &mut observed, &mut recovery);
            let timed = playback.timed;
            let sent = playback.renderer.frames_sent();
            let bench = &mut self.menu.bench.backend;
            if bench.pending.is_none() && !(bench.stop && bench.status.frames == 0) {
                bench.status.frames = sent;
            }
            bench.finish(result, recovery[8]);
            if result.is_ok() && timed {
                bench.status.state = echolab::bench::wire::State::Timed;
            }
            self.menu.bench.sync_status();
            self.menu.dirty = true;
            self.menu.advance_clock();
            self.menu.sub_ms_us += (self.menu.now_us - started) as u32;
        }

        #[cfg(feature = "live-bench")]
        fn authorize_bench(&mut self) {
            const GOTGCTL: *const u32 = 0x6008_0000usize as *const u32;
            const GINTSTS: *const u32 = 0x6008_0014usize as *const u32;
            let allowed = if self.usb.configured() {
                // SAFETY: aligned USB core status registers. USB is running.
                let (session, irq) = unsafe { (GOTGCTL.read_volatile(), GINTSTS.read_volatile()) };
                let resetting = irq & (1 << 12) != 0;
                self.needs_usb_reset =
                    session & (1 << 19) == 0 || (self.needs_usb_reset && !resetting);
                !self.needs_usb_reset && !resetting
            } else {
                self.needs_usb_reset = false;
                false
            };
            self.menu.dirty |= self
                .menu
                .bench
                .authorize(allowed && self.loader_at_us.is_none());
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
            self.poll_usb_inner(
                #[cfg(feature = "live-edit64")]
                None,
            );
        }
        fn poll_usb_inner(
            &mut self,
            #[cfg(feature = "live-edit64")] mut source: Option<
                &mut echolab::bench::transition::Source,
            >,
        ) {
            #[cfg(feature = "live-bench")]
            let configured = {
                self.authorize_bench();
                self.usb.configured()
            };
            self.usb.poll(|request| {
                #[cfg(feature = "live-wide")]
                if let Some(reply) = self.proof.reply(request) {
                    return reply;
                }
                #[cfg(feature = "live-dma64")]
                if let Some(reply) = self.handoff.reply(request) {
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
                #[cfg(feature = "live-bench")]
                if request[1] == echolab::bench::wire::OPCODE
                    && let Some(reply) =
                        self.menu
                            .bench
                            .reply(request, self.menu.now_us, &mut self.menu.dirty)
                {
                    return reply;
                }
                #[cfg(all(feature = "live-rail", not(feature = "live-bench")))]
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
                // Muted diagnostics never advertise audible output.
                let flags = if self.oled_healthy {
                    live::FLAG_OLED_HEALTHY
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
                        // Leave EP0 running so the host can retrieve the acknowledgement.
                        self.loader_at_us.get_or_insert(self.menu.now_us + 200_000);
                        #[cfg(feature = "live-bench")]
                        {
                            self.menu.dirty |= self.menu.bench.authorize(false);
                        }
                    }
                    return reply;
                }
                let (reply, event) = live::serve(request, &self.frame, self.revision, flags);
                if let Some(event) = event {
                    #[cfg(not(feature = "live-bench"))]
                    self.menu.ui.input(self.menu.ui.rocker_event(event));
                    #[cfg(feature = "live-bench")]
                    self.menu.bench.input(event, self.menu.now_us);
                    self.menu.dirty = true;
                    self.inputs = self.inputs.wrapping_add(1);
                }
                reply
            });
            #[cfg(feature = "live-bench")]
            if configured != self.usb.configured() {
                self.authorize_bench();
            }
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
    #[cfg_attr(any(feature = "live-buffer64", feature = "live-bench"), inline(never))]
    fn initialize() -> LiveMenu {
        #[cfg(feature = "live-dma64")]
        let handoff = handoff::Handoff::capture();
        #[cfg(feature = "live-stock")]
        let (frame, dac_id) = if stock::run() {
            ack::rxproof()
        } else {
            (Framebuffer::ack_status(0xe1), None)
        };
        #[cfg(feature = "live-bench")]
        let (ready, dac_id) = ack::menu_ready();
        #[cfg(all(
            feature = "live-rx",
            not(any(feature = "live-stock", feature = "live-bench"))
        ))]
        let (frame, dac_id) = ack::rxproof();
        #[cfg(all(feature = "live-sustain", not(feature = "live-bench")))]
        let ready = dac_id.is_some() && frame == Framebuffer::rx_status([0; 4]);
        #[cfg(feature = "live-wide")]
        let proof = size::run();
        #[cfg(all(
            feature = "live-wide",
            any(feature = "live-bench", feature = "live-buffer64")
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
            #[cfg(all(feature = "live-sustain", not(feature = "live-bench")))]
            start_at_us: 0,
            #[cfg(all(feature = "live-observe", not(feature = "live-amp")))]
            observation: None,
            #[cfg(all(feature = "live-rail", not(feature = "live-bench")))]
            rail_state: 0,
            #[cfg(all(feature = "live-rail", not(feature = "live-bench")))]
            rail_error: 0,
            #[cfg(all(feature = "live-amp", not(feature = "live-bench")))]
            observed: 0,
            #[cfg(all(feature = "live-amp", not(feature = "live-bench")))]
            recovery: [0; 11],
            #[cfg(all(feature = "live-sustain", not(feature = "live-bench")))]
            muted: if ready {
                live::muted::Status::default()
            } else {
                live::muted::Status {
                    state: 5,
                    error: 1,
                    ..Default::default()
                }
            },
            #[cfg(all(feature = "live-rx", not(feature = "live-bench")))]
            frame,
            #[cfg(any(not(feature = "live-rx"), feature = "live-bench"))]
            frame: Framebuffer::default(),
            revision: 1,
            oled_healthy: false,
            inputs: 0,
            loader_at_us: None,
            #[cfg(feature = "live-bench")]
            needs_usb_reset: false,
            #[cfg(feature = "live-rx")]
            dac_id,
        };
        #[cfg(any(feature = "live-bench", not(feature = "live-rx")))]
        let mut dev = dev;
        // The USB mirror keeps the UI orientation. Rotate only the panel copy.
        #[cfg(feature = "live-bench")]
        {
            dev.menu.bench.backend = Bench::new(ready);
            dev.menu.bench.sync_status();
        }
        #[cfg(not(feature = "live-rx"))]
        dev.menu.render(&mut dev.frame);
        dev
    }

    #[cfg(not(feature = "legacy-menu"))]
    extern "C" fn run() -> bool {
        let mut dev = initialize();
        #[cfg(feature = "live-bench")]
        dev.menu.render(&mut dev.frame);
        update_panel(&mut dev, true);
        loop {
            dev.menu.poll();
            dev.poll_usb();
            #[cfg(all(feature = "live-rail", not(feature = "live-bench")))]
            dev.run_rail();
            #[cfg(feature = "live-bench")]
            dev.run_bench();
            #[cfg(all(feature = "live-sustain", not(feature = "live-amp")))]
            dev.run_muted();
            if dev.loader_at_us.is_some_and(|at| dev.menu.now_us >= at) {
                enter_loader();
            }
            if dev.menu.dirty {
                update_panel(&mut dev, false);
            }
        }
    }

    // Keep the second framebuffer off the stack during PCM service.
    #[cfg(not(feature = "legacy-menu"))]
    #[cfg_attr(any(feature = "live-buffer64", feature = "live-bench"), inline(never))]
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
