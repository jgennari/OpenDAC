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

    pub(super) fn tick(&mut self, cycles: u64) -> bool {
        if !self.enabled() || cycles == 0 {
            return false;
        }
        let period = u64::from(self.reload) + 1;
        let current = u64::from(self.current);
        let wrapped = current != 0 && cycles >= current
            || current == 0 && self.reload != 0 && cycles >= period;
        if cycles <= current {
            self.current -= cycles as u32;
        } else {
            let from_zero = cycles - current;
            self.current = ((period - from_zero % period) % period) as u32;
        }
        self.countflag |= wrapped;
        wrapped && self.control & 2 != 0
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

#[test]
fn interrupt_on_reload_period_only_when_requested() {
    let mut timer = Timer::default();
    timer.write(0xe000_e014, 9);
    timer.write(0xe000_e010, 1);
    assert!(!timer.tick(10));
    assert_ne!(timer.read(0xe000_e010) & COUNTFLAG, 0);
    timer.write(0xe000_e010, 3);
    assert!(!timer.tick(9));
    assert!(timer.tick(1));
    assert!(timer.tick(25));
}
