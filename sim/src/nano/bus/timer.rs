//! Cortex-M3 SysTick, clocked from deterministic guest instruction time.

const MASK: u32 = 0x00ff_ffff;
const ENABLE: u32 = 1;
const COUNTFLAG: u32 = 1 << 16;

#[derive(Default)]
pub(super) struct Timer {
    control: u32,
    reload: u32,
    current: u32,
    countflag: bool,
}

impl Timer {
    pub(super) fn enabled(&self) -> bool {
        self.control & ENABLE != 0
    }

    pub(super) fn state(&self) -> Option<(u32, u32)> {
        self.enabled().then_some((self.current, self.reload))
    }

    pub(super) fn tick(&mut self, cycles: u64) {
        if !self.enabled() || cycles == 0 {
            return;
        }
        let period = u64::from(self.reload) + 1;
        let current = u64::from(self.current);
        if cycles <= current {
            self.countflag |= cycles == current;
            self.current -= cycles as u32;
        } else {
            let from_zero = cycles - current;
            self.countflag |= current != 0 || (self.reload != 0 && from_zero >= period);
            self.current = ((period - from_zero % period) % period) as u32;
        }
    }

    pub(super) fn read(&mut self, address: u32) -> u32 {
        match address {
            0xe000_e010 => {
                self.control | (u32::from(core::mem::take(&mut self.countflag)) * COUNTFLAG)
            }
            0xe000_e014 => self.reload,
            0xe000_e018 => self.current,
            _ => 0,
        }
    }

    pub(super) fn write(&mut self, address: u32, value: u32) {
        match address {
            0xe000_e010 => self.control = value & 7,
            0xe000_e014 => self.reload = value & MASK,
            0xe000_e018 => {
                self.current = 0;
                self.countflag = false;
            }
            _ => {}
        }
    }
}
