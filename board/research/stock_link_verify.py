# /// script
# requires-python = ">=3.11"
# dependencies = ["capstone==5.0.6", "pyelftools==0.32", "unicorn==2.1.4"]
# ///
"""Verify the linked live-stock menu against the Nano slot in Unicorn."""

import argparse
from itertools import product, zip_longest
from pathlib import Path
from struct import unpack_from

from elftools.common.exceptions import ELFError
from elftools.elf.elffile import ELFFile
from unicorn import (
    UC_ARCH_ARM, UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE,
    UC_MODE_MCLASS, UC_MODE_THUMB, UC_PROT_EXEC, UC_PROT_READ, UC_PROT_WRITE, Uc, UcError,
)
from unicorn.arm_const import (
    UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2,
    UC_ARM_REG_R3, UC_ARM_REG_SP, UC_CPU_ARM_CORTEX_M3,
)

from driver_relocate import SCRATCH, SERVICES, nano
from driver_slice import SHUTDOWN_WRITES, contains
from trace_startup import RECEIVE, SEND, Replay, read_slot, require, verify

STACK_BOTTOM = SCRATCH + 0x300
STACK_TOP = nano.SP
RECORDER_SIZE = 0x200
RETURN = STACK_TOP  # Unmapped, outside the ELF and the emulated RAM.
PAGE = 0x1000
ARG_REGS = (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3)


def inspect(elf):
    require(elf.elfclass == 32 and elf.little_endian and elf["e_machine"] == "EM_ARM"
            and elf["e_type"] == "ET_EXEC", "expected a linked ARM ELF32 executable")
    loads = list(elf.iter_segments(type="PT_LOAD"))
    require(len(loads) == 1, "expected one menu load segment")
    image = loads[0]
    require(image["p_flags"] == 5 and image["p_vaddr"] == image["p_paddr"] == nano.BASE
            and 0 < image["p_filesz"] == image["p_memsz"] <= nano.MENU_LIMIT,
            "expected a file-backed RX menu segment")
    rx = image.data()
    require(len(rx) == image["p_filesz"], "truncated menu segment")
    require(nano.vectors(rx, "menu") == elf["e_entry"], "ELF entry disagrees with reset")
    text = elf.get_section_by_name(".text")
    require(text is not None and text["sh_flags"] == 6 and image.section_in_segment(text),
            "expected executable .text in menu segment")
    code = (text["sh_addr"], text["sh_addr"] + text["sh_size"])

    symbols = elf.get_section_by_name(".symtab")
    require(symbols is not None, "expected an ELF symbol table")
    addresses = {}
    for name in ("__stock_state", "stock_test", "stock_service"):
        matches = symbols.get_symbol_by_name(name) or []
        require(len(matches) == 1 and matches[0]["st_shndx"] != "SHN_UNDEF",
                f"expected one defined {name} symbol")
        symbol = matches[0]
        address = symbol["st_value"]
        if name == "__stock_state":
            require(address == SCRATCH, f"{name} must be at {SCRATCH:#010x}")
        else:
            require(symbol["st_info"]["type"] == "STT_FUNC" and address & 1
                    and symbol["st_size"] >= 2
                    and contains((code,), address & ~1, symbol["st_size"]),
                    f"expected a Thumb function in .text for {name}")
        addresses[name] = address
    return rx, code, addresses["stock_test"], addresses["stock_service"] & ~1


def operation(kind, register, value):
    return (kind << 29) | (register << 8) | value


def expected(slot, settings):
    replay = Replay(slot, *settings)
    events = replay.run()
    verify(events, *settings, replay.status)
    words, transfers = [], []
    for event in events:
        kind = event["event"]
        if kind in ("i2c_write", "i2c_read"):
            transfers.append((SEND, len(words)))
            if kind == "i2c_read":
                transfers.append((RECEIVE, len(words)))
            words.append(operation(1 if kind == "i2c_write" else 2,
                                   event["register"], event["value"]))
        elif kind == "gpio":
            service = SERVICES.index(event["target_offset"])
            words.append((3 << 29) | (service << 16) | (event["bank"] << 12)
                         | (event["pin"] << 4) | event["value"])
        elif kind == "delay":
            service = SERVICES.index(event["target_offset"])
            words.append((4 << 29) | (service << 16) | event["argument"])
    for _, register, value in SHUTDOWN_WRITES:
        transfers.append((SEND, len(words)))
        words.append(operation(1, register, value))
    return words, transfers


class LinkedMenu:
    def __init__(self, rx, code, entry, service):
        self.code = code
        self.entry = entry
        self.service = service
        mapped_size = (len(rx) + PAGE - 1) & -PAGE
        self.cpu = Uc(UC_ARCH_ARM, UC_MODE_MCLASS | UC_MODE_THUMB)
        self.cpu.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M3)
        self.cpu.mem_map(nano.BASE, mapped_size, UC_PROT_READ | UC_PROT_EXEC)
        self.cpu.mem_write(nano.BASE, rx)
        self.cpu.mem_map(SCRATCH, PAGE, UC_PROT_READ | UC_PROT_WRITE)
        self.cpu.mem_write(SCRATCH, bytes(STACK_BOTTOM - SCRATCH))
        self.cpu.hook_add(UC_HOOK_CODE, self.step)
        self.cpu.hook_add(UC_HOOK_MEM_WRITE, self.write)
        # Broad read hooks interfere with Thumb IT blocks in Unicorn.
        if len(rx) < mapped_size:
            self.cpu.hook_add(UC_HOOK_MEM_READ, self.read_slack,
                              begin=nano.BASE + len(rx), end=nano.BASE + mapped_size - 1)
        self.low_sp = STACK_TOP
        self.pending = None
        self.transfers = []

    def write(self, cpu, access, address, size, value, _):
        ranges = ((SCRATCH, STACK_BOTTOM), (STACK_BOTTOM, STACK_TOP))
        require(contains(ranges, address, size),
                f"out-of-bounds write at {address:#010x} +{size}")

    def read_slack(self, cpu, access, address, size, value, _):
        pc = cpu.reg_read(UC_ARM_REG_PC)
        raise ValueError(f"read past RX image at {address:#010x} +{size} from PC {pc:#010x}")

    def step(self, cpu, address, size, _):
        require(contains((self.code,), address, size),
                f"execution outside .text at {address:#010x} +{size}")
        sp = cpu.reg_read(UC_ARM_REG_SP)
        require(STACK_BOTTOM <= sp <= STACK_TOP and sp % 4 == 0,
                f"invalid SP {sp:#010x} at {address:#010x}")
        self.low_sp = min(self.low_sp, sp)

        if self.pending is not None and address == self.pending[0]:
            _, service = self.pending
            self.transfers.append((service, cpu.reg_read(UC_ARM_REG_R0)))
            self.pending = None
        if address == self.service:
            index = cpu.reg_read(UC_ARM_REG_R0)
            require(index < len(SERVICES), f"invalid stock_service index {index}")
            service = SERVICES[index]
            if service in (SEND, RECEIVE):
                require(self.pending is None, "nested stock_service transfer")
                self.pending = (cpu.reg_read(UC_ARM_REG_LR) & ~1, service)

    def run(self, settings, fail_at):
        for reg, value in zip(ARG_REGS, (*settings, fail_at)):
            self.cpu.reg_write(reg, value)
        self.cpu.reg_write(UC_ARM_REG_SP, STACK_TOP)
        self.cpu.reg_write(UC_ARM_REG_LR, RETURN | 1)
        self.cpu.emu_start(self.entry, RETURN, count=100_000)
        require(self.cpu.reg_read(UC_ARM_REG_PC) == RETURN
                and self.cpu.reg_read(UC_ARM_REG_SP) == STACK_TOP
                and self.pending is None, "stock_test did not return cleanly")
        result = self.cpu.reg_read(UC_ARM_REG_R0)
        want_result = int(fail_at == 0)
        require(result == want_result, f"stock_test returned {result}, expected {want_result}")

        data = self.cpu.mem_read(SCRATCH, RECORDER_SIZE)
        count, = unpack_from("<I", data)
        require(count <= RECORDER_SIZE // 4 - 1, f"invalid recorder event count {count}")
        return unpack_from(f"<{count}I", data, 4)


def check_words(observed, wanted):
    for index, (actual, expected_word) in enumerate(zip_longest(observed, wanted), 1):
        require(actual == expected_word,
                f"event {index}: got {hex(actual) if actual is not None else 'end'},"
                f" expected {hex(expected_word) if expected_word is not None else 'end'}")


def check(slot, image):
    peak = failures = 0
    for settings in product(range(6), (0, 1), (0, 12, 24)):
        words, transfers = expected(slot, settings)
        # Cover write SEND, read selector SEND, RECEIVE and shutdown SEND.
        read_end = next(index for index, (service, _) in enumerate(transfers, 1)
                        if service == RECEIVE)
        for fail_at in (0, 1, read_end - 1, read_end, len(transfers)):
            try:
                menu = LinkedMenu(*image)
                observed = menu.run(settings, fail_at)
                expected_calls = [service for service, _ in transfers]
                require([service for service, _ in menu.transfers] == expected_calls,
                        "stock_service transfer sequence differs from replay")
                rejected = [index for index, (_, result) in enumerate(menu.transfers, 1) if result]
                require(rejected == ([fail_at] if fail_at else []),
                        f"rejected transfers {rejected}, expected failure index {fail_at}")
                wanted = words
                if fail_at and fail_at != read_end - 1:
                    _, event = transfers[fail_at - 1]
                    wanted = words[:event] + words[event + 1:]
                # Stock still issues RECEIVE after a failed selector SEND.
                failures += bool(fail_at)
                check_words(observed, wanted)
                peak = max(peak, STACK_TOP - menu.low_sp)
            except (ValueError, UcError) as error:
                raise ValueError(f"filter={settings[0]} gain={settings[1]} balance={settings[2]}"
                                 f" fail_at={fail_at}: {error}") from error
    return failures, peak


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("slot", type=Path, help="verified local Nano 1.6.0 slot-0.bin")
    parser.add_argument("elf", type=Path, help="linked ARM menu ELF built with live-stock")
    args = parser.parse_args()
    try:
        with args.elf.open("rb") as file:
            image = inspect(ELFFile(file))
        failures, peak = check(read_slot(args.slot), image)
    except (OSError, ELFError, ValueError, UcError) as error:
        parser.exit(1, f"stock_link_verify: {error}\n")
    print(f"36 linked startup/shutdown cases and {failures} injected failures passed."
          f" Peak emulated stack use {peak} bytes.")


if __name__ == "__main__":
    main()
