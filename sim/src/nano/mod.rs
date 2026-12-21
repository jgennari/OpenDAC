//! Execute the Nano's Thumb image against an isolated model of the board.
#![forbid(unsafe_code)]
use echolab::ui::Event;

mod audio;
mod bus;
mod codec;
mod cpu;
mod dma;
mod image;
mod sd;
mod usb;

pub use audio::HostAudio;
pub use codec::CodecEvent;

trait Bus {
    fn cal_data(&mut self) -> Option<&mut [u8]> {
        None
    }

    fn fetch16(&mut self, address: u32) -> Result<u16, String> {
        self.read(address, 2).map(|v| v as u16)
    }

    fn read(&mut self, address: u32, size: u32) -> Result<u32, String>;
    fn write(&mut self, address: u32, size: u32, value: u32) -> Result<(), String>;

    /// Register a load-exclusive reservation with the shared monitor.
    fn exclusive_load(&mut self, _address: u32, _size: u32) {}
    /// Consume a store-exclusive reservation if it is still valid.
    fn exclusive_store(&mut self, _address: u32, _size: u32) -> bool {
        true
    }

    /// Highest pending and enabled NVIC exception, without consuming it.
    fn pending_exception(&mut self) -> Option<(u32, u8)> {
        None
    }

    fn exception_priority(&self, _exception: u32) -> u8 {
        0
    }

    fn exception_enter(&mut self, _exception: u32) {}

    fn exception_return(&mut self, _previous: u32, _next: u32) {}
}

/// Check a local firmware file before adding it to a version picker.
pub fn validate(data: &[u8]) -> Result<(), String> {
    image::rx(data).map(|_| ())
}

/// Verify a virtual card before a firmware version has been selected.
pub fn validate_sd(files: Vec<(String, Vec<u8>)>) -> Result<(), String> {
    sd::Sd::default().mount(files)
}

pub struct Nano {
    cpu: cpu::Cpu,
    cal: Option<cpu::Cpu>,
    cal_halted: bool,
    cal_fault_vector: u32,
    cal_ticks: u32,
    cycle_budget: i64,
    board: bus::Board,
}

impl Nano {
    /// Boot at the reset vector in the exact loadable segment of the selected image.
    pub fn load(data: &[u8]) -> Result<Self, String> {
        let rx = image::rx(data)?;
        let mut words = rx.chunks_exact(4);
        let mut vector = || {
            words
                .next()
                .map(|v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]))
                .ok_or("Missing Nano vector")
        };
        Ok(Self {
            cpu: cpu::Cpu::new(vector()?, vector()?),
            cal: None,
            cal_halted: false,
            cal_fault_vector: 0,
            cal_ticks: 0,
            cycle_budget: 0,
            board: bus::Board::new(rx),
        })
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
            while self.cycle_budget > 0 && slice < 64 {
                let mut cycles = self
                    .board
                    .idle_cycles(self.cycle_budget.min(i64::from(u32::MAX)) as u32);
                if cycles == 0 {
                    let pc = self.cpu.pc();
                    self.cpu
                        .step(&mut self.board)
                        .map_err(|err| format!("Nano at {pc:#010x}: {err}"))?;
                    cycles = self.cpu.cycles();
                }
                self.board.advance_core_a(cycles);
                self.cycle_budget -= i64::from(cycles);
                if self.cal.is_some() || !self.board.cal_reset_asserted() || self.cal_halted {
                    self.sync_cal()?;
                    self.run_cal(cycles)?;
                }
                slice += 1;
            }
            self.board.tick_peripherals(slice);
        }
        Ok(())
    }

    fn sync_cal(&mut self) -> Result<(), String> {
        if self.board.cal_reset_asserted() {
            self.cal = None;
            self.cal_halted = false;
            self.cal_fault_vector = 0;
            self.cal_ticks = 0;
        } else if self.board.cal_active() && self.cal.is_none() && !self.cal_halted {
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
        self.cal = Some(cpu::Cpu::new(sp, reset));
        Ok(())
    }

    fn run_cal(&mut self, core_a_cycles: u32) -> Result<(), String> {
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
        let fault_vector = self.cal_fault_vector;
        while remaining != 0 && self.board.cal_active() {
            if self.board.sleep[1] != 0 {
                let skipped = remaining.min(self.board.sleep[1]);
                self.board.sleep[1] -= skipped;
                self.board.step_core_b(skipped);
                remaining -= skipped;
                continue;
            }
            self.board.set_core(bus::Core::B);
            // Gate loop fusion on a long enough uninterrupted CAL window.
            // A branch into the guest fault vector must remain observable.
            if remaining >= 7 && cal.pc().abs_diff(fault_vector) > 512 {
                let executed = cal.run_cal_block(&mut self.board, remaining);
                if executed != 0 {
                    self.board.step_core_b(executed);
                    remaining -= executed;
                    continue;
                }
            }
            self.board.step_core_b(1);
            remaining -= 1;
            if cal.step(&mut self.board).is_err()
                || (fault_vector != 0 && (cal.pc() & !1) == fault_vector)
            {
                self.board.fault_cal();
                self.cal_halted = true;
                self.cal = None;
                break;
            }
        }
        self.board.set_core(bus::Core::A);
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

    pub fn input(&mut self, event: Event) {
        self.board.input(event);
    }

    pub fn frame(&self) -> &[u8; 512] {
        self.board.frame()
    }

    pub fn mount(&mut self, files: Vec<(String, Vec<u8>)>) -> Result<(), String> {
        self.board.sd.mount(files)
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

    pub fn cycles(&self) -> u64 {
        self.board.cycles()
    }
}

#[cfg(test)]
mod dual_tests;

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
    fn undefined_instruction_identifies_faulting_firmware_address() {
        let mut nano = Nano::load(&firmware(&[0xde00])).unwrap();
        assert!(nano.run(1).unwrap_err().contains("0x03050400"));
    }
}
