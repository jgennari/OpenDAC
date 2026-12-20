"""Execute the exact ARM TXR2 monitor against a paced two-bank IRQ fixture."""

import argparse
import struct
from pathlib import Path

from unicorn import UC_ERR_INSN_INVALID, UC_HOOK_CODE, UC_MEM_READ, UcError
from unicorn.arm_const import (
    UC_ARM_REG_IPSR, UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_PRIMASK,
    UC_ARM_REG_SP, UC_ARM_REG_XPSR,
)

from live_dma_linked_verify import (
    BANK, CH5, COUNTS, CTL, DMAC1, ENABLE, I2S1, LINK, LLP, POOL, RAW_BLOCK,
    RAW_TFR, XFER, LinkedBoard, check_layout, expected_words, restored,
)
from live_verify import CURRENT, IMAGE, Live, check, load_image

IRQ = 1 << 6
VECTOR = 22
ISER, ICER, ISPR, ICPR = 0xE000E100, 0xE000E180, 0xE000E200, 0xE000E280
MASK_TFR, MASK_ERR = DMAC1 + 0x310, DMAC1 + 0x330
RETURN = 0x03007320


class RollingBoard(LinkedBoard):
    def __init__(self, image, *, fault=None):
        super().__init__(image)
        self.case = fault
        self.regs.update(dict.fromkeys((ISER, ICER, ISPR, ICPR, 0xE000E004, 0xE000E010), 0))
        self.saved = None
        self.delivery = None
        self.irq_at = []
        self.terminals = []
        self.arms = []
        self.successor_first_write = None
        self.stop = None
        self.cpu.hook_add(UC_HOOK_CODE, self.pace_and_deliver)
        self.cpu.mem_write(RETURN, b"\x00\xbf")

    def pace_and_deliver(self, cpu, pc, *_):
        if self.started and (self.regs.get(XFER) or self.saved is not None):
            self.cycle += 2
            # The inherited FIFO model advances in 64-cycle quanta.
            if self.cycle % 64 == 0:
                self.advance()
        if pc == RETURN and self.saved is not None:
            self.delivery = "return"
            cpu.emu_stop()
            return
        if (self.case != "missing_irq" and self.saved is None
                and (self.case != "late_irq" or self.fifo < 8)
                and self.regs[ISER] & IRQ and not cpu.reg_read(UC_ARM_REG_PRIMASK)
                and self.regs.get(RAW_TFR, 0) & self.regs.get(MASK_TFR, 0)
                and cpu.reg_read(UC_ARM_REG_XPSR) & 0x0600FC00 == 0):
            self.delivery = "entry"
            cpu.emu_stop()

    def wait(self, condition, description, *, steps=5000, instructions=2048):
        for _ in range(steps):
            if condition():
                return
            try:
                # Let the handler reach its exception-return hook in one
                # block. Unicorn can lose Thumb IT state at a count boundary.
                self.cpu.emu_start(self.entry, self.fault - 1,
                                   count=0 if self.saved is not None else instructions,
                                   timeout=1_000_000 if self.saved is not None else 0)
            except UcError as error:
                hint = self.cpu.reg_read(UC_ARM_REG_PC) - 2
                # The same YIELD compatibility shim as the base USB fixture.
                if (error.errno != UC_ERR_INSN_INVALID or hint < IMAGE
                        or self.cpu.mem_read(hint, 2) != b"\x10\xbf"):
                    raise ValueError(f"{description}: PC {hint + 2:#x}, IRQ {self.delivery}") from error
                self.cpu.mem_write(hint, b"\x00\xbf")
                self.cpu.ctl_remove_cache(hint, hint + 2)
            pc = self.cpu.reg_read(UC_ARM_REG_PC)
            if self.saved is not None:
                check(self.delivery == "return", f"{description}: IRQ failed to return at {pc:#x}")
            check(pc != self.fault - 1, f"{description}: fault handler")
            if self.delivery == "entry":
                # Unicorn has no NVIC model. Model exception entry/return at
                # instruction boundaries and execute the linked vector target.
                self.saved = self.cpu.context_save()
                sp = (self.cpu.reg_read(UC_ARM_REG_SP) & ~7) - 32
                self.cpu.reg_write(UC_ARM_REG_SP, sp)
                self.cpu.reg_write(UC_ARM_REG_IPSR, VECTOR)
                self.cpu.reg_write(UC_ARM_REG_LR, RETURN | 1)
                self.entry, = struct.unpack("<I", self.cpu.mem_read(IMAGE + VECTOR * 4, 4))
                check(self.entry & 1 and self.entry != self.fault, "IRQ 6 missing from real vector table")
                self.irq_at.append(self.cycle - self.started)
            elif self.delivery == "return":
                self.cpu.context_restore(self.saved)
                self.saved = None
                self.entry = self.cpu.reg_read(UC_ARM_REG_PC) | 1
            else:
                self.entry = pc | 1
            self.delivery = None
        check(condition(), f"{description}: timed out at {self.entry:#x}")

    def access(self, cpu, kind, address, size, value, data):
        if address == CURRENT and kind == UC_MEM_READ and self.started:
            # Clock advances in the instruction hook while TX/IRQ runs. Keep
            # bounded abort and USB waits moving after TX ends.
            if not self.regs.get(XFER) and self.saved is None:
                self.cycle += 64
            cpu.mem_write(address, struct.pack("<I", -self.cycle & 0xFFFFFF))
            return
        if address == BANK + 0x40 and kind == UC_MEM_READ and self.regs.get(RAW_TFR):
            # Replay the physically seen FIFO_EMPTY-low disabled signature.
            cpu.mem_write(address, struct.pack("<I", self.regs[address] & ~(1 << 9)))
            return
        return super().access(cpu, kind, address, size, value, data)

    def fetch(self, address):
        slot = len(self.entries)
        check(slot < 4 and address == LLP + 24 * slot, "wrong rolling link")
        src = POOL + 3840 * slot
        nxt, ctl = (address + 24, CTL | LINK) if slot in (0, 2) else (0, CTL)
        words = struct.unpack("<6I", self.cpu.mem_read(address, 24))
        check(words == (src, I2S1 + 0x24, nxt, ctl, COUNTS[slot] * 2, 0),
              f"slot {slot}: {words!r}")
        self.entries.append(address)
        self.regs[BANK + 0x10] = nxt
        self.offset, self.remaining = src, words[4]

    def advance(self):
        pending = self.regs.get(RAW_TFR, 0)
        source = self.offset
        super().advance()
        if self.arm_count == 2 and self.successor_first_write is None and self.offset != source:
            self.successor_first_write = self.cycle - self.started
        if not pending and self.regs.get(RAW_TFR):
            self.terminals.append(self.cycle - self.started)
            self.regs[RAW_BLOCK] = CH5
            self.regs[BANK] = self.offset
            self.regs[BANK + 0x1C] = COUNTS[len(self.entries) - 1] * 2
            if self.case == "bad_witness" and len(self.terminals) == 1:
                self.regs[BANK + 0x1C] -= 2

    def peripheral_write(self, address, value):
        if address == 0xE000E010:
            self.regs[address] = value
            return
        if address == ISER:
            check(value == IRQ, "enabled an unrelated IRQ")
            self.regs[ISER] |= value
            return
        if address == ICER:
            check(value == IRQ, "disabled an unrelated IRQ")
            self.regs[ISER] &= ~value
            return
        if address == ICPR:
            check(value == IRQ, "cleared an unrelated pending IRQ")
            return
        if address in (MASK_TFR, MASK_ERR):
            check(value in (CH5 << 8, CH5 << 8 | CH5), "nonlocal DMAC mask")
            self.regs[address] = value & CH5
            return
        if address == ENABLE and value & CH5:
            self.arms.append(self.cycle - self.started)
            if self.arm_count:
                check(self.saved is not None and self.fifo >= 8, "unbounded or foreground rearm")
        if address == XFER and not value:
            self.stop = self.cycle - self.started
        return super().peripheral_write(address, value)


def report(live, rate, selector=0x52):
    payload = live.exchange(0x16, 0x96, struct.pack("<IB", rate, selector))
    check(payload[:4] == (b"TXR2" if selector == 0x52 else b"TXRW"), "wrong report magic")
    return struct.unpack_from("<14I", payload, 4)


def replay(path):
    check_layout(path)
    image = load_image(path, profile="menu64")
    for rate in (88200, 96000):
        board = RollingBoard(image)
        board.enumerate()
        live = Live(board)
        result = report(live, rate)
        evidence = report(live, 0, 0x57)
        check(result[0:4] == (0, 1, rate, sum(COUNTS[:3])) and result[7] == 2
              and result[-1] >= 28800, f"{rate}: {result}, IRQs {board.irq_at}, evidence {evidence}, terminals {board.terminals}, arms {board.arms}")
        _, a, b, c, d, entry, rearm, final, eof, stop, systick, _, _, _ = evidence
        check(a < entry <= rearm < b and c < final <= eof <= stop < d, str(evidence))
        origin = ((-systick - board.started) & 0xFFFFFF)
        check(origin + a < board.terminals[0] <= board.irq_at[0] <= board.arms[1] < origin + b
              and origin + c < board.terminals[1] <= board.irq_at[1] <= board.stop < origin + d,
              "model terminal or stop outside the firmware gap")
        acceptance = board.successor_first_write - board.terminals[0]
        check(acceptance <= 1200, "modeled first successor write exceeded 25 us")
        check(board.wire == sum((expected_words(slot) for slot in range(4)), []), "wire mismatch")
        check(board.arm_count == 2 and len(board.irq_at) == 2, "unexpected arm or IRQ count")
        check(board.regs[ISER] == board.regs[MASK_TFR] == board.regs[MASK_ERR] == 0
              and board.cpu.reg_read(UC_ARM_REG_PRIMASK) == 1, "IRQ delivery not restored")
        check(report(live, 0) == result and report(live, rate)[0] == 2, "cache/attempt regression")
        restored(board)
        print(f"{rate}: exact wire, two IRQs, terminal/rearm/stop inside gaps, "
              f"first successor write {acceptance / 48:.2f} us after terminal, "
              f"stack {0x03004000 - board.min_sp} B")
    for fault in ("bad_witness", "missing_irq", "late_irq"):
        board = RollingBoard(image, fault=fault)
        board.enumerate()
        live = Live(board)
        result = report(live, 96000)
        check(result[0] != 0 and board.arm_count == 1, f"{fault}: unsafe successor {result}")
        check(board.regs[ISER] == board.regs[MASK_TFR] == board.regs[MASK_ERR] == 0,
              f"{fault}: delivery still armed")
        if fault == "bad_witness":
            check(result[1] == 2 and report(live, 88200)[0] == 3, "wrong witness escaped quarantine")
        print(f"{fault}: successor refused, cleanup {result[1]}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    replay(parser.parse_args().elf)
