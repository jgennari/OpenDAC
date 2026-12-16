#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

use echolab::ui::Framebuffer;
#[cfg(any(target_os = "none", not(feature = "probe")))]
use echolab::ui::Ui;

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
        let mut ui = Ui::default();
        let mut fault = false;
        for arg in std::env::args().skip(1) {
            if arg == "adc-fault" {
                fault = true;
                continue;
            }
            ui.input(match arg.as_str() {
                "right" => Event::Rotate(1),
                "left" => Event::Rotate(-1),
                "select" => Event::Select,
                "back" => Event::Back,
                "play" => Event::Play,
                #[cfg(feature = "rocker")]
                "next" => ui.rocker_event(Event::Next),
                #[cfg(feature = "rocker")]
                "previous" => ui.rocker_event(Event::Previous),
                _ => panic!("unknown event: {arg}"),
            });
        }
        let mut frame = Framebuffer::default();
        ui.render(&mut frame);
        if fault {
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
        ui: Ui,
        controls: Controls,
        last: u32,
        remainder: u32,
        now_us: u64,
        sub_ms_us: u32,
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
                frame.rotate_180();
                return;
            }
            self.ui.render(frame);
            #[cfg(feature = "rocker")]
            if self.adc_failures >= 3 && !self.ui.asleep() {
                frame.rocker_fault();
            }
            frame.rotate_180();
        }

        fn poll(&mut self) {
            // SAFETY: aligned SysTick current value and GPIO2 external port reads.
            let (counter, pins) = unsafe {
                (
                    VAL.read_volatile(),
                    ((GPIO2_BASE + GPIO_EXT_PORT_OFFSET) as *const u32).read_volatile(),
                )
            };
            let cycles = (self.last.wrapping_sub(counter) & MASK) + self.remainder;
            self.last = counter;
            self.remainder = cycles % CYCLES_PER_US;
            let us = cycles / CYCLES_PER_US;
            self.now_us += u64::from(us);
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
                let asleep = self.ui.asleep();
                self.ui.tick(elapsed);
                self.dirty |= asleep != self.ui.asleep();
            }

            let inputs = Inputs {
                wheel: self.power.down(self.now_us, pins & (1 << 5) != 0),
                play: self.play.down(self.now_us, pins & (1 << 1) == 0),
                ..Inputs::default()
            }
            .with_gpio2(pins);
            self.controls.sample(self.now_us, inputs, |event| {
                self.ui.input(event);
                self.dirty = true;
            });
            #[cfg(feature = "rocker")]
            self.poll_ladder(pins);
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
                self.ui.input(self.ui.rocker_event(event));
                self.dirty = true;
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
                }
            }
        }
    }

    extern "C" fn run() -> bool {
        let mut menu = Menu {
            controls: Controls::two_edges_per_detent(),
            ..Menu::default()
        };
        let mut frame = Framebuffer::default();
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
        menu.render(&mut frame);
        if !show_with(&mut menu, &frame) {
            return false;
        }
        loop {
            menu.poll();
            if menu.dirty {
                menu.dirty = false;
                menu.render(&mut frame);
                if !refresh_with(&mut menu, &frame) {
                    return false;
                }
            }
        }
    }

    #[panic_handler]
    fn panic(_: &core::panic::PanicInfo) -> ! {
        // SAFETY: the local assembly handler never returns or uses the stack.
        unsafe { core::arch::asm!("b fault", options(noreturn, nostack)) }
    }
}
