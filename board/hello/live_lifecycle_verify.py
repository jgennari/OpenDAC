"""Verify linked Virtual Nano boot, Loader recovery and Tools lifecycle."""

import argparse
from pathlib import Path
import struct

from unicorn import UC_HOOK_CODE

import live_amp_verify as amp
from live_buffer_verify import mirror
from live_rail_verify import RailBoard, quiet
from live_rx_verify import DAC_ID
from live_sd_verify import SdBoard, wait_frame
from live_size_verify import RAM, checksum, map_scratch
from live_tools_verify import ToolRegisters
from live_verify import IMAGE, PAGE, PLAYER_PROFILE, REVERSE_BITS, TOP, Live, load_image, verify_loader
from phase5_verify import Frame
from rx_cases import cases
from wake_verify import check


PLAY = b"\x04"


def verify_boot(image, *, damaged=False):
    code, reset, fault = image
    if damaged:
        code = code[:-1] + bytes((code[-1] ^ 1,))
    board = SdBoard((code, reset, fault), oled_healthy=not damaged)
    entry = IMAGE + len(code) - 8
    calls = []
    board.cpu.hook_add(UC_HOOK_CODE, lambda _cpu, pc, _size, _: calls.append(pc),
                       begin=entry, end=entry)
    board.wait(lambda: board.menu_started, "RX proof before SysTick",
               steps=1, instructions=16_000_000)
    check(calls == ([] if damaged else [entry]), f"unexpected high execution: {calls}")
    expected = b"\x5a" * RAM if damaged else bytes(RAM)
    check(board.cpu.mem_read(TOP, RAM) == expected, "unexpected boot scratch contents")

    board.enumerate()
    board.wait(lambda: board.panel.acks_read >= 1, "OLED address")
    if not damaged:
        board.wait(lambda: sum(packet.startswith(b"\x78\x40") for packet in board.panel.packets) >= 4,
                   "complete initial OLED frame", steps=8192, instructions=8192)
    live = Live(board, dac_id=DAC_ID, audio=not damaged)
    revision, pixels = mirror(live, not damaged)
    check(Frame(revision, 2, pixels).player_home(), "unexpected boot Home")
    live.diagnostics(not damaged, revision, 0)
    digest = checksum(code[-PAGE:])
    leaf = int.from_bytes(digest.to_bytes(4, "little"), "big") ^ entry
    ram = checksum(leaf ^ word for word in range(RAM // 4))
    proof = struct.pack("<4sIII", b"RX64", digest, 0 if damaged else leaf, 0 if damaged else ram)
    check(live.exchange(12, 0x8c) == proof.ljust(60, b"\0"), "invalid RX152 proof")
    for command, payload in ((2, b"\xff"), (3, b"\x10"), (12, b"\x01")):
        check(not any(live.exchange(command, 0xff, payload)), "malformed request accepted")
    check(live.status(not damaged) == revision, "malformed request changed the frame")
    if damaged:
        check(board.panel.packets == [b"\x78"] and board.panel.bits is None
              and board.panel.acks_read == 1, "OLED traffic continued after address NACK")
        live.input(b"\x01" + struct.pack("<i", 1))
        live.input(b"\x02")
        live.input(b"\x02")
        wait_frame(live, "Sine Tone after damaged boot",
                   lambda frame: frame.text(2, 0, "SINE TONE"))
        live.input(PLAY)
        quiet(board, "reject Play after damaged boot")
        verify_loader(live, live.status(False), 4)
    else:
        mounted = b"".join(packet[2:] for packet in board.panel.packets
                           if packet.startswith(b"\x78\x40"))
        check(mounted[-512:] == pixels[::-1].translate(REVERSE_BITS),
              "OLED differs from the complete USB mirror")
        board.enumerate()
        check(mirror(live, True) == (revision, pixels), "USB reset changed the live frame")
        board.wheel_right()
        moved, pixels = mirror(live, True, after=revision)
        check(Frame(moved, 2, pixels).text(25, 13, "TOOLS"), "physical wheel did not select Tools")
    check(not board.sd.commands, "boot or Home navigation initialized SD")
    print(f"RX152 boot, OLED {'NACK' if damaged else 'ACK'} and Live control passed", flush=True)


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
    live.input(b"\x02")  # Tools
    live.input(b"\x02")  # Sine Tone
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
    parser.add_argument("elf", type=Path, help="linked 152 KiB Virtual Nano player ELF")
    args = parser.parse_args()
    amp.TONE = True
    image = load_image(args.elf, profile=PLAYER_PROFILE)
    verify_boot(image)
    verify_boot(image, damaged=True)
    verify(image)
    print("Timed Stop, same-boot restart, confirmed Stop, and fault lockout passed")
