"""Verify the modeled codec and TX path shared by Tools and playback."""

from live_amp_verify import AmpRegisters
from live_rail_verify import RailRegisters
from wake_verify import check


class ToolRegisters(AmpRegisters):
    def finish(self):
        RailRegisters.finish(self)
        check(self.prefill and self.refilled and len(self.tx_words) % 2 == 0,
              "missing stereo TX service")
        check(any(self.tx_words) and not any(self.tx_words[-32:]), "expected PCM then silence")
