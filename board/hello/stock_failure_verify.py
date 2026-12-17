"""Inject a failed transfer at boot and verify the linked Live recovery path."""
from pathlib import Path
import sys

from elftools.elf.elffile import ELFFile
from unicorn import UC_HOOK_CODE
from unicorn.arm_const import UC_ARM_REG_LR, UC_ARM_REG_R3

from live_sustain_verify import FAILED, START, muted
from live_verify import Board, Live, check, exercise, load_image, reference


class FailedBoot(Board):
    # Use the plain USB + menu model, which rejects audio MMIO.
    def enumerate(self):
        super().enumerate()
        live = Live(self, dac_id=None)
        check(muted(live, START, expected_error=1) == (FAILED, 0),
              "failed self-test did not inhibit muted Start")


def verify(elf, host, rx_host, *, corrupt):
    with elf.open("rb") as f:
        symbols = ELFFile(f).get_section_by_name(".symtab")
        state = symbols.get_symbol_by_name("__stock_state")[0]["st_value"]
        entry = symbols.get_symbol_by_name("stock_test")[0]["st_value"] & ~1
    board = FailedBoot(load_image(elf), False)
    entries = []

    def inject(cpu, address, size, data):
        entries.append(cpu.reg_read(UC_ARM_REG_R3))
        if corrupt:
            # Change the first format value after successful shutdown.
            def damage(cpu, address, size, data):
                cpu.mem_write(state + 4 + 10 * 4, b"\xff")
            ret = cpu.reg_read(UC_ARM_REG_LR) & ~1
            cpu.hook_add(UC_HOOK_CODE, damage, begin=ret, end=ret)
        else:
            cpu.reg_write(UC_ARM_REG_R3, 1)

    board.cpu.hook_add(UC_HOOK_CODE, inject, begin=entry, end=entry)
    exercise(board, host, startup=reference(rx_host, "225"))
    check(entries == [0], "unexpected stock test entry count or fault argument")
    print("Format mismatch" if corrupt else "Transfer failure", "E1 mirrored, Start blocked, Loader available")


if __name__ == "__main__":
    for corrupt in (False, True):
        verify(*map(Path, sys.argv[1:]), corrupt=corrupt)
