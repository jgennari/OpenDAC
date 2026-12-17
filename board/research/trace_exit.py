"""Exercise stock M33 teardown and the M0 USB exit with synthetic I/O."""

import argparse
import json
from pathlib import Path
from struct import pack

from unicorn import Uc, UC_ARCH_ARM, UC_MODE_MCLASS, UC_MODE_THUMB, UC_HOOK_CODE
from unicorn.arm_const import (
    UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1,
    UC_ARM_REG_R2, UC_ARM_REG_R3, UC_ARM_REG_R8, UC_ARM_REG_SP,
)

from trace_probe import TICK, install, probe_code, snapshot_events
from stock_rails import file_offset, module, read_slot

M0, M33 = 0x03050000, 0x03080440
HEAD, RECORD = 0x0300DC1C, 0x0302315C
INIT, STREAM, ERRORS = 0x0300D0CC, 0x0300D85C, 0x0300426E
STACK = 0x03048000
# Calls outside the selected branch logic. In particular event F1 may mute
# audio and wait for DMA on hardware. Its internal side effects are excluded.
STUBS = {
    M33 + 0x20B4: "dispatch", M0 + 0x19952: "cleanup",
    M0 + 0x4DF8: "mux", M0 + 0x8F88: "direction", M0 + 0x8FC2: "gpio",
    M0 + 0x1C56C: "bus_setup", M0 + 0x1C97C: "transfer", M0 + 0x1C794: "bus_end",
    **{M0 + off: "cleanup" for off in (0x1B010, 0x1A41C, 0x973A, 0x9690, 0x218C6, 0x21570)},
}


def exercise(slot, *, probe=None, usb=True, registered=True, stream=True, init=True, fail=False, observe=None, execute_gpio=False, read_bus=None):
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    cpu.mem_map(0x03000000, 0x90000)
    for index in (0, 33):
        load, base, size, data, ram, length, *_ = module(slot, index)
        for source, dest, count in [(load, base, size), (data, ram, length)]:
            start = file_offset(slot, source)
            cpu.mem_write(dest, slot[start:start + count])
    if probe is not None:
        install(cpu, probe, 4)
    # A single registered overlay. +9a88 clears a backlink through a null
    # successor. Model a writable low word only for that store.
    cpu.mem_map(0, 4096)
    cpu.mem_write(HEAD, pack("<I", RECORD if registered else 0))
    cpu.mem_write(RECORD, bytes(8))
    cpu.mem_write(STREAM, pack("<H", stream))
    cpu.mem_write(INIT, bytes([init]))
    cpu.mem_write(ERRORS, bytes(1))
    cpu.reg_write(UC_ARM_REG_SP, STACK)
    cpu.reg_write(UC_ARM_REG_R8, 0)
    end = M0 + 0x19B2E if usb else M0 + 0x26000
    cpu.reg_write(UC_ARM_REG_LR, end | 1)
    events = []

    if observe:
        observe(cpu)

    def hook(uc, pc, size, data):
        if pc == M33 + 0x2F80:
            events.append(["callback", uc.mem_read(INIT, 1)[0]])
        if pc == M0 + 0x15518:
            events.append(["request", uc.reg_read(UC_ARM_REG_R0), uc.reg_read(UC_ARM_REG_R1)])
        if read_bus and read_bus(uc, pc):
            return
        if pc not in STUBS:
            return
        name = STUBS[pc]
        a, b, c = (uc.reg_read(reg) for reg in (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2))
        result = 0
        if name == "transfer":
            if uc.reg_read(UC_ARM_REG_R3) != 5:
                raise ValueError("unexpected transfer length")
            if uc.mem_read(uc.reg_read(UC_ARM_REG_SP), 4) != pack("<I", 3):
                raise ValueError("driver stack argument changed")
            result = int(fail)
            # Synthetic event ordinal, never a measured time.
            uc.mem_write(TICK, pack("<I", len(events)))
            events.append([name, uc.mem_read(c, 5).hex(), result])
        elif name == "gpio":
            events.append([name, a, b, c])
            if execute_gpio:
                return
        elif name == "dispatch":
            events.append([name, a, b])
        uc.reg_write(UC_ARM_REG_R0, result)
        uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))

    cpu.hook_add(UC_HOOK_CODE, hook)
    cpu.emu_start((M0 + 0x19AE6 if usb else M33 + 0x2F80) | 1, end, count=4000)
    if cpu.reg_read(UC_ARM_REG_PC) != end or cpu.reg_read(UC_ARM_REG_SP) != STACK:
        raise ValueError("teardown failed to return cleanly")
    snapshot = None
    if probe is not None:
        snapshot = snapshot_events(cpu, 4)
    return events, cpu.mem_read(ERRORS, 1)[0], snapshot


def check(slot):
    probe = probe_code()
    writes = [(0xF0010, 0), (0x20000, 0x10), (0xF0000, 0xFF), (0x20000, 0x40)]
    for name, options in [
        ("usb", {}), ("usb-fail", dict(fail=True)), ("usb-idle", dict(stream=False)),
        ("usb-empty", dict(registered=False)), ("callback-held", dict(usb=False)),
        ("callback-clear", dict(usb=False, init=False)),
    ]:
        events, errors, snapshot = exercise(slot, probe=probe, **options)
        if (events, errors, None) != exercise(slot, **options):
            raise ValueError(f"{name}: probe changed observed behavior")
        expected = []
        if name != "usb-empty":
            expected.append(["callback", int(name == "callback-held")])
        active = name not in ("usb-empty", "usb-idle")
        power = active and name != "callback-held"
        if power:
            for i, (reg, value) in enumerate(writes):
                expected.append(["request", reg, value])
                if i < 2 or name != "usb-fail":
                    expected.append(["transfer", f"{reg:06x}01{value:02x}", int(name == "usb-fail")])
        if active:
            expected.append(["dispatch", 0xF1, 1])
        if power:
            expected.append(["gpio", 2, 2, 0])
        if name.startswith("usb"):
            expected.extend([["gpio", 1, 4, 0], ["gpio", 2, 2, 0]])
        if expected != events or errors != (2 if name == "usb-fail" else 0):
            raise ValueError(f"{name}: unexpected trace {events}, errors={errors}")
        records = []
        for i, event in enumerate(expected):
            if event[0] == "transfer":
                payload = event[1]
                records.append(dict(tick=i, event=0x155BC,
                                    arg0=int(payload[:6] + payload[-2:], 16), arg1=event[2]))
        if snapshot["dropped"] or records != snapshot["events"]:
            raise ValueError(f"{name}: recorder mismatch {snapshot}")
        print(json.dumps(dict(scenario=name, simulated=True, events=events, errors=errors,
                              tick_unit="event_index", recorder=snapshot)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("slot", type=Path)
    check(read_slot(parser.parse_args().slot))
