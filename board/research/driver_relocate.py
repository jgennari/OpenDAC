"""Offline relocation test. No output image or hardware transport."""
import argparse
from pathlib import Path
from struct import pack, unpack_from
import sys

from capstone import Cs, CS_ARCH_ARM, CS_MODE_MCLASS, CS_MODE_THUMB
from unicorn import UC_PROT_EXEC, UC_PROT_READ, UC_PROT_WRITE
from unicorn.arm_const import UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_SP

from driver_slice import STOCK, SHUTDOWN_WRITES
import trace_startup as stock

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "image"))
import nano

EXIT = 0x3E5E
CODE = [(lo, hi) for mod, lo, hi, kind, _ in STOCK if mod == 0 and kind == "code"]
SERVICES = (*stock.GPIO, *stock.DELAYS, stock.OPEN, stock.SEND,
            stock.RECEIVE, stock.CLOSE, stock.LOG)
SCRATCH = nano.SP - 4096
GLOBALS = {stock.SETTINGS: SCRATCH, 0x0300426C: SCRATCH + 0x280}


def relocate(slot, menu):
    # Keep word alignment and local branch/literal distances in each fragment.
    text = slot[0xF8C:0xF8C + 0x266E4]
    out = bytearray(menu)
    out.extend(bytes(-len(out) % 4))
    loc = {}
    for lo, hi in ((0x3E5C, 0x41D0), (stock.WRITE, 0x1581C)):
        loc.update((i, len(out) + i - lo) for i in range(lo, hi, 2))
        out.extend(bytes(hi - lo))
    for service in SERVICES:
        loc[service] = len(out)
        out.extend(b"\x00\xbe")  # Trap unless intercepted by Replay.
    stop = len(out)
    out.extend(b"\x00\xbe")
    stock.require(len(out) <= nano.MENU_LIMIT, "relocated routines exceed menu RX")
    cs = Cs(CS_ARCH_ARM, CS_MODE_THUMB | CS_MODE_MCLASS)
    cs.detail = True
    for lo, hi in CODE:
        end = lo
        for ins in cs.disasm(text[lo:hi], lo):
            end = ins.address + ins.size
            pos = loc[ins.address]
            data = ins.bytes
            if ins.mnemonic in ("bl", "b.w"):
                dst = loc[ins.operands[0].imm]
                delta = dst - pos - 4
                stock.require(-4096 <= delta < 4096 and delta % 2 == 0, "branch out of range")
                # Short displacement guarantees J1 = J2 = 1 for both signs.
                op = 0xF800 if ins.mnemonic == "bl" else 0xB800
                data = pack("<HH", 0xF000 | ((delta >> 12) & 2047), op | ((delta >> 1) & 2047))
                decoded = next(cs.disasm(data, pos))
                stock.require(decoded.mnemonic == ins.mnemonic and decoded.operands[0].imm == dst,
                              "bad branch encoding")
            elif "[pc," in ins.op_str:
                literal = ((ins.address + 4) & ~3) + ins.operands[-1].mem.disp
                dest = loc[literal]
                stock.require(dest - pos == literal - ins.address, "literal moved")
                value, = unpack_from("<I", text, literal)
                out[dest:dest + 4] = pack("<I", GLOBALS.get(value, value))
            out[pos:pos + ins.size] = data
        stock.require(end == hi, "incomplete disassembly")
    return bytes(out), loc, stop


class Relocated(stock.Replay):
    def __init__(self, slot, settings, image, loc, stop):
        super().__init__(slot, *settings)
        self.original = {v: k for k, v in loc.items()}
        self.cpu.mem_unmap(0x03000000, 0x90000)
        self.cpu.mem_map(nano.BASE, nano.MENU_LIMIT, UC_PROT_READ | UC_PROT_EXEC)
        self.cpu.mem_write(nano.BASE, image)
        self.cpu.mem_map(SCRATCH, 4096, UC_PROT_READ | UC_PROT_WRITE)
        self.cpu.mem_write(SCRATCH + 0x244, bytes(settings[:2]))
        self.cpu.mem_write(SCRATCH + 0x24D, bytes(settings[2:]))
        self.cpu.reg_write(UC_ARM_REG_SP, nano.SP)
        self.stop = nano.BASE + stop
        self.low = nano.SP

    def step(self, cpu, address, size, user):
        self.low = min(self.low, cpu.reg_read(UC_ARM_REG_SP))
        stock.require(self.low >= SCRATCH + 0x300, "stack overlaps synthetic state")
        old = self.original[address - nano.BASE]
        if EXIT <= old < stock.INIT:
            self.previous = old
        else:
            super().step(cpu, stock.BASE + old, size, user)

    def call(self, offset):
        self.cpu.reg_write(UC_ARM_REG_LR, self.stop | 1)
        self.cpu.emu_start((nano.BASE + offset) | 1, self.stop, count=10000)
        stock.require(self.cpu.reg_read(UC_ARM_REG_PC) == self.stop
                      and self.cpu.reg_read(UC_ARM_REG_SP) == nano.SP
                      and not self.bus_open and self.operation is None, "unclean return")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("slot", type=Path)
    parser.add_argument("elf", type=Path)
    args = parser.parse_args()
    slot = stock.read_slot(args.slot)
    menu = nano.elf_rx(args.elf.read_bytes(), "menu")
    image, loc, stop = relocate(slot, menu)
    peak = 0
    for f in range(6):
        for gain in (0, 1):
            for balance in (0, 12, 24):
                settings = (f, gain, balance)
                test = Relocated(slot, settings, image, loc, stop)
                test.call(loc[stock.ENTRY])
                test.event("return", None, stock.ENTRY)
                stock.require(test.events == stock.Replay(slot, *settings).run(), "startup differs")
                test.events.clear()
                test.call(loc[EXIT])
                writes = tuple((e["call_offset"], e["register"], e["value"])
                               for e in test.events if e["event"] == "i2c_write")
                stock.require(writes == SHUTDOWN_WRITES,
                              "unexpected power-down writes")
                peak = max(peak, nano.SP - test.low)
    print(f"36 relocated startup/exit cases passed, {len(menu)} + {len(image)-len(menu)} RX bytes,"
          f" {nano.MENU_LIMIT-len(image)} free, simulated stack peak {peak}")


if __name__ == "__main__":
    main()
