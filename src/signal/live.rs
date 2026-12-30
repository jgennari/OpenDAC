use super::{FADE_FRAMES, Generator, Signal};

impl Signal {
    /// Source frames for a live session. Oscillators and stereo checks sustain.
    pub fn live_frames(self) -> Option<u32> {
        match self {
            Self::White | Self::Pink | Self::Brown | Self::Linear | Self::Log | Self::BenchTest => {
                Some(self.frames())
            }
            _ => None,
        }
    }
}

/// Stateful 48 kHz source for the IRQ player. Samples are left justified in
/// 32-bit DMA words. A silent pause does not consume the source timeline.
pub struct Live {
    generator: Generator,
    signal: Signal,
    remaining: u32,
    gain: u32,
}

impl Live {
    pub fn new(signal: Signal) -> Option<Self> {
        Some(Self {
            generator: Generator::new(signal)?,
            signal,
            remaining: signal.live_frames().unwrap_or(u32::MAX),
            gain: 0,
        })
    }

    /// Fill one 10 ms block or the final partial block. Return its source frame
    /// count and whether the transport should drain after this block.
    pub fn render(
        &mut self,
        desired: Signal,
        paused: bool,
        stop: bool,
        out: &mut [[u32; 2]; FADE_FRAMES as usize],
    ) -> (usize, bool) {
        self.render_serviced(desired, paused, stop, out, &mut || {})
    }

    /// Service foreground work every 32 frames without splitting the block
    /// or restarting the gain and retuning envelopes.
    pub fn render_serviced(
        &mut self,
        desired: Signal,
        paused: bool,
        stop: bool,
        out: &mut [[u32; 2]; FADE_FRAMES as usize],
        service: &mut dyn FnMut(),
    ) -> (usize, bool) {
        if self.remaining == 0 || (stop && self.gain == 0) {
            return (0, true);
        }
        if paused && !stop && self.gain == 0 {
            out.fill([0; 2]);
            return (0, false);
        }

        let total = self.signal.live_frames();
        if !paused && !stop && total == Some(self.remaining) {
            // Finite signals already have the reference startup envelope.
            self.gain = FADE_FRAMES;
        }
        let mut previous = None;
        if !stop
            && desired != self.signal
            && desired.live_frames() == total
            && let Some(mut next) = Generator::new(desired)
        {
            next.tone.phase = self.generator.tone.phase;
            next.sweep_phase = self.generator.sweep_phase;
            next.log_hz = self.generator.log_hz;
            next.linear_hz = self.generator.linear_hz;
            next.linear_remainder = self.generator.linear_remainder;
            next.frame = self.generator.frame;
            previous = Some(core::mem::replace(&mut self.generator, next));
            self.signal = desired;
        }

        let mut count = self.remaining.min(FADE_FRAMES);
        if stop {
            count = count.min(self.gain);
        }
        for (index, frame) in out[..count as usize].iter_mut().enumerate() {
            if index != 0 && index % 32 == 0 {
                service();
            }
            let [mut left, mut right] = self.generator.next_frame(total);
            if let Some(previous) = &mut previous {
                let [l, r] = previous.next_frame(total);
                let mix = index as i32 + 1;
                left = l + (left - l) * mix / FADE_FRAMES as i32;
                right = r + (right - r) * mix / FADE_FRAMES as i32;
            }
            self.gain = if paused || stop {
                self.gain.saturating_sub(1)
            } else {
                (self.gain + 1).min(FADE_FRAMES)
            };
            *frame =
                [left, right].map(|v| ((v * self.gain as i32 / FADE_FRAMES as i32) << 16) as u32);
        }
        if total.is_some() {
            self.remaining -= count;
        }
        (count as usize, stop || self.remaining == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finite_signals_match_the_reference_through_eof() {
        for signal in [
            Signal::White,
            Signal::Pink,
            Signal::Brown,
            Signal::Linear,
            Signal::Log,
            Signal::BenchTest,
        ] {
            let mut live = Live::new(signal).unwrap();
            let mut reference = Generator::new(signal).unwrap();
            let mut expected = [[0; 2]; FADE_FRAMES as usize];
            let mut actual = [[0; 2]; FADE_FRAMES as usize];
            let mut played = 0;
            loop {
                let (count, eof) = live.render(signal, false, false, &mut actual);
                reference.render(&mut expected[..count]);
                for (actual, expected) in actual[..count].iter().zip(&expected) {
                    assert_eq!(
                        *actual,
                        expected.map(|sample| ((i32::from(sample)) << 16) as u32),
                        "{signal:?}"
                    );
                }
                played += count as u32;
                if eof {
                    assert_eq!(played, signal.frames());
                    assert_eq!(live.render(signal, false, false, &mut actual), (0, true));
                    break;
                }
            }
        }
    }

    #[test]
    fn sustain_pause_and_stop_keep_source_progress_distinct_from_wire_silence() {
        let signal = Signal::Sine(440);
        let mut live = Live::new(signal).unwrap();
        let mut block = [[0; 2]; FADE_FRAMES as usize];
        let full = (block.len(), false);
        assert_eq!(live.render(signal, true, false, &mut block), (0, false));
        for _ in 0..=signal.frames() / FADE_FRAMES {
            assert_eq!(live.render(signal, false, false, &mut block), full);
        }
        assert_eq!(live.render(signal, true, false, &mut block), full);
        assert_eq!(block.last(), Some(&[0; 2]));
        let phase = live.generator.tone.phase;
        let desired = Signal::Sine(880);
        assert_eq!(live.render(desired, true, false, &mut block), (0, false));
        assert!(block.iter().all(|frame| *frame == [0; 2]));
        assert_eq!(live.generator.tone.phase, phase);
        assert_eq!(live.render(desired, false, false, &mut block), full);
        assert_eq!(live.generator.tone.hz, 880);
        assert_eq!(
            live.render(desired, false, true, &mut block),
            (block.len(), true)
        );
        assert_eq!(block.last(), Some(&[0; 2]));
        assert_eq!(live.render(desired, false, true, &mut block), (0, true));
    }

    #[test]
    fn sweep_division_matches_the_reference_at_every_linear_frame() {
        use super::super::{HZ_SCALE, MIN_HZ, SWEEP_LAST, SWEEP_SPAN, phase_step};
        let mut generator = Generator::new(Signal::Linear).unwrap();
        for frame in 0..=SWEEP_LAST {
            let hz = u64::from(MIN_HZ) * HZ_SCALE
                + SWEEP_SPAN * u64::from(frame) / u64::from(SWEEP_LAST);
            assert_eq!(generator.linear_hz, hz);
            assert_eq!(phase_step(hz), (((hz << 8) + 24_000) / 48_000) as u32);
            generator.next_frame(Some(SWEEP_LAST + 1));
        }
    }

    #[test]
    fn sweep_edit_keeps_the_log_cursor_at_the_elapsed_frame() {
        let mut live = Live::new(Signal::Linear).unwrap();
        let mut reference = Live::new(Signal::Log).unwrap();
        let mut block = [[0; 2]; FADE_FRAMES as usize];
        for _ in 0..500 {
            live.render(Signal::Linear, false, false, &mut block);
            reference.render(Signal::Log, false, false, &mut block);
        }
        assert_eq!(live.generator.log_hz, reference.generator.log_hz);
        assert!(live.generator.log_hz > 600 * super::super::HZ_SCALE);
        live.render(Signal::Log, false, false, &mut block);
        reference.render(Signal::Log, false, false, &mut block);
        assert_eq!(live.generator.log_hz, reference.generator.log_hz);
        assert_eq!(live.remaining, reference.remaining);
    }
}
