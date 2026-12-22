//! Observe Core A's stack banks after each instruction or exception entry.

use opendac::nano_layout::{PROCESS_STACK_FLOOR, PROCESS_STACK_TOP, STACK_FLOOR, STACK_TOP};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StackWatermarks {
    pub msp_peak_bytes: u32,
    pub psp_peak_bytes: u32,
    psp_initialized: bool,
}

impl StackWatermarks {
    pub(super) fn observe(&mut self, msp: u32, psp: u32) -> Result<(), String> {
        self.msp_peak_bytes = self
            .msp_peak_bytes
            .max(depth("MSP", msp, STACK_FLOOR, STACK_TOP)?);
        self.psp_initialized |= psp != 0;
        if self.psp_initialized {
            self.psp_peak_bytes =
                self.psp_peak_bytes
                    .max(depth("PSP", psp, PROCESS_STACK_FLOOR, PROCESS_STACK_TOP)?);
        }
        Ok(())
    }
}

fn depth(name: &str, sp: u32, floor: u32, top: u32) -> Result<u32, String> {
    if (floor..=top).contains(&sp) {
        Ok(top - sp)
    } else {
        Err(format!(
            "Core A {name} {sp:#010x} outside stack range {floor:#010x}..={top:#010x}"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_banks_independently_and_rejects_invalid_pointers() {
        let mut marks = StackWatermarks::default();
        marks.observe(STACK_TOP - 4, 0).unwrap();
        marks
            .observe(STACK_TOP - 12, PROCESS_STACK_TOP - 36)
            .unwrap();
        marks.observe(STACK_TOP, PROCESS_STACK_TOP).unwrap();
        assert_eq!((marks.msp_peak_bytes, marks.psp_peak_bytes), (12, 36));
        assert!(marks.observe(STACK_FLOOR - 4, PROCESS_STACK_TOP).is_err());
        assert!(marks.observe(STACK_TOP + 4, PROCESS_STACK_TOP).is_err());
        assert!(marks.observe(STACK_TOP, PROCESS_STACK_FLOOR - 4).is_err());
        assert!(marks.observe(STACK_TOP, 0).is_err());
    }
}
