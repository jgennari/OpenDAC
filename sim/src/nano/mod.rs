//! Execute the Nano's Thumb image against an isolated model of the board.
#![forbid(unsafe_code)]
use echolab::ui::Event;

mod audio;
mod bus;
mod cpu;
mod image;
mod sd;

trait Bus {
    fn read(&mut self, address: u32, size: u32) -> Result<u32, String>;
    fn write(&mut self, address: u32, size: u32, value: u32) -> Result<(), String>;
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
            board: bus::Board::new(rx),
        })
    }

    /// Yield regularly even if guest code is polling a peripheral or stuck.
    pub fn run(&mut self, mut instructions: u32) -> Result<(), String> {
        while instructions > 0 {
            let slice = instructions.min(64);
            for _ in 0..slice {
                let pc = self.cpu.pc();
                self.cpu
                    .step(&mut self.board)
                    .map_err(|err| format!("Nano at {pc:#010x}: {err}"))?;
            }
            self.board.tick(slice);
            instructions -= slice;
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

    pub fn input(&mut self, event: Event) {
        self.board.input(event);
    }

    pub fn frame(&self) -> &[u8; 512] {
        self.board.frame()
    }

    pub fn mount(&mut self, files: Vec<(String, Vec<u8>)>) -> Result<(), String> {
        self.board.sd.mount(files)
    }

    pub fn drain(&mut self) -> Vec<i16> {
        self.board.audio.drain()
    }
}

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
