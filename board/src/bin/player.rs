#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

use opendac::ui::Framebuffer;

#[cfg(virtual_nano_irq)]
#[path = "player/memory.rs"]
mod memory;

#[cfg(target_os = "none")]
#[path = "player/size.rs"]
mod size;

#[cfg(target_os = "none")]
#[path = "player/dac_control.rs"]
mod dac_control;

#[cfg(all(target_os = "none", feature = "audio-engine-output-irq"))]
#[path = "player/native.rs"]
mod native;
#[cfg(all(target_os = "none", feature = "audio-engine-output-irq"))]
#[path = "player/native_output.rs"]
mod native_output;

#[cfg(target_os = "none")]
#[path = "player/usb.rs"]
mod usb;

#[path = "player/tools.rs"]
mod tools;

#[cfg(target_os = "none")]
#[path = "player/media.rs"]
mod media;
#[cfg(target_os = "none")]
#[path = "player/pcm.rs"]
mod pcm;
#[cfg(target_os = "none")]
#[path = "player/queue.rs"]
mod queue;

#[cfg(not(target_os = "none"))]
fn main() {
    use opendac::ui::Event;

    let mut tools = tools::Tools::default();
    for arg in std::env::args().skip(1) {
        let event = match arg.as_str() {
            "right" => Event::Rotate(1),
            "left" => Event::Rotate(-1),
            "select" => Event::Select,
            "back" => Event::Back,
            "play" => Event::Play,
            "next" => Event::Next,
            "previous" => Event::Previous,
            _ => panic!("unknown event: {arg}"),
        };
        tools.input(event, 0);
    }
    let mut frame = Framebuffer::default();
    tools.render(&mut frame);
    print_frame(frame);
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

    use opendac::device_protocol;

    use opendac::ui::Event;

    use opendac_board::adc::Ladder;
    use opendac_board::controls::{Controls, Inputs};
    use opendac_board::panel_bus::{Registers, refresh_with, show_with};
    use opendac_board::registers::{GPIO_EXT_PORT_OFFSET, GPIO2_BASE};

    // player.ld emits SP and Reset. Cover the architectural maximum of 240 IRQs.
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
        .if {engine_irq}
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
        mov r1, sp
        ldr r0, =__stack_floor
        ldr r2, =0xa5a5a5a5
    3:  str r2, [r0], #4
        cmp r0, r1
        blo 3b
        .if {engine_irq}
        ldr r1, =__engine_psp_top
        sub.w r0, r1, #{process_stack_bytes}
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
        engine_irq = const cfg!(feature = "audio-engine-output-irq") as u8,
        process_stack_bytes = const opendac::nano_layout::PROCESS_STACK_BYTES,
        run = sym run,
    );

    const CTRL: *mut u32 = 0xe000_e010usize as *mut u32;
    const LOAD: *mut u32 = 0xe000_e014usize as *mut u32;
    const VAL: *mut u32 = 0xe000_e018usize as *mut u32;
    const MASK: u32 = 0xff_ffff;
    const CYCLES_PER_US: u32 = 48; // HW 1.0.0 USB handoff. See docs/audio-hardware.md.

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
        tools: tools::Tools,
        controls: Controls,
        last: u32,
        remainder: u32,
        now_us: u64,
        sub_ms_us: u32,

        next_tx_input_us: u64,
        power: StartupKey,
        play: StartupKey,

        ladder: Ladder,

        next_sample: u64,

        adc_failures: u8,

        dirty: bool,
        low_writes: u8,
    }

    impl Menu {
        fn render(&self, frame: &mut Framebuffer) {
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
            unsafe { ((GPIO2_BASE + GPIO_EXT_PORT_OFFSET) as *const u32).read_volatile() }
        }

        fn poll_keys(&mut self, pins: u32, tx: bool) {
            let inputs = Inputs {
                wheel: self.power.down(self.now_us, pins & (1 << 5) != 0),
                play: self.play.down(self.now_us, pins & (1 << 1) == 0),
                ..Inputs::default()
            }
            .with_gpio2(pins);

            let mut selected = false;
            self.controls.sample(self.now_us, inputs, |event| {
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

                    let exit_usb = self.tools.ui.usb_mode() != UsbMode::Control
                        && matches!(event, Event::Back | Event::Play);
                    self.tools.input(event, self.now_us);

                    if exit_usb {
                        self.tools.ui.set_usb_mode(UsbMode::Control);
                    }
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

    struct PanelPins;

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

    #[cfg(feature = "audio-engine-output-irq")]
    struct NativePanel<'a> {
        tools: &'a mut super::tools::Tools,
        stop: bool,
        low_writes: u8,
    }

    #[cfg(feature = "audio-engine-output-irq")]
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

    struct DeviceMenu {
        proof: size::Proof,

        menu: Menu,
        usb: usb::Usb,
        frame: Framebuffer,
        revision: u32,
        oled_healthy: bool,
        inputs: u32,
        loader_at_us: Option<u64>,

        usb_switch_at_us: Option<u64>,

        dac_id: Option<[u8; 3]>,
    }

    impl DeviceMenu {
        #[cfg(not(feature = "audio-engine-output-irq"))]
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
            let (fault, frames, _) = dac_control::play_tool(signal, &mut recovery, |_| {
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

        #[cfg(not(feature = "audio-engine-output-irq"))]
        #[inline(never)]
        fn run_music(&mut self) {
            use opendac::ui::Transport;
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

            let mut phase = 0;
            let mut last_tick = self.menu.now_us;
            let mut stopping = false;
            let mut refresh = 0;

            let mut panel: Option<opendac_board::panel_bus::Refresh> = None;
            let mut recovery = [0; 11];
            let (fault, timed) = dac_control::play_music(&mut recovery, |active| {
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

                let panel_idle = panel.is_none();

                if !stopping
                    && panel_idle
                    && t.ui.music_playing_index().is_some()
                    && (self.menu.dirty || now >= refresh && t.ui.music_now_playing())
                {
                    refresh = now + 400_000;
                    let changed =
                        t.ui.set_music_progress(t.slot.stats[0] / 48, t.slot.stats[1] / 48);
                    if changed || self.menu.dirty {
                        t.slot.render(&t.ui, &mut self.frame, &mut || {
                            pcm.borrow_mut().pump();
                        });
                        self.revision = self.revision.wrapping_add(1);
                        self.menu.dirty = false;

                        if self.oled_healthy {
                            panel = Some(Default::default());
                        }
                    }
                }
                false
            });

            if let Some(mut transfer) = panel {
                while self.oled_healthy && !transfer.complete() {
                    self.oled_healthy = transfer.step(&mut PanelPins, &self.frame);
                }
            }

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

        #[cfg(feature = "audio-engine-output-irq")]
        #[inline(never)]
        fn run_native(&mut self) {
            use opendac_board::panel_bus::Refresh;
            if self.loader_at_us.is_some() || !self.menu.tools.ready {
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
                    let pins = Menu::pins();
                    self.menu.poll_keys(pins, false);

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
                    // The virtual I²C shifter accepts a short burst between
                    // control polls. Keep physical transfers at one byte.
                    let burst = if cfg!(virtual_nano_irq) { 16 } else { 1 };
                    for _ in 0..burst {
                        self.oled_healthy = transfer.step(&mut pins, &self.frame);
                        if transfer.complete() || !self.oled_healthy {
                            panel = None;
                            break;
                        }
                    }
                } else if self.menu.dirty || now >= next_refresh {
                    next_refresh = now + 400_000;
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
                        let millis =
                            |frames: u32| (frames / rate) * 1000 + (frames % rate) * 1000 / rate;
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
                        if self.oled_healthy {
                            panel = Some(Refresh::default());
                        }
                    }
                }
            }
            if let Some(mut transfer) = panel {
                // Back can render the library while teardown is still in progress.
                // The idle renderer compares against this mirror and will skip
                // an identical frame, so finish publishing it before returning.
                #[cfg(virtual_nano_irq)]
                while self.oled_healthy && !transfer.complete() {
                    self.oled_healthy = transfer.step(&mut PanelPins, &self.frame);
                }
                #[cfg(not(virtual_nano_irq))]
                {
                    self.oled_healthy &= transfer.finish(&mut PanelPins);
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

        #[cfg(feature = "audio-engine-output-irq")]
        fn native_audio(&mut self) {
            let t = &mut self.menu.tools;
            t.native_audio(t.stop || self.loader_at_us.is_some());
        }

        fn check_usb_stop(&mut self) {
            const GOTGCTL: *const u32 = 0x6008_0000usize as *const u32;
            const GINTSTS: *const u32 = 0x6008_0014usize as *const u32;
            let check = self.usb.configured();
            #[cfg(feature = "audio-engine-output-irq")]
            let check = check || (self.usb.running() && self.menu.tools.slot.native_busy());
            if check {
                // SAFETY: aligned USB core status registers. USB is running.
                let (session, irq) = unsafe { (GOTGCTL.read_volatile(), GINTSTS.read_volatile()) };
                if (self.usb.configured() && session & (1 << 19) == 0) || irq & (1 << 12) != 0 {
                    self.menu.tools.cancel();
                    #[cfg(feature = "audio-engine-output-irq")]
                    if self.menu.tools.slot.native_busy() {
                        self.menu.tools.stop = true;
                    }
                }
            }
        }

        fn poll_usb(&mut self) {
            if !self.usb.is_control() {
                return;
            }

            self.check_usb_stop();
            #[cfg(feature = "audio-engine-output-irq")]
            let native_active = self.menu.tools.slot.native_busy();
            #[cfg(feature = "audio-engine-output-irq")]
            let defer_reset = native_active && !self.menu.tools.slot.native_quarantined();
            let serve = |request: &device_protocol::Report| {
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
                #[cfg(feature = "audio-engine-output-irq")]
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
                #[cfg(feature = "audio-engine-output-irq")]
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
                    reply[4..8].copy_from_slice(b"PCM1");
                    reply[40..51].copy_from_slice(&self.menu.tools.slot.recovery);
                    for (chunk, value) in reply[8..]
                        .chunks_exact_mut(4)
                        .zip(self.menu.tools.slot.stats)
                    {
                        chunk.copy_from_slice(&value.to_le_bytes());
                    }

                    self.menu.tools.slot.pcm_reserve(&mut reply[52..64]);
                    return reply;
                }

                {
                    // Selector 1 preserves both stack watermarks in the IRQ profile.
                    let stack_only = cfg!(feature = "audio-engine-output-irq") && request[4] == 1;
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
                        #[cfg(feature = "audio-engine-output-irq")]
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
                let (reply, event) =
                    device_protocol::serve(request, &self.frame, self.revision, flags);
                if let Some(event) = event {
                    self.menu.tools.input(event, self.menu.now_us);
                    self.menu.dirty = true;
                    self.inputs = self.inputs.wrapping_add(1);
                }
                reply
            };
            #[cfg(feature = "audio-engine-output-irq")]
            self.usb.poll_native(native_active, defer_reset, serve);
            #[cfg(not(feature = "audio-engine-output-irq"))]
            self.usb.poll(serve);
        }
    }

    impl Registers for DeviceMenu {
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

        sar::setup();
        menu.poll();
        menu
    }

    #[inline(never)]
    fn initialize() -> DeviceMenu {
        let (ready, dac_id) = dac_control::probe_ready();

        let proof = size::run();

        let ready = ready && proof.passed();
        let dev = DeviceMenu {
            proof,

            menu: start(),
            usb: usb::Usb::new(),

            frame: Framebuffer::default(),
            revision: 1,
            oled_healthy: false,
            inputs: 0,
            loader_at_us: None,

            usb_switch_at_us: None,

            dac_id,
        };

        let mut dev = dev;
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

    include!("player/usb/modes.rs");

    extern "C" fn run() -> bool {
        let mut dev = initialize();

        dev.menu.render(&mut dev.frame);
        update_panel(&mut dev, true);

        let mut media_deadline = 0;
        loop {
            dev.menu.poll();
            dev.poll_usb();

            #[cfg(feature = "audio-engine-output-irq")]
            if dev.menu.tools.slot.native_quarantined() {
                if dev.menu.dirty {
                    update_panel(&mut dev, false);
                }
                continue;
            }
            dev.switch_usb();

            {
                let t = &mut dev.menu.tools;
                if dev.loader_at_us.is_some() {
                    t.slot.close(&mut t.ui, opendac::ui::Directory::Missing);
                } else if dev.proof.passed()
                    && (!dev.usb.control_pending() || dev.menu.now_us >= media_deadline)
                {
                    // Avoid blocking EP0 partway through a handshake during
                    // mount or prefill. Bound the delay even on USB disconnect.
                    dev.menu.dirty |= t.slot.poll(&mut t.ui, dev.menu.now_us, t.ready);
                    #[cfg(feature = "audio-engine-output-irq")]
                    dev.run_native();
                    #[cfg(not(feature = "audio-engine-output-irq"))]
                    dev.run_music();
                    media_deadline = dev.menu.now_us + 3000;
                }
                #[cfg(not(feature = "audio-engine-output-irq"))]
                dev.run_tool();
            }

            if dev.loader_at_us.is_some_and(|at| dev.menu.now_us >= at) {
                enter_loader();
            }
            if dev.menu.dirty {
                update_panel(&mut dev, false);
            }
            // Idle between input scans. Virtual DMA retirement and IRQs
            // wake us early, including direct DMA with its IRQ masked.
            #[cfg(virtual_nano_irq)]
            if dev.menu.tools.ui.transport() != Some(opendac::ui::Transport::Playing) {
                opendac_board::decode_core::virtual_wait(500);
            }
        }
    }

    // Keep the second framebuffer off the stack during PCM service.

    #[inline(never)]
    fn update_panel(dev: &mut DeviceMenu, initial: bool) {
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
