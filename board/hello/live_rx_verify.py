"""Verify the menu's one-shot muted RX proof and Live USB handoff in Unicorn."""

from math import sin, tau

from unicorn import UC_HOOK_BLOCK

from live_verify import Board, IMAGE, PAGE, VTOR
from rx_verify import FIFO, I2S, ROUTE_REGS, RxRegisters
from tx_verify import CTRL, RESET
from wake_verify import CLOCK, CODEC_INPUT, CODEC_REGS, GUARDS, MUTE, MUTE_DATA, MUTE_DIR, UC_MEM_READ, check


DAC_ID = bytes.fromhex("43 13 10")
AUDIO_MMIO = ROUTE_REGS | GUARDS.keys() | set(CODEC_REGS)


def trunc_div(value, divisor):
    return (abs(value) // divisor) * (-1 if value < 0 else 1)


def stream_words(frames=4800):
    """Reconstruct quantized PCM16, gain, stop fade and stereo I²S packing."""
    words = []
    for frame in range(frames):
        phase = ((frame % 48) * 1024 + 24) // 48
        sample = round(3277 * sin(tau * phase / 1024))
        sample = trunc_div(sample * min(frame, 480), 480)
        sample = trunc_div(sample, 8)
        if frame >= frames - 480:
            sample = trunc_div(sample * (frames - 1 - frame), 480)
        word = (sample * 512) & 0xFFFFFFFF
        words.extend((word, word))
    return words


class StreamingRxRegisters(RxRegisters):
    def __init__(self, status, transactions, fault):
        super().__init__(status, transactions, fault)
        self.burst_start = None
        self.burst_end = None
        self.last_burst_poll = None

    def read_tx(self, address, now):
        if address == FIFO and self.active:
            if self.codec.index == self.burst_edge:
                self.last_burst_poll = len(self.tx_words)
                if self.burst_start is None:
                    self.burst_start = self.last_burst_poll
            elif self.burst_start is not None and self.burst_end is None:
                # The next I²C read services TX once before its START edge.
                # Exclude those refills from the burst's sixteen silent pairs.
                self.burst_end = self.last_burst_poll
        return super().read_tx(address, now)

    def verify_burst(self):
        start, stop = self.burst_start, self.burst_end
        expected = stream_words()
        check(start is not None and stop is not None and start >= self.prefill
              and start % 2 == stop % 2 == len(self.tx_words) % 2 == 0,
              "could not locate the stereo PCM burst between the codec reads")
        end = start + len(expected)
        actual = self.tx_words[start:end]
        if actual != expected:
            mismatch = next((i for i, (a, b) in enumerate(zip(actual, expected)) if a != b),
                            len(actual))
            raise ValueError(f"PCM stream differs at word {mismatch}: "
                             f"observed {actual[mismatch:mismatch + 2]}, "
                             f"expected {expected[mismatch:mismatch + 2]}")
        check(stop - end == 32 and not any(self.tx_words[end:]),
              f"PCM stream ended with {(stop - end) // 2} silent pairs before the next codec read")
        check(not any(self.tx_words[:start]), "nonzero PCM before the stream window")


class RxBoard(Board):
    def __init__(self, image, oled_healthy, rx):
        super().__init__(image, oled_healthy)
        self.menu_started = False
        self.cpu.mem_map(MUTE_DATA, PAGE)
        self.image_end = IMAGE + len(image[0]) - 1
        self.attach_rx(rx)

    def attach_rx(self, rx):
        self.rx = rx
        self.rx_hook = self.cpu.hook_add(UC_HOOK_BLOCK, rx.block,
                                         begin=IMAGE, end=self.image_end)

    def finish_rx(self):
        self.rx.finish()
        self.cpu.hook_del(self.rx_hook)

    def audio_access(self, cpu, kind, address, size, value, user):
        if self.rx.active:
            check(self.rx.values[MUTE_DIR] & MUTE and not self.rx.values[MUTE_DATA] & MUTE,
                  "mute pin was released or driven high during I²S")
        self.rx.access(cpu, kind, address, size, value, user)

    def access(self, cpu, kind, address, size, value, user):
        if not self.menu_started:
            if address == VTOR and kind != UC_MEM_READ:
                self.rx.access(cpu, kind, address, size, value, user)
            elif address in AUDIO_MMIO:
                self.audio_access(cpu, kind, address, size, value, user)
                return
            else:
                check(address == CTRL and kind != UC_MEM_READ and value == 0,
                      f"unexpected MMIO before menu startup at {address:#x}")
                check(CLOCK in self.rx.reads, "menu started without checking the RX wake guard")
                self.finish_rx()
                self.menu_started = True
                cpu.emu_stop()
        else:
            # Menu input shares the codec pad read. USB and SARADC use
            # separate fields of two of the audio clock guard registers.
            menu_access = (address == CODEC_INPUT and kind == UC_MEM_READ or
                           kind != UC_MEM_READ and (address, value) in
                           ((RESET, 0x00070000), (CLOCK, 1 << 19)))
            check(menu_access or address not in AUDIO_MMIO and not I2S <= address < I2S + PAGE,
                  f"audio MMIO after menu startup at {address:#x}")
        super().access(cpu, kind, address, size, value, user)
