"""Run the recorder at all three stock DAC transport call sites in Unicorn."""

import argparse
import json
from pathlib import Path
from struct import pack
import subprocess
import tempfile

from unicorn import UC_HOOK_CODE
from unicorn.arm_const import UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_SP

import recorder
from trace_startup import BASE, CLOSE, LOG, OPEN, READ, RECEIVE, RETURN, SEND, STACK, Replay, read_slot, require

BUFFER, TICK = 0x03040000, 0x03041000
SITES = (0x155BC, 0x15614, 0x15622)


def probe_code():
    from elftools.elf.elffile import ELFFile

    source = Path(__file__).with_name("trace_probe.S")
    with tempfile.TemporaryDirectory() as work:
        obj = Path(work) / "probe.o"
        subprocess.run(["clang", "--target=arm-none-eabi", "-mcpu=cortex-m3",
                        "-mthumb", "-c", source, "-o", obj], check=True)
        with obj.open("rb") as stream:
            elf = ELFFile(stream)
            if any(s["sh_type"] in ("SHT_REL", "SHT_RELA") for s in elf.iter_sections()):
                raise ValueError("unresolved probe relocation")
            return elf.get_section_by_name(".text").data()


def install(cpu, probe, capacity):
    for site in SITES:
        cpu.mem_write(BASE + site, probe[site:site + 4])
    cpu.mem_write(BASE + 0x27000, probe[0x27000:])
    cpu.mem_write(BUFFER, recorder.HEADER.pack(capacity, 0, 0))


def snapshot_events(cpu, capacity):
    return recorder.decode(cpu.mem_read(BUFFER, recorder.HEADER.size + capacity * recorder.ENTRY.size))


class Instrumented(Replay):
    def __init__(self, slot, probe):
        super().__init__(slot, 0, 0, 12)
        self.limit = BASE + len(probe)
        install(self.cpu, probe, 55)

    def step(self, cpu, address, size, data):
        # Leave Replay.previous at the original BL while the shim executes.
        if BASE + 0x27000 <= address < self.limit:
            return
        if address - BASE in SITES:
            cpu.mem_write(TICK, pack("<I", len(self.events)))
        super().step(cpu, address, size, data)


def check_read_failure(slot, probe, failed):
    # Exercise the real read wrapper alone. Pre-fill the output to distinguish
    # unchanged destination memory from a byte supplied by the mock controller.
    # Use a fresh CPU without the startup replay's successful bus model.
    from unicorn import Uc, UC_ARCH_ARM, UC_MODE_MCLASS, UC_MODE_THUMB
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    cpu.mem_map(0x03000000, 0x90000)
    cpu.mem_write(BASE, slot[0xF8C:0xF8C + 0x266E4])
    install(cpu, probe, 2)
    destination = STACK - 0x1000
    cpu.mem_write(destination, b"\xa5")

    def stub(uc, address, size, data):
        offset = address - BASE
        if offset not in (OPEN, SEND, RECEIVE, CLOSE, LOG):
            return
        if offset == RECEIVE and failed != RECEIVE:
            uc.mem_write(destination, b"\x5a")
        uc.reg_write(UC_ARM_REG_R0, 0xFFFFFFFF if offset == failed else 0)
        uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))

    cpu.hook_add(UC_HOOK_CODE, stub)
    cpu.reg_write(UC_ARM_REG_SP, STACK)
    cpu.reg_write(UC_ARM_REG_LR, RETURN | 1)
    cpu.reg_write(UC_ARM_REG_R0, 0xF0000)
    cpu.reg_write(UC_ARM_REG_R1, destination)
    cpu.emu_start((BASE + READ) | 1, RETURN, count=1000)
    value = 0xA5 if failed == RECEIVE else 0x5A
    require(cpu.reg_read(UC_ARM_REG_PC) == RETURN and cpu.reg_read(UC_ARM_REG_R0) == value,
            "unexpected stock read result")
    snapshot = snapshot_events(cpu, 2)
    require(snapshot["events"] == [
        dict(tick=0, event=0x15614, arg0=0xF000000, arg1=0xFFFFFFFF if failed == SEND else 0),
        dict(tick=0, event=0x15622, arg0=0xF000000 | value, arg1=0xFFFFFFFF if failed == RECEIVE else 0),
    ] and not snapshot["dropped"], "lost read failure status")


def check(slot):
    baseline = Replay(slot, 0, 0, 12).run()
    probe = probe_code()
    for failed in (SEND, RECEIVE):
        check_read_failure(slot, probe, failed)
    test = Instrumented(slot, probe)
    require(test.run() == baseline, "probe changed startup calls")
    snapshot = snapshot_events(test.cpu, 55)
    expected = []
    for i, event in enumerate(baseline):
        if event["event"] not in ("i2c_write", "i2c_read"):
            continue
        reg = event["register"] << 8
        if event["event"] == "i2c_read":
            expected.append(dict(tick=i, event=event["selector_call_offset"], arg0=reg, arg1=0))
        expected.append(dict(tick=i, event=event["transport_call_offset"],
                             arg0=reg | event["value"], arg1=0))
    require(len(expected) == 55 and not snapshot["dropped"] and snapshot["events"] == expected,
            "recorder disagrees with unmodified stock replay")
    print(json.dumps(dict(simulated=True, tick_unit="event_index", recorder=snapshot)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("slot", type=Path)
    check(read_slot(parser.parse_args().slot))
