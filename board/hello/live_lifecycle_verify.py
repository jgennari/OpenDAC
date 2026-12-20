"""Replay timed shutdown, restart and fault lockout on a linked live-menu ELF."""

import argparse
from pathlib import Path
import struct

import live_amp_verify as amp
from live_rail_verify import RailBoard, quiet
from live_rx_verify import DAC_ID
from live_size_verify import map_scratch
from live_tools_verify import ToolRegisters
from live_verify import Live, load_image
from rx_cases import cases
from wake_verify import check


PLAY = b"\x04"


def play_then_stop(board, live, shutdown_case):
    model = ToolRegisters(board.rx, shutdown_case, bench=True)
    board.pending_rail = model
    live.input(PLAY)
    board.wait(lambda: any(model.tx_words[-16:]) or model.done,
               "first PCM after Start", steps=12000, instructions=8192)
    check(board.rail is model and model.active and not model.done,
          "Start did not reach active PCM")
    live.input(PLAY)
    board.wait(lambda: model.done, "shutdown and TX teardown",
               steps=50000, instructions=8192)
    quiet(board, "allow menu to finish Stop")


def verify(image):
    status, tx, _, error = next(case[1:] for case in cases() if case[0] == "no flags")
    board = RailBoard(image, status, tx, error)
    map_scratch(board)
    board.wait(lambda: board.menu_started, "muted boot", steps=1, instructions=16_000_000)
    board.enumerate()
    board.wait(lambda: board.panel.acks_read == 1, "OLED startup")
    live = Live(board, dac_id=DAC_ID, audio=True)
    live.status(False)
    live.input(b"\x01" + struct.pack("<i", 1))
    live.input(b"\x02")
    quiet(board, "opening Sine Tone without Play")

    # The transcript checks both delay guards, verified B6, IRQ2, mute and F6,
    # then receiver cleanup. The next run must traverse startup on the same CPU.
    play_then_stop(board, live, "timed")
    live.status(False)
    play_then_stop(board, live, False)
    live.status(False)

    # Unexpected Status 1 followed by no PDN_DONE in recovery. The transcript
    # forbids F6, pad, source and FE writes and still checks pin release.
    play_then_stop(board, live, "timeout")
    live.audio = False
    live.status(False)
    for _ in range(2):
        live.input(PLAY)
        quiet(board, "reject Play after unconfirmed shutdown")
        live.status(False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path, help="linked live-menu Thumb ELF")
    args = parser.parse_args()
    amp.TONE = True
    verify(load_image(args.elf, profile="menu64"))
    print("Timed Stop, same-boot restart, confirmed Stop, and fault lockout passed")
