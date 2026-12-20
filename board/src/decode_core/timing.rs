//! Passive timing on the calculation core's private Cortex-M3 SysTick.

use core::{
    ptr::{read_volatile, write_volatile},
    sync::atomic::{AtomicU32, Ordering, fence},
};

use super::Activity;

const CTRL: *mut u32 = 0xe000_e010 as *mut u32;
const LOAD: *mut u32 = 0xe000_e014 as *mut u32;
const VAL: *mut u32 = 0xe000_e018 as *mut u32;
const MASK: u32 = 0x00ff_ffff;
const PUBLISH_CYCLES: u64 = 1 << 17;
const SPIN_POLLS: u8 = 64;

pub(super) struct Shared {
    sequence: AtomicU32,
    values: [AtomicU32; 3],
}

impl Shared {
    pub(super) const fn new() -> Self {
        Self {
            sequence: AtomicU32::new(0),
            values: [const { AtomicU32::new(0) }; 3],
        }
    }

    fn publish(&self, values: [u32; 3]) {
        let sequence = self.sequence.load(Ordering::Relaxed);
        self.sequence.store(sequence | 1, Ordering::Relaxed);
        fence(Ordering::Release);
        for (slot, value) in self.values.iter().zip(values) {
            slot.store(value, Ordering::Relaxed);
        }
        self.sequence
            .store(sequence.wrapping_add(2).max(2), Ordering::Release);
    }

    pub(super) fn snapshot(&self) -> Option<[u32; 3]> {
        let sequence = self.sequence.load(Ordering::Acquire);
        if sequence == 0 || sequence & 1 != 0 {
            return None;
        }
        let values = self
            .values
            .each_ref()
            .map(|word| word.load(Ordering::Relaxed));
        // Pair with the writer's first fence if any newly written word was
        // observed. A forced CAL reset can leave an odd sequence indefinitely.
        fence(Ordering::Acquire);
        (self.sequence.load(Ordering::Relaxed) == sequence).then_some(values)
    }
}

pub(super) struct Meter {
    activity: Activity,
    previous: u32,
    spin_polls: u8,
    elapsed: u64,
    work: u64,
    input_wait: u64,
    published: u64,
}

impl Meter {
    /// # Safety
    /// Call exclusively from the verified CAL reset entry. Its private
    /// interrupt controller and SysTick have no other owner.
    #[allow(unsafe_code)]
    pub(super) unsafe fn start() -> Self {
        // Cortex-M3 TRM DDI0337, NVIC programmer's model. Select the
        // processor clock and leave TICKINT clear. NanoD TRM Fig. 3-2
        // shows separate CAL and SYS M3 clock inputs.
        unsafe {
            write_volatile(CTRL, 0);
            write_volatile(LOAD, MASK);
            write_volatile(VAL, 0);
            write_volatile(CTRL, 0b101);
        }
        Self {
            activity: Activity::Work,
            previous: ticks(),
            spin_polls: 0,
            elapsed: 0,
            work: 0,
            input_wait: 0,
            published: 0,
        }
    }

    #[allow(unsafe_code)]
    pub(super) fn observe(&mut self, next: Activity, shared: &Shared) {
        // Sample every bounded decode step, every wait transition, and at
        // least once per 64 spin polls. A 24-bit period at 192 MHz is
        // 87.38 ms, far beyond those intervals in a running worker.
        if next == self.activity && self.spin_polls != 0 {
            self.spin_polls -= 1;
            return;
        }
        let current = ticks();
        let cycles = u64::from(self.previous.wrapping_sub(current) & MASK);
        self.previous = current;
        self.elapsed += cycles;
        match self.activity {
            Activity::Work => self.work += cycles,
            Activity::InputWait => self.input_wait += cycles,
            Activity::PcmWait | Activity::Done => {}
        }
        self.activity = next;
        self.spin_polls = match next {
            Activity::InputWait | Activity::PcmWait => SPIN_POLLS - 1,
            Activity::Work | Activity::Done => 0,
        };

        if self.elapsed - self.published >= PUBLISH_CYCLES
            || (next == Activity::Done && self.elapsed != 0)
        {
            self.published = self.elapsed;
            shared.publish(
                [self.elapsed, self.work, self.input_wait].map(|value| (value >> 8) as u32),
            );
        }
        if next == Activity::Done {
            // SAFETY: the meter was created by the exclusive CAL entry and
            // remains on that core until the worker publishes terminal status.
            unsafe { write_volatile(CTRL, 0) };
        }
    }
}

#[allow(unsafe_code)]
fn ticks() -> u32 {
    // Only the CAL entry and the meter it owns call this.
    unsafe { read_volatile(VAL) }
}
