//! Execute the Nano's Thumb image against an isolated model of the board.
#![forbid(unsafe_code)]
use opendac::ui::Event;
use opendac_thumb::{Bus, Cpu};

mod audio;
mod bus;
mod codec;
mod dma;
mod emmc;
mod image;
mod retail;

/// A half-turn exchanges the rocker ends and reverses the exposed wheel edge.
pub fn reverse_controls(event: Event) -> Event {
    match event {
        Event::Rotate(n) => Event::Rotate(n.saturating_neg()),
        Event::Previous => Event::Next,
        Event::Next => Event::Previous,
        other => other,
    }
}
mod sd;
mod stack;
mod usb;

pub use audio::HostAudio;
pub use bus::replay::{DmaRollover, ReplayTiming};
pub use codec::CodecEvent;
pub use emmc::EmmcImage;
pub use stack::StackWatermarks;

/// Check a local firmware file before adding it to a version picker.
pub fn validate(data: &[u8]) -> Result<(), String> {
    if retail::matches(data) {
        return retail::decode(data).map(|_| ());
    }
    image::decode(data).map(|_| ())
}

/// Check the canonical primary player slot required for release auto-boot.
pub fn validate_release_slot(data: &[u8]) -> Result<(), String> {
    image::validate_release_slot(data)
}

/// Verify a virtual card before a firmware version has been selected.
pub fn validate_sd(files: Vec<(String, Vec<u8>)>) -> Result<(), String> {
    sd::Sd::default().mount(files)
}

/// Read-only board observations for linked playback verification.
#[derive(Debug)]
pub struct PlaybackProbe {
    pub tx: bool,
    pub dma_channels: u32,
    pub dma_arms: u64,
    /// Times firmware enabled I²S TX DMA requests.
    pub dma_starts: u64,
    pub stuck_at: Option<(u64, u64)>,
    pub irq_closed: bool,
    pub psp_selected: bool,
    pub codec_awake: bool,
    pub headphone_rail: bool,
    pub fifo_empty: bool,
    pub sd_idle: bool,
    pub cal_idle: bool,
    pub route: [u32; 6],
    pub stack_floors_intact: bool,
}

#[doc(hidden)]
pub type CalModuleRam<'a> = (&'a mut [u8], &'a mut [u8], &'a mut [u8]);

pub struct Nano {
    cpu: Cpu,
    #[cfg(test)]
    foreground_used: Option<u32>,
    stack: Option<StackWatermarks>,
    cal: Option<Cpu>,
    cal_halted: bool,
    cal_fault_vector: u32,
    cal_ticks: u32,
    cal_no_write_streak: u32,
    cal_track_pc: u32,
    cal_track_steps: u32,
    cal_track_snapshot: Option<Cpu>,
    cycle_budget: i64,
    board: bus::Board,
    signal_backing: Option<emmc::SignalBacking>,
}

impl Nano {
    /// Boot at the reset vector in the exact loadable segment of the selected image.
    pub fn load(data: &[u8]) -> Result<Self, String> {
        let retail = retail::matches(data)
            .then(|| retail::decode(data))
            .transpose()?;
        let image = if let Some(info) = &retail {
            image::Image {
                rx: info.rx,
                signals: None,
                cal: None,
                extension: None,
                foreground_used: None,
            }
        } else {
            image::decode(data)?
        };
        let mut board = bus::Board::new(image.rx);
        let signal_backing = image.signals.map(emmc::SignalBacking::new);
        if let Some(info) = retail {
            board.load_retail(info.ram.into_iter().chain(info.startup))?;
            board.emmc = Some(Box::new(emmc::Controller::new(EmmcImage::retail(
                &data[..data.len().min(opendac::nano_layout::SLOT_BYTES)],
            ))));
        }
        if let Some(backing) = &signal_backing {
            let mut card = EmmcImage::formatted_internal_sd();
            backing.populate(&mut card);
            board.slot_only = true;
            board.emmc = Some(Box::new(emmc::Controller::new(card)));
        }
        if let Some(extension) = image.extension {
            board.load_extension(extension);
        }
        if let Some(cal) = image.cal {
            board.load_cal_module(cal);
        }
        let mut words = image.rx.chunks_exact(4);
        let mut vector = || {
            words
                .next()
                .map(|v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]))
                .ok_or("Missing Nano vector")
        };
        Ok(Self {
            cpu: Cpu::new(vector()?, vector()?),
            #[cfg(test)]
            foreground_used: image.foreground_used,
            stack: None,
            cal: None,
            cal_halted: false,
            cal_fault_vector: 0,
            cal_ticks: 0,
            cal_no_write_streak: 0,
            cal_track_pc: 0,
            cal_track_steps: 0,
            cal_track_snapshot: None,
            cycle_budget: 0,
            board,
            signal_backing,
        })
    }

    /// Access the split CAL handoff, retained source and execution RAM for replay.
    /// The handoff slice is empty when the Loader delivers CAL into its retained slot.
    #[doc(hidden)]
    pub fn cal_module_ram(&mut self) -> Option<CalModuleRam<'_>> {
        self.board.cal_module_ram()
    }

    /// Enable Core A stack measurement on a freshly loaded Nano, before running it.
    pub fn enable_stack_measurement(&mut self) {
        assert_eq!(self.cycles(), 0, "stack measurement must start at Reset");
        self.stack = Some(StackWatermarks::default());
    }

    pub fn stack_watermarks(&self) -> Option<StackWatermarks> {
        self.stack
    }

    /// Yield regularly even if guest code is polling a peripheral or stuck.
    /// Each historical instruction unit budgets two 48 MHz core cycles so
    /// existing time slices keep their audio and peripheral cadence.
    pub fn run(&mut self, instructions: u32) -> Result<(), String> {
        if instructions == 0 {
            return Ok(());
        }
        self.cycle_budget = self
            .cycle_budget
            .saturating_add(i64::from(instructions) * 2);
        while self.cycle_budget > 0 {
            let mut slice = 0u32;
            let mut cal_pending = 0u32;
            let mut cal_pending_stalled = false;
            while self.cycle_budget > 0 && slice < 64 {
                let budget = self.cycle_budget.min(i64::from(u32::MAX)) as u32;
                let stalled = self
                    .board
                    .stalled_cycles(budget, self.cpu.interrupts_masked());
                let mut cycles = if stalled != 0 {
                    stalled
                } else if self.cpu.waiting() {
                    self.board.wfi_cycles(budget)
                } else {
                    0
                };
                let mut ff_poll = false;
                if cycles == 0 {
                    let pc = self.cpu.pc();
                    self.board.fast_forward_limit = budget.min(self.board.until_slot());
                    self.cpu
                        .step(&mut self.board)
                        .map_err(|err| format!("Nano at {pc:#010x}: {err}"))?;
                    if let Some(stack) = &mut self.stack {
                        let (msp, psp) = self.cpu.stack_pointers();
                        stack
                            .observe(msp, psp)
                            .map_err(|error| format!("Nano at {pc:#010x}: {error}"))?;
                    }
                    cycles = self.cpu.cycles();
                    if self.cpu.take_div48() {
                        let now = self.board.cycles() + u64::from(cycles);
                        if now.saturating_sub(self.board.core_a_last_cvr_cycle) <= 48
                            && !self.board.in_exception()
                            && self.board.replay.is_none()
                        {
                            if self.board.core_a_side_effect
                                || now.saturating_sub(self.board.core_a_last_div48_cycle) > 40_000
                            {
                                self.board.core_a_idle_clock_streak = 0;
                            } else {
                                self.board.core_a_idle_clock_streak =
                                    self.board.core_a_idle_clock_streak.saturating_add(1);
                                if self.board.core_a_idle_clock_streak >= 4 {
                                    ff_poll = true;
                                }
                            }
                            self.board.core_a_side_effect = false;
                            self.board.core_a_last_div48_cycle = now;
                        }
                    }
                }
                self.board.advance_core_a(cycles);
                self.cycle_budget -= i64::from(cycles);
                if self.cal.is_some() || !self.board.cal_reset_asserted() || self.cal_halted {
                    let is_stalled = stalled != 0;
                    let cal_state_changed = self.board.cal_reset_pending
                        || self.board.cal_reset_asserted()
                        || (self.board.cal_active() && self.cal.is_none() && !self.cal_halted)
                        || self.board.replay.is_some();
                    if cal_pending != 0
                        && (cal_state_changed || is_stalled != cal_pending_stalled || ff_poll)
                    {
                        self.sync_cal()?;
                        self.run_cal(cal_pending, cal_pending_stalled)?;
                        cal_pending = 0;
                    }
                    if cal_state_changed || ff_poll {
                        self.sync_cal()?;
                        self.run_cal(cycles, is_stalled)?;
                    } else {
                        cal_pending = cal_pending.saturating_add(cycles);
                        cal_pending_stalled = is_stalled;
                    }
                }
                if ff_poll {
                    self.board.flush_cycles();
                    let mut skip = self.cycle_budget.clamp(0, 120 * 48) as u32;
                    if let Some(cur) = self.board.systick_current() {
                        skip = skip.min(cur.saturating_sub(1));
                    }
                    let prev_cal_high = self.board.cal_high_write_seq;
                    while skip != 0 {
                        let prev_dma = self.board.dmac_active();
                        if self.board.core_a_poll_should_stop(prev_dma) {
                            break;
                        }
                        let sub = skip.min(self.board.until_slot());
                        if sub == 0 {
                            break;
                        }
                        self.board.advance_core_a(sub);
                        self.board.flush_cycles();
                        self.cycle_budget -= i64::from(sub);
                        skip -= sub;
                        if self.cal.is_some() || !self.board.cal_reset_asserted() || self.cal_halted
                        {
                            self.sync_cal()?;
                            self.run_cal(sub, false)?;
                        }
                        if self.board.cal_high_write_seq != prev_cal_high
                            || self.board.core_a_poll_should_stop(prev_dma)
                        {
                            break;
                        }
                    }
                    self.board.core_a_last_div48_cycle = self.board.cycles();
                }
                slice += 1;
            }
            if cal_pending != 0
                && (self.cal.is_some() || !self.board.cal_reset_asserted() || self.cal_halted)
            {
                self.sync_cal()?;
                self.run_cal(cal_pending, cal_pending_stalled)?;
            }
            self.board.flush_cycles();
            self.board.tick_peripherals(slice);
        }
        self.board.flush_cycles();
        Ok(())
    }

    fn sync_cal(&mut self) -> Result<(), String> {
        if self.board.cal_reset_asserted() || self.board.cal_reset_pending {
            self.board.cal_reset_pending = false;
            self.cal = None;
            self.cal_halted = false;
            self.cal_fault_vector = 0;
            self.cal_ticks = 0;
            self.cal_no_write_streak = 0;
            self.cal_track_pc = 0;
            self.cal_track_steps = 0;
            self.cal_track_snapshot = None;
            self.board.cal_watch_tracking = false;
            self.board.cal_sleep_active = false;
        }
        if !self.board.cal_reset_asserted()
            && self.board.cal_active()
            && self.cal.is_none()
            && !self.cal_halted
        {
            self.start_cal()?;
        }
        Ok(())
    }

    fn start_cal(&mut self) -> Result<(), String> {
        let sp = self.board.read(0x0100_0000, 4)?;
        let reset = self.board.read(0x0100_0004, 4)?;
        let fault = self.board.read(0x0100_0008, 4)?;
        if reset & 1 == 0 || sp == 0 {
            self.board.fault_cal();
            self.cal_halted = true;
            return Ok(());
        }
        self.cal_fault_vector = fault & !1;
        self.cal_ticks = 0;
        self.cal = Some(Cpu::new(sp, reset));
        Ok(())
    }

    fn run_cal(&mut self, core_a_cycles: u32, stalled: bool) -> Result<(), String> {
        if !self.board.cal_active() || self.cal_halted {
            return Ok(());
        }
        let Some(cal) = self.cal.as_mut() else {
            return Ok(());
        };
        self.cal_ticks = self.cal_ticks.saturating_add(
            self.board
                .cal_steps_per_core_a()
                .saturating_mul(core_a_cycles),
        );
        let steps = self.cal_ticks / 2;
        self.cal_ticks %= 2;
        let mut remaining = steps;
        let mut sleeping = 0;
        let fault_vector = self.cal_fault_vector;
        self.board.fast_forward_limit = 0;
        while remaining != 0 && self.board.cal_active() {
            if (cal.waiting() || self.board.cal_sleep_active) && !self.board.cal_pending() {
                self.board.step_core_b(remaining);
                sleeping += remaining;
                remaining = 0;
                break;
            }
            self.board.set_core(bus::Core::B);
            // Gate loop fusion on a long enough uninterrupted CAL window.
            // A branch into the guest fault vector must remain observable.
            if !self.board.cal_watch_tracking
                && remaining >= 7
                && cal.pc().abs_diff(fault_vector) > 512
                && !self.board.cal_pending()
            {
                let executed = cal.run_cal_block(&mut self.board, remaining);
                if executed != 0 {
                    self.board.step_core_b(executed);
                    remaining -= executed;
                    self.cal_no_write_streak = 0;
                    continue;
                }
            }
            let prev_pc = cal.pc();
            let prev_write_seq = self.board.cal_write_seq;
            self.board.step_core_b(1);
            remaining -= 1;
            if cal.step(&mut self.board).is_err()
                || (fault_vector != 0 && (cal.pc() & !1) == fault_vector)
            {
                self.board.cal_watch_tracking = false;
                self.board.cal_sleep_active = false;
                self.cal_track_snapshot = None;
                self.cal_no_write_streak = 0;
                self.board.fault_cal();
                self.cal_halted = true;
                self.cal = None;
                break;
            }
            let next_pc = cal.pc();
            if self.board.cal_watch_tracking {
                self.cal_track_steps += 1;
                if self.board.cal_track_watch.dirty {
                    self.board.cal_watch_tracking = false;
                    self.cal_track_snapshot = None;
                    self.cal_no_write_streak = 0;
                } else if next_pc == self.cal_track_pc {
                    if self
                        .cal_track_snapshot
                        .as_ref()
                        .is_some_and(|snapshot| cal.same_arch_state(snapshot))
                    {
                        self.board.cal_sleep_watch = self.board.cal_track_watch;
                        self.board.cal_sleep_active = true;
                        self.board.cal_watch_tracking = false;
                        self.cal_track_snapshot = None;
                        self.cal_no_write_streak = 0;
                    } else {
                        self.board.cal_watch_tracking = false;
                        self.cal_track_snapshot = None;
                        self.cal_no_write_streak = 0;
                    }
                } else if self.cal_track_steps >= 256 {
                    self.board.cal_watch_tracking = false;
                    self.cal_track_snapshot = None;
                    self.cal_no_write_streak = 0;
                }
            } else if self.board.cal_write_seq != prev_write_seq || cal.waiting() {
                self.cal_no_write_streak = 0;
            } else {
                self.cal_no_write_streak = self.cal_no_write_streak.saturating_add(1);
                if self.cal_no_write_streak >= 32
                    && next_pc <= prev_pc
                    && next_pc.abs_diff(fault_vector) > 64
                {
                    self.cal_track_pc = next_pc;
                    self.cal_track_snapshot = Some(cal.clone());
                    self.cal_track_steps = 0;
                    self.board.cal_track_watch.clear();
                    self.board.cal_watch_tracking = true;
                }
            }
        }
        self.board.set_core(bus::Core::A);
        if stalled && let Some(replay) = &mut self.board.replay {
            replay.timing.cal_steps_during_stalls += u64::from(steps - remaining - sleeping);
        }
        Ok(())
    }

    /// Model the Nano that accepts HP power-down without raising PDN_DONE.
    /// The setting persists across guest codec resets for this board.
    pub fn suppress_power_down_done(&mut self) {
        self.board.audio.suppress_done();
    }

    /// Number of amplifier transitions with PDN_DONE withheld.
    pub fn suppressed_power_downs(&self) -> u32 {
        self.board.audio.suppressed()
    }

    /// First guest sample of the current continuous wheel press, excluding queued time.
    pub fn wheel_since_us(&self) -> Option<u64> {
        self.board.wheel_since_us()
    }

    /// Set the ten-bit input for the next channel 0 conversion.
    /// Set `None` to simulate a converter that fails to complete on channel 0.
    pub fn set_battery_adc(&mut self, raw: Option<u16>) {
        self.board.set_battery_adc(raw);
    }

    /// Inject digital observations independently of the simulated HID transport.
    pub fn set_power_inputs(&mut self, b_valid: bool, gpio23: bool) {
        self.board.b_valid = b_valid;
        self.board.gpio23 = gpio23;
    }

    /// GPIO2.6 output latch level when selected as a GPIO output.
    pub fn power_hold_output(&self) -> Option<bool> {
        self.board.power_hold_output()
    }

    /// Physical inputs viewed with the wheel on the right. The board's GPIO
    /// and ADC gestures were calibrated with the wheel on the left.
    pub fn input(&mut self, event: Event) {
        self.board.input(reverse_controls(event));
    }

    /// Drive raw quadrature levels (00, 01, 11, 10) without queuing a gesture.
    pub fn set_wheel_phase(&mut self, phase: usize) {
        self.board.set_wheel_phase(phase);
    }

    pub fn frame(&self) -> &[u8; 512] {
        self.board.frame()
    }

    /// Whether the emulated panel bus is currently between START and STOP.
    pub fn oled_transfer_active(&self) -> bool {
        self.board.oled_transfer_active()
    }

    /// CMD17 sector requests since the last virtual card insertion.
    pub fn sd_reads(&self) -> u64 {
        self.board.sd.sector_reads
    }

    pub fn mount(&mut self, files: Vec<(String, Vec<u8>)>) -> Result<(), String> {
        self.board.sd.mount(files)
    }

    /// Attach internal media with a fresh controller, seeding empty player signal sectors.
    /// Call before running firmware.
    pub fn attach_emmc(&mut self, mut image: EmmcImage) {
        if let Some(backing) = &self.signal_backing {
            backing.populate(&mut image);
        }
        self.attach_emmc_raw(image);
    }

    /// Attach internal media exactly as supplied. Use for missing or damaged player sectors.
    pub fn attach_emmc_raw(&mut self, image: EmmcImage) {
        self.board.slot_only = false;
        self.board.emmc = Some(Box::new(emmc::Controller::new(image)));
    }

    /// Eject internal media, retaining complete sector writes for a fresh Nano.
    pub fn take_emmc(&mut self) -> Option<EmmcImage> {
        self.board.emmc.take().map(|controller| controller.image)
    }

    /// Wire PCM16 capture, coherent with the raw I²S slot boundary.
    pub fn drain(&mut self) -> Vec<i16> {
        self.board.audio.drain()
    }

    /// Raw 32-bit I²S wire slot words captured through the DMA/PIO boundary.
    pub fn drain_wire(&mut self) -> Vec<u32> {
        self.board.audio.drain_wire()
    }

    /// Cumulative wire words emitted since reset, including drained captures.
    pub fn wire_words(&self) -> u64 {
        self.board.audio.wire_total()
    }

    /// Host audio admitted by the codec and host mute state, grouped by rate.
    pub fn drain_host(&mut self) -> Vec<HostAudio> {
        self.board.audio.drain_host()
    }

    /// True after codec admission closes until consumed by the host.
    pub fn take_host_stream_ended(&mut self) -> bool {
        self.board.audio.take_host_stream_ended()
    }

    pub fn set_host_muted(&mut self, muted: bool) {
        self.board.audio.set_host_muted(muted);
    }

    pub fn host_muted(&self) -> bool {
        self.board.audio.host_muted()
    }

    pub fn codec_unmuted(&self) -> bool {
        self.board.audio.codec_unmuted()
    }

    pub fn codec_events(&self) -> &[CodecEvent] {
        self.board.audio.codec_events()
    }

    pub fn clear_codec_events(&mut self) {
        self.board.audio.clear_codec_events();
    }

    /// Inject a single failed CS43131 unmute readback.
    pub fn set_unmute_readback_fault(&mut self, fault: bool) {
        self.board.audio.set_unmute_readback_fault(fault);
    }

    /// Inject a stuck DMAC1 channel error during the next admitted stream.
    pub fn inject_stuck_dma(&mut self) {
        self.board.inject_stuck_dma();
    }

    /// Model a panel that does not acknowledge its I²C address.
    pub fn set_oled_acknowledge(&mut self, enabled: bool) {
        self.board.set_oled_acknowledge(enabled);
    }

    /// Observe linked DMA rollover and hold the thread for 600 µs after full arms.
    /// Pending interrupts and the CAL core can still execute.
    pub fn enable_rollover_replay(&mut self) {
        self.board.replay = Some(Default::default());
    }

    pub fn finish_rollover_replay(&mut self) -> ReplayTiming {
        self.board
            .replay
            .take()
            .expect("rollover replay was not enabled")
            .timing
    }

    pub fn playback_probe(&mut self) -> PlaybackProbe {
        self.board.playback_probe(&self.cpu)
    }

    /// Inspect the modeled catalog reservation without advancing the guest.
    pub fn catalog_ram(&self) -> &[u8] {
        self.board.catalog_ram()
    }

    pub fn cycles(&self) -> u64 {
        self.board.cycles()
    }
}

#[cfg(test)]
mod crash_tests;
#[cfg(test)]
mod dual_tests;
#[cfg(test)]
mod session_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn firmware(code: &[u16]) -> Vec<u8> {
        let mut rx = vec![0; 1024];
        rx[..4].copy_from_slice(&0x0300_4000u32.to_le_bytes());
        for i in 1..256 {
            if !matches!(i, 7..=10 | 13) {
                rx[i * 4..i * 4 + 4].copy_from_slice(&0x0305_0401u32.to_le_bytes());
            }
        }
        rx.extend(code.iter().flat_map(|op| op.to_le_bytes()));
        rx
    }

    #[test]
    fn selected_code_controls_execution_and_a_loop_yields() {
        // Loop forever at Reset, then replace it with a branch over UDF to a
        // different loop. This also exercises the odd reset vector convention.
        let mut first = Nano::load(&firmware(&[0xe7fe])).unwrap();
        first.run(1000).unwrap();
        let mut next = Nano::load(&firmware(&[0xe000, 0xde00, 0xe7fe])).unwrap();
        next.run(1000).unwrap();
        assert_eq!(first.cpu.pc(), 0x0305_0400);
        assert_eq!(next.cpu.pc(), 0x0305_0404);
        assert_eq!(first.frame(), &[0; 512]);
    }

    #[test]
    fn stack_measurement_sees_transient_reservations_within_a_slice() {
        // SUB SP, #64; ADD SP, #64; B .
        let mut nano = Nano::load(&firmware(&[0xb090, 0xb010, 0xe7fe])).unwrap();
        nano.enable_stack_measurement();
        nano.run(1_000).unwrap();
        assert_eq!(nano.cpu.stack_pointers().0, 0x0300_4000);
        assert_eq!(nano.stack_watermarks().unwrap().msp_peak_bytes, 64);
        assert_eq!(nano.stack_watermarks().unwrap().psp_peak_bytes, 0);
    }

    #[test]
    fn undefined_instruction_identifies_faulting_firmware_address() {
        let mut nano = Nano::load(&firmware(&[0xde00])).unwrap();
        assert!(nano.run(1).unwrap_err().contains("0x03050400"));
    }
}

/// Optional local acceptance check. No third-party firmware is stored in the repository.
#[test]
#[ignore = "set RECHO_IMG to the extracted RECHO 1.0.0 NANOV001.IMG"]
fn recho_navigation() {
    let data = std::fs::read(std::env::var_os("RECHO_IMG").unwrap()).unwrap();
    validate(&data).unwrap();
    assert!(validate_release_slot(&data).is_err());
    let mut n = Nano::load(&data).unwrap();
    let run = |n: &mut Nano| {
        for _ in 0..350 {
            n.run(100_003).unwrap();
        }
        *n.frame()
    };
    // Five seconds of low-level alternating PCM in a stereo 44.1 kHz WAV.
    let pcm = [0, 2, 0, 2].repeat(50);
    let negative = [0, 254, 0, 254].repeat(50);
    let samples = [pcm, negative].concat().repeat(2205);
    let len = samples.len() as u32;
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + len).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 2, 0]);
    wav.extend(44100u32.to_le_bytes());
    wav.extend(176400u32.to_le_bytes());
    wav.extend([4, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend(len.to_le_bytes());
    wav.extend(samples);
    n.mount(vec![("probe.wav".into(), wav)]).unwrap();
    let home = run(&mut n);
    assert_ne!(home, [0; 512]);
    // RECHO advances toward SD on an upward roll with the wheel on the right.
    n.input(Event::Rotate(-1));
    let sd = run(&mut n);
    assert_ne!(home, sd);
    n.input(Event::Play);
    let files = run(&mut n);
    assert_ne!(files, sd);
    n.input(Event::Play);
    for _ in 0..3 {
        run(&mut n);
    }
    assert!(n.sd_reads() > 100);
    assert!(!n.cal_halted);
    assert!(n.drain_wire().into_iter().filter(|word| *word != 0).count() > 1000);
}

#[test]
#[ignore = "requires local nanoFi development IMG"]
fn nanofi_navigation() {
    let data = std::fs::read(std::env::var_os("NANOFI_IMG").unwrap()).unwrap();
    assert!(validate_release_slot(&data).is_err());
    let mut nano = Nano::load(&data).unwrap();
    nano.run(150_000_000).unwrap();
    let home = *nano.frame();
    assert_ne!(home, [0; 512]);
    nano.input(Event::Rotate(1));
    nano.run(30_000_000).unwrap();
    assert_ne!(home, *nano.frame());
}

#[cfg(test)]
mod slot_overlay;
