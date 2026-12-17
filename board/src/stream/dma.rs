//! Software handoff for two DMA transmit blocks of 48 kHz, signed 32-bit PCM.
//!
//! The target adapter must supply two statically allocated blocks in DMA-visible
//! RAM, with verified alignment, address translation, cache maintenance and
//! memory ordering. It must serialize foreground and completion calls, return a
//! transfer only after DMA has released its source, and rearm promptly enough to
//! keep I²S fed. Measure refill and rearm latency under concurrent work. Silence
//! substitution covers a missing software block if rearm is still timely.
//! A completed DMA transfer can still have samples in the FIFO. For a plan
//! ending on a block boundary, the last DMA block has no padding.
//! Descriptor programming, interrupts, FIFO drain, stall detection, and board
//! clock, codec and analog sequencing belong to that adapter. This module is
//! independent of the existing polled-I²S path.

use echolab::diagnostics::{Plan, render::Renderer};

pub mod polled;

/// 128 stereo frames give the foreground about 2.67 ms per refill at 48 kHz.
/// Two blocks use 2048 bytes of PCM storage.
pub const BLOCK_FRAMES: usize = 128;
pub type Block = [[i32; 2]; BLOCK_FRAMES];

/// Exclusive ownership of a source block until the sink returns it.
#[must_use = "return the transfer after DMA has released the source block"]
#[derive(Debug)]
pub struct Transfer {
    block: &'static mut Block,
    frames: usize,
}

impl Transfer {
    /// Send the entire block as interleaved left then right 32-bit words.
    /// Padding and underrun blocks contain zeroes.
    pub fn samples(&self) -> &Block {
        self.block
    }

    /// Frames from the plan, including any planned silence or gaps.
    pub fn plan_frames(&self) -> usize {
        self.frames
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Priming,
    Playing,
    Complete,
    Stopped,
    Fault,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    /// Plan frames confirmed by full DMA completions, excluding padding and
    /// substituted silence. FIFO drain is a separate operation.
    pub frames: u32,
    /// Blocks replaced by silence because foreground refill missed its deadline.
    pub underruns: u16,
    /// Transport failures and completions that returned the wrong block.
    pub faults: u16,
}

struct Slot {
    block: Option<&'static mut Block>,
    frames: usize,
}

pub struct Playback {
    renderer: Renderer,
    total_frames: u32,
    slots: [Slot; 2],
    next: usize,
    active_addr: Option<usize>,
    state: State,
    counters: Counters,
}

impl Playback {
    pub fn new(plan: Plan, buffers: &'static mut [Block; 2]) -> Self {
        let [first, second] = buffers;
        Self {
            renderer: Renderer::new(plan),
            total_frames: plan.frames(),
            slots: [first, second].map(|block| Slot {
                block: Some(block),
                frames: 0,
            }),
            next: 0,
            active_addr: None,
            state: State::Priming,
            counters: Counters::default(),
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn counters(&self) -> Counters {
        self.counters
    }

    /// Render into free blocks in playback order, returning the number prepared.
    /// Call from the foreground to prime playback and to refill between IRQs.
    pub fn prepare(&mut self) -> usize {
        if !matches!(self.state, State::Priming | State::Playing) {
            return 0;
        }
        let mut prepared = 0;
        for index in [self.next, self.next ^ 1] {
            let slot = &mut self.slots[index];
            if slot.frames != 0 || self.renderer.frames_sent() == self.total_frames {
                continue;
            }
            let Some(block) = slot.block.as_mut() else {
                continue;
            };
            let remaining = self.total_frames - self.renderer.frames_sent();
            let frames = remaining.min(BLOCK_FRAMES as u32) as usize;
            for frame in &mut block[..frames] {
                *frame = self.renderer.next_frame().expect("valid bench plan length");
            }
            block[frames..].fill([0; 2]);
            slot.frames = frames;
            prepared += 1;
        }
        prepared
    }

    /// Hand off the first block once priming has prepared the initial samples.
    pub fn start(&mut self) -> Option<Transfer> {
        let primed = self.slots.iter().all(|slot| slot.frames != 0)
            || (self.slots[self.next].frames != 0
                && self.renderer.frames_sent() == self.total_frames);
        if self.state != State::Priming || !primed {
            return None;
        }
        self.state = State::Playing;
        Some(self.handoff())
    }

    /// Return the active block and obtain its successor with no rendering work.
    /// A missed refill substitutes one silent block and keeps the plan position.
    ///
    /// After `stop` or `fail`, return the transfer here once the adapter confirms
    /// halt. No frames are credited for that transfer. A foreign transfer is
    /// returned to its caller and leaves the real outstanding block reserved.
    pub fn complete(&mut self, transfer: Transfer) -> Result<Option<Transfer>, Transfer> {
        if self.active_addr != Some(core::ptr::from_ref(transfer.samples()).addr()) {
            self.count_fault();
            return Err(transfer);
        }
        self.active_addr = None;
        self.slots[self.next ^ 1].block = Some(transfer.block);
        if self.state != State::Playing {
            return Ok(None);
        }
        self.counters.frames += transfer.frames as u32;
        if self.counters.frames == self.total_frames {
            self.state = State::Complete;
            return Ok(None);
        }
        Ok(Some(self.handoff()))
    }

    /// Stop scheduling blocks immediately. The adapter owns mute, halt and
    /// reclaim of any transfer.
    pub fn stop(&mut self) {
        if matches!(self.state, State::Priming | State::Playing) {
            self.state = State::Stopped;
        }
    }

    /// Latch a transport failure once. The adapter must halt and reclaim any
    /// transfer. A stall can be reported before its block becomes safe to reclaim.
    pub fn fail(&mut self) {
        if self.state != State::Fault {
            self.state = State::Fault;
            self.count_fault();
        }
    }

    /// Reset the counters and prepare to prime a different plan after reclaim.
    pub fn reset(&mut self, plan: Plan) -> bool {
        if self.active_addr.is_some() {
            return false;
        }
        self.renderer = Renderer::new(plan);
        self.total_frames = plan.frames();
        for slot in &mut self.slots {
            slot.frames = 0;
        }
        self.next = 0;
        self.state = State::Priming;
        self.counters = Counters::default();
        true
    }

    fn handoff(&mut self) -> Transfer {
        let slot = &mut self.slots[self.next];
        let block = slot
            .block
            .take()
            .expect("handoff requires a CPU-owned block");
        let frames = core::mem::take(&mut slot.frames);
        if frames == 0 {
            block.fill([0; 2]);
            self.counters.underruns = self.counters.underruns.saturating_add(1);
        }
        self.active_addr = Some(core::ptr::from_ref(&*block).addr());
        self.next ^= 1;
        Transfer { block, frames }
    }

    fn count_fault(&mut self) {
        self.counters.faults = self.counters.faults.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use echolab::diagnostics::{Case, Route, Wave};
    use std::boxed::Box;

    fn plan() -> Plan {
        let first = Case {
            ms: 25,
            wave: Wave::Square,
            route: Route::Anti,
            ..Case::REFERENCE
        };
        let second = Case {
            route: Route::Right,
            wave: Wave::Pink,
            ..first
        };
        Plan::new(&[first, second], 1).unwrap()
    }

    fn playback(plan: Plan) -> Playback {
        Playback::new(
            plan,
            Box::leak(Box::new([[[i32::MIN; 2]; BLOCK_FRAMES]; 2])),
        )
    }

    fn start(playback: &mut Playback) -> Transfer {
        assert_eq!(playback.state(), State::Priming);
        assert!(playback.start().is_none());
        assert_eq!(playback.prepare(), 2);
        assert_eq!(playback.prepare(), 0);
        let transfer = playback.start().unwrap();
        assert_eq!(playback.state(), State::Playing);
        assert!(playback.start().is_none());
        transfer
    }

    #[test]
    fn alternates_two_blocks_and_matches_renderer_through_final_padding() {
        let plan = plan();
        let mut renderer = Renderer::new(plan);
        let mut playback = playback(plan);
        let mut transfer = start(&mut playback);
        let mut addresses = [0; 2];
        let mut frames = 0;
        for index in 0..(plan.frames() as usize).div_ceil(BLOCK_FRAMES) {
            let address = core::ptr::from_ref(transfer.samples()).addr();
            if index < 2 {
                addresses[index] = address;
            }
            assert_eq!(address, addresses[index % 2]);
            assert_eq!(playback.counters().frames, frames);
            playback.prepare();
            let frames_here = (plan.frames() - frames).min(BLOCK_FRAMES as u32);
            assert_eq!(transfer.plan_frames(), frames_here as usize);
            for frame in transfer.samples() {
                assert_eq!(*frame, renderer.next_frame().unwrap_or([0; 2]));
            }
            frames += frames_here;
            match playback.complete(transfer).unwrap() {
                Some(next) => transfer = next,
                None => {
                    assert_eq!(frames, plan.frames());
                    break;
                }
            }
        }
        assert_ne!(addresses[0], addresses[1]);
        assert_eq!(playback.state(), State::Complete);
        assert_eq!(
            playback.counters(),
            Counters {
                frames: plan.frames(),
                ..Counters::default()
            }
        );
        assert!(renderer.next_frame().is_none());
        assert_eq!(playback.prepare(), 0);
        assert!(playback.reset(plan));
        let transfer = start(&mut playback);
        assert_eq!(core::ptr::from_ref(transfer.samples()).addr(), addresses[0]);
        playback.stop();
        assert!(playback.complete(transfer).unwrap().is_none());
    }

    #[test]
    fn late_refills_insert_silence_without_skipping_or_replaying_plan_frames() {
        let plan = plan();
        let mut renderer = Renderer::new(plan);
        let mut playback = playback(plan);
        let first = start(&mut playback);
        let second = playback.complete(first).unwrap().unwrap();
        let mut transfer = playback.complete(second).unwrap().unwrap();
        let played = (2 * BLOCK_FRAMES) as u32;
        for _ in 0..played {
            renderer.next_frame().unwrap();
        }
        for underruns in 1..=3 {
            assert_eq!(playback.counters().frames, played);
            assert_eq!(playback.counters().underruns, underruns);
            assert_eq!(transfer.plan_frames(), 0);
            assert!(transfer.samples().iter().all(|frame| *frame == [0; 2]));
            if underruns == 3 {
                assert_eq!(playback.prepare(), 1);
            }
            transfer = playback.complete(transfer).unwrap().unwrap();
        }
        assert_eq!(transfer.plan_frames(), BLOCK_FRAMES);
        for frame in transfer.samples() {
            assert_eq!(Some(*frame), renderer.next_frame());
        }
        playback.stop();
        assert_eq!(playback.state(), State::Stopped);
        assert!(!playback.reset(plan));
        assert!(playback.complete(transfer).unwrap().is_none());
        assert_eq!(playback.counters().frames, played);
        assert!(playback.reset(plan));
    }

    #[test]
    fn wrong_completion_and_transport_failure_preserve_block_ownership() {
        let plan = plan();
        let mut playback_a = playback(plan);
        let mut playback_b = playback(plan);
        let first = start(&mut playback_a);
        let foreign = start(&mut playback_b);
        let foreign = playback_a.complete(foreign).unwrap_err();
        assert_eq!(playback_a.counters().faults, 1);
        assert_eq!(playback_a.state(), State::Playing);
        let next = playback_b.complete(foreign).unwrap().unwrap();
        playback_b.stop();
        assert!(playback_b.complete(next).unwrap().is_none());

        playback_a.fail();
        playback_a.fail();
        assert_eq!(playback_a.state(), State::Fault);
        assert_eq!(playback_a.counters().faults, 2);
        assert_eq!(playback_a.prepare(), 0);
        assert!(playback_a.start().is_none());
        assert!(!playback_a.reset(plan));
        assert!(playback_a.complete(first).unwrap().is_none());
        assert_eq!(playback_a.counters().frames, 0);
        assert!(playback_a.reset(plan));
        assert_eq!(playback_a.counters(), Counters::default());
    }

    #[test]
    fn exact_block_end_issues_no_extra_transfer_or_underrun() {
        let plan = Plan::new(
            &[Case {
                ms: 32,
                ..Case::REFERENCE
            }],
            0,
        )
        .unwrap();
        assert_eq!(plan.frames() as usize % BLOCK_FRAMES, 0);
        let mut playback = playback(plan);
        let mut current = Some(start(&mut playback));
        for _ in 0..plan.frames() as usize / BLOCK_FRAMES {
            playback.prepare();
            let transfer = current.take().unwrap();
            assert_eq!(transfer.plan_frames(), BLOCK_FRAMES);
            current = playback.complete(transfer).unwrap();
        }
        assert!(current.is_none());
        assert_eq!(playback.state(), State::Complete);
        assert_eq!(playback.counters().frames, plan.frames());
        assert_eq!(playback.counters().underruns, 0);
    }

    #[test]
    fn diagnostic_counters_saturate() {
        let plan = plan();
        let mut playback = playback(plan);
        let first = start(&mut playback);
        let second = playback.complete(first).unwrap().unwrap();
        playback.counters.underruns = u16::MAX;
        playback.counters.faults = u16::MAX;
        let silence = playback.complete(second).unwrap().unwrap();
        assert_eq!(playback.counters().underruns, u16::MAX);
        playback.fail();
        assert_eq!(playback.counters().faults, u16::MAX);
        assert!(playback.complete(silence).unwrap().is_none());
    }
}
