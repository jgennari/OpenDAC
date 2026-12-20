"""Track instruction slices for the modeled I²S transmit path."""

from bisect import bisect_left

from live_rx_verify import StreamingRxRegisters, stream_words
from live_verify import check

FADE_FRAMES = 480
FULL_FRAMES = 144_000


class SustainedRxRegisters(StreamingRxRegisters):
    block_end = 0

    def block(self, cpu, address, size, user):
        super().block(cpu, address, size, user)
        self.block_end = address + size

    def end_slice(self, pc):
        # The next emu_start reports the unexecuted tail as a new block.
        # Count only the NOPs already executed in the interrupted block.
        if self.block_address <= pc < self.block_end:
            count = bisect_left(self.block_nops, pc - self.block_address)
            self.block_nops = self.block_nops[:count]

    def capture_burst(self):
        start, stop = self.burst_start, self.burst_end
        check(start is not None and stop is not None and self.prefill <= start < stop
              and start % 2 == stop % 2 == len(self.tx_words) % 2 == 0,
              "sustained PCM burst is missing or lacks stereo alignment")
        end = stop - 32
        self.frames = (end - start) // 2
        check(FADE_FRAMES <= self.frames <= FULL_FRAMES,
              f"unexpected sustained PCM length: {self.frames} frames")
        check(not any(self.tx_words[:start]) and not any(self.tx_words[end:]),
              "nonzero PCM outside the sustained burst and fade")
        return self.tx_words[start:end]

    def verify_burst(self):
        actual = self.capture_burst()
        expected = stream_words(self.frames)
        if actual != expected:
            mismatch = next(i for i, (a, b) in enumerate(zip(actual, expected)) if a != b)
            raise ValueError(f"sustained PCM differs at frame {mismatch // 2}: "
                             f"observed {actual[mismatch]:#x}, expected {expected[mismatch]:#x}")

    @property
    def frames_written(self):
        return (len(self.tx_words) - self.burst_start) // 2 if self.burst_start is not None else 0
