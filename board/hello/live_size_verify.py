"""Exercise the 64 KiB Live handoff and its failure path without a device."""
import argparse
from pathlib import Path
import struct

from unicorn import UC_HOOK_CODE, UC_PROT_READ, UC_PROT_WRITE

from live_rx_verify import DAC_ID, RxBoard, StreamingRxRegisters
from live_verify import IMAGE, Live, PAGE, TOP, exercise, load_image, reference, verify_loader
from rx_cases import cases
from wake_verify import check

ENTRY = IMAGE + 65536 - 8
RAM = 16384


def map_scratch(board):
    board.cpu.mem_map(TOP, RAM, UC_PROT_READ | UC_PROT_WRITE)
    board.cpu.mem_write(TOP, b"\x5a" * RAM)
    board.cpu.mem_write(TOP - PAGE, b"\xa5" * PAGE)


def checksum(data):
    value = 0x811c9dc5
    for word in data:
        value = ((value ^ word) * 0x01000193) & 0xffffffff
    return value


def verify(image, host, rx_host, menu, damaged, buffer=False):
    code, reset, fault = image
    check(len(code) == 65536, "expected full RX span")
    if damaged:
        code = code[:-1] + bytes([code[-1] ^ 1])
    status, tx, result, error = next(case[1:] for case in cases() if case[0] == "no flags")
    board = RxBoard((code, reset, fault), False, StreamingRxRegisters(status, tx, error))
    map_scratch(board)
    calls = []
    board.cpu.hook_add(UC_HOOK_CODE, lambda cpu, pc, size, _: calls.append(pc),
                       begin=ENTRY, end=ENTRY)
    board.wait(lambda: board.menu_started, "muted boot", steps=1, instructions=16_000_000)
    check(calls == ([] if damaged else [ENTRY]), f"unexpected high execution {calls}")
    expected = b"\x5a" * RAM if damaged else bytes(RAM)
    check(board.cpu.mem_read(TOP, RAM) == expected, "scratch RAM contents")
    board.enumerate()
    board.wait(lambda: board.panel.acks_read == 1, "OLED startup")
    live = Live(board, dac_id=DAC_ID, audio=menu and not damaged)
    digest = checksum(code[-4096:])
    leaf = int.from_bytes(digest.to_bytes(4, "little"), "big") ^ ENTRY
    ram = checksum(leaf ^ i for i in range(4096))
    proof = struct.pack("<4sIII", b"RX64", digest, 0 if damaged else leaf, 0 if damaged else ram)
    check(live.exchange(12, 0x8c) == proof.ljust(60, b"\0"), "invalid size report")
    check(not any(live.exchange(12, 0xff, b"\x01")), "accepted malformed size report")
    if buffer and damaged:
        from live_sustain_verify import FAILED, START, STATUS, muted
        for command in (STATUS, START, STATUS):
            check(muted(live, command, expected_error=1) == (FAILED, 0),
                  "damaged proof permitted buffered playback")
        check(board.cpu.mem_read(TOP, RAM) == expected, "damaged proof touched PCM pool")
    if menu:
        from live_rail_verify import quiet
        select, back, play = b"\x02", b"\x03", b"\x04"
        right = b"\x01" + struct.pack("<i", 1)
        left = b"\x01" + struct.pack("<i", -1)
        home = reference(host)
        revision = live.frame(False, home)
        events = [(select, ("select",)), (back, ()), (left, ("left",)),
                  (play, ("left",)), (select, ("left", "select")),
                  (play, ("left", "select")), (back, ("left",)), (right, ())]
        if damaged:
            events += [(right, ("right",)), (play, ("right",))]
        for event, path in events:
            live.input(event)
            quiet(board, "menu navigation and Settings Play")
            revision = live.frame(False, reference(host, *path))
        print(f"Music Home checksum={checksum(home):08x}", flush=True)
        verify_loader(live, revision, len(events))
    elif damaged:
        verify_loader(live, live.status(False), 0)
    else:
        # Exercise performs another bus reset and verifies every mirror page.
        exercise(board, host, startup=reference(rx_host, *map(str, (status, *result))), dac_id=DAC_ID)
    stack = len(board.cpu.mem_read(TOP - PAGE, PAGE).lstrip(b"\xa5"))
    check(0 < stack < PAGE, "stack guard exhausted")
    print(f"RX64 damaged={damaged} report={proof.hex()} stack={stack}/{PAGE}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--menu", action="store_true")
    parser.add_argument("--buffer", action="store_true")
    for arg in ("elf", "host", "rx_host"):
        parser.add_argument(arg, type=Path)
    args = parser.parse_args()
    image = load_image(args.elf, profile="menu64")
    for damaged in (False, True):
        verify(image, args.host, args.rx_host, args.menu, damaged, args.buffer)
