//! Opt-in timing observations and foreground stalls for linked player tests.

use super::CYCLES_PER_US;

const FULL_ARM_WORDS: usize = 3 * 480 * 2;

#[derive(Debug, Default)]
pub struct ReplayTiming {
    pub foreground_stalls: usize,
    pub foreground_cycles: u64,
    pub cal_steps_during_stalls: u64,
    pub underrun: bool,
    pub rollovers: Vec<DmaRollover>,
}

#[derive(Debug)]
pub struct DmaRollover {
    pub terminal: u64,
    pub request: Option<u64>,
    pub irq_entry: Option<u64>,
    pub arm: Option<(u64, usize)>,
    pub fifo_sample: Option<(u64, u32)>,
    pub acceptance: u64,
}

#[derive(Default)]
pub(in crate::nano) struct Replay {
    pub timing: ReplayTiming,
    stall_until: u64,
    held_foreground: bool,
    arm_words: usize,
    rollover: Option<DmaRollover>,
}

impl Replay {
    pub fn hold_foreground(&mut self, now: u64, limit: u32) -> u32 {
        let cycles = self.stall_until.saturating_sub(now).min(u64::from(limit));
        if cycles != 0 {
            if !self.held_foreground {
                self.held_foreground = true;
                self.timing.foreground_stalls += 1;
            }
            self.timing.foreground_cycles += cycles;
        }
        cycles as u32
    }

    pub fn request(&mut self, now: u64) {
        if let Some(rollover) = &mut self.rollover {
            rollover.request.get_or_insert(now);
        }
    }

    pub fn accepted(&mut self, now: u64, words: usize, terminal: bool, request: bool) {
        self.arm_words += words;
        if let Some(mut rollover) = self.rollover.take() {
            rollover.acceptance = now;
            self.timing.rollovers.push(rollover);
        }
        if terminal {
            self.rollover = Some(DmaRollover {
                terminal: now,
                request: request.then_some(now),
                irq_entry: None,
                arm: None,
                fifo_sample: None,
                acceptance: 0,
            });
            if self.arm_words == FULL_ARM_WORDS {
                self.stall_until = now + 600 * CYCLES_PER_US;
                self.held_foreground = false;
            }
        }
    }

    pub fn irq_entry(&mut self, now: u64) {
        if let Some(rollover) = &mut self.rollover {
            rollover.irq_entry = Some(now);
        }
    }

    pub fn arm(&mut self, now: u64, fifo: usize, in_dma_irq: bool) {
        self.arm_words = 0;
        if let Some(rollover) = &mut self.rollover {
            rollover.arm = in_dma_irq.then_some((now, fifo));
        }
    }

    pub fn sample_fifo(&mut self, now: u64, fifo: u32) {
        if let Some(rollover) = &mut self.rollover
            && rollover.arm.is_none()
        {
            rollover.fifo_sample = Some((now, fifo));
        }
    }
}
