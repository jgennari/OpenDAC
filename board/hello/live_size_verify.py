"""Shared scratch mapping and checksum for linked firmware replays."""

from unicorn import UC_PROT_READ, UC_PROT_WRITE

from live_verify import IMAGE, PAGE, TOP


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
