"""Replay one-click audio tools and Stop through the actual Thumb menu."""
import struct
import live_amp_verify as amp
import sys
from pathlib import Path

from live_amp_verify import AmpRegisters
from live_rail_verify import RailBoard, RailRegisters, quiet
from live_rx_verify import DAC_ID
from live_size_verify import map_scratch
from live_verify import Live, PAGE, TOP, load_image
from rx_cases import cases
from wake_verify import check


class ToolRegisters(AmpRegisters):
    def finish(self):
        RailRegisters.finish(self)
        check(self.prefill and self.refilled and len(self.tx_words) % 2 == 0,
              "missing stereo TX service")
        check(any(self.tx_words) and not any(self.tx_words[-32:]), "expected PCM then silence")


def verify(image, index, fault=False):
    status, tx, _, error = next(case[1:] for case in cases() if case[0] == "no flags")
    board = RailBoard(image, status, tx, error)
    map_scratch(board)
    board.wait(lambda: board.menu_started, "muted boot", steps=1, instructions=16_000_000)
    board.enumerate()
    board.wait(lambda: board.panel.acks_read == 1, "OLED startup")
    live = Live(board, dac_id=DAC_ID, audio=True)
    live.status(False)
    live.input(b"\x01" + struct.pack("<i", index))
    live.input(b"\x02")
    quiet(board, "opening tool without Play")
    model = ToolRegisters(board.rx, fault, bench=True)
    board.pending_rail = model
    live.input(b"\x04")
    board.wait(lambda: any(model.tx_words[-16:]) or model.done,
               "first nonzero PCM", steps=12000, instructions=8192)
    check(not model.done, "missed active Stop")
    live.input(b"\x04")
    board.wait(lambda: model.done, "teardown", steps=50000, instructions=8192)
    if index == 7:
        check(not any(model.tx_words[1::2]), "Bench Test should begin on left only")
    if fault == "timeout":
        live.audio = False
        live.input(b"\x04")
        quiet(board, "restart after shutdown fault")
    live.status(False)
    used = len(board.cpu.mem_read(TOP - PAGE, PAGE).lstrip(b"\xa5"))
    check(0 < used < PAGE, "stack exhausted")
    print(f"Tool {index} Stop fault={fault} stack={used}/{PAGE}", flush=True)


if __name__ == "__main__":
    amp.TONE = True
    image = load_image(Path(sys.argv[1]), profile="menu64")
    for index in range(1, 8):
        verify(image, index)
    verify(image, 1, "timeout")
