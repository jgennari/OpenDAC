"""Verify an isolated Nano 1.6.0 codec startup and shutdown slice in Unicorn."""

import argparse
import json
from pathlib import Path

from unicorn import (
    UC_ARCH_ARM, UC_HOOK_CODE, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE, UC_MEM_WRITE,
    UC_MODE_MCLASS, UC_MODE_THUMB, UC_PROT_EXEC, UC_PROT_READ, UC_PROT_WRITE, Uc, UcError,
)
from unicorn.arm_const import (
    UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2,
    UC_ARM_REG_R3, UC_ARM_REG_SP, UC_CPU_ARM_CORTEX_M3,
)

from board_map import file_offset, module
from trace_startup import (
    BASE, CLOSE, DELAYS, ENTRY, GPIO, INIT, LOG, OPEN, READ, RECEIVE, SEND,
    SETTINGS, SLOT_SHA256, WRITE, Replay, read_slot, require, verify,
)

M33 = 0x03080440
CALLBACK = M33 + 0x2F80
DRIVER_STATE = 0x0300426D
ERRORS = DRIVER_STATE + 1
OVERLAY_INIT = 0x0300D0CC
STREAM = 0x0300D85C
OVERLAY_WORD = 0x0300D474
OVERLAY_STATE = 0x0300D7F0
STACK, RETURN = 0x03040000, 0x0304FF00
PAGE = 0x1000

# Half-open module-relative ranges. Literal pools have their own access rules.
STOCK = (
    (0, 0x3E5E, 0x40C0, "code", "teardown and main startup"),
    (0, 0x40E8, 0x4158, "literal", "teardown and startup literals"),
    (0, 0x4158, 0x41C2, "code", "zero-gain branch and startup wrapper"),
    (0, 0x41CC, 0x41D0, "literal", "startup wrapper literal"),
    (0, 0x15518, 0x1563C, "code", "codec write and read"),
    (0, 0x15810, 0x1581C, "literal", "transport wrapper literals"),
    (33, 0x2F80, 0x301A, "code", "shutdown callback"),
    (33, 0x301C, 0x302C, "literal", "shutdown callback literals"),
)
RAM = (
    (DRIVER_STATE, DRIVER_STATE + 3, "driver state"),
    (SETTINGS + 0x244, SETTINGS + 0x246, "filter and gain"),
    (SETTINGS + 0x24D, SETTINGS + 0x24E, "balance"),
    (OVERLAY_INIT, OVERLAY_INIT + 1, "overlay init guard"),
    (STREAM, STREAM + 2, "stream guard"),
    (OVERLAY_WORD, OVERLAY_WORD + 4, "overlay word cleared on entry"),
    (OVERLAY_STATE, OVERLAY_STATE + 2, "overlay state"),
    (STACK - 0x50, STACK, "stack"),
)
STUBS = {
    **{BASE + off: f"gpio_{name}" for off, name in GPIO.items()},
    **{BASE + off: "delay" for off in DELAYS},
    BASE + OPEN: "i2c_open", BASE + SEND: "i2c_send", BASE + RECEIVE: "i2c_receive",
    BASE + CLOSE: "i2c_close", BASE + LOG: "log", M33 + 0x20B4: "dispatch",
    **{BASE + off: "cleanup" for off in (0x19952, 0x1B010, 0x1A41C, 0x973A,
                                        0x9690, 0x218C6, 0x21570)},
}
SHUTDOWN_WRITES = (
    (0x3E64, 0xF0010, 0), (0x3E6C, 0x20000, 0x10),
    (0x3E76, 0xF0000, 0xFF), (0x3E82, 0x20000, 0x40),
)
SETTINGS_CASES = ((0, 0, 12), (1, 1, 0), (2, 0, 255), (3, 255, 11), (4, 1, 13), (255, 0, 12))


def stock_ranges(slot):
    rows = []
    for index, start, end, kind, purpose in STOCK:
        load, base, size, *_ = module(slot, index)
        require(base == {0: BASE, 33: M33}[index] and end <= size,
                f"unexpected layout for M{index}")
        source = file_offset(slot, load) + start
        rows.append(dict(module=index, start=base + start, end=base + end,
                         slot_start=source, slot_end=source + end - start,
                         kind=kind, purpose=purpose))
    return rows


def contains(ranges, address, size):
    return any(start <= address and address + size <= end for start, end in ranges)


class DriverSlice(Replay):
    """Reuse the startup transcript and I²C model with independent memory loading."""

    def __init__(self, slot, settings=(0, 0, 12)):
        # Deliberately independent of Replay.__init__, which loads all of M0.
        self.cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
        self.cpu.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M3)
        self.ranges = stock_ranges(slot)
        self.code = [(r["start"], r["end"]) for r in self.ranges if r["kind"] == "code"]
        self.literals = [(r["start"], r["end"]) for r in self.ranges if r["kind"] == "literal"]
        self.ram = [(start, end) for start, end, _ in RAM]
        self.pages = {}
        for r in self.ranges:
            self.map_range(r["start"], r["end"], UC_PROT_READ | UC_PROT_EXEC)
            self.cpu.mem_write(r["start"], slot[r["slot_start"]:r["slot_end"]])
        for address in STUBS:
            self.map_range(address, address + 2, UC_PROT_READ | UC_PROT_EXEC)
            self.cpu.mem_write(address, b"\x70\x47")  # Synthetic Thumb bx lr.
        for start, end in self.ram:
            self.map_range(start, end, UC_PROT_READ | UC_PROT_WRITE)

        self.settings = settings
        self.cpu.mem_write(SETTINGS + 0x244, bytes(settings[:2]))
        self.cpu.mem_write(SETTINGS + 0x24D, bytes(settings[2:]))
        self.cpu.mem_write(DRIVER_STATE, b"\xa5" * 3)
        self.status = {0xF0000: 0, 0xF0001: 0}
        self.registers = {}
        self.events = []
        self.requests = []
        self.services = []
        self.exit_events = None
        self.previous = None
        self.operation = self.selector = None
        self.bus_open = self.transferred = False
        self.fail = False
        self.cpu.hook_add(UC_HOOK_CODE, self.step)
        self.cpu.hook_add(UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, self.check_memory)

    def map_range(self, start, end, permissions):
        for page in range(start & ~(PAGE - 1), end, PAGE):
            if page not in self.pages:
                self.cpu.mem_map(page, PAGE, permissions)
                self.pages[page] = permissions
            require(self.pages[page] == permissions, f"conflicting permissions at {page:#x}")

    def check_memory(self, cpu, access, address, size, value, _):
        ranges = self.ram if access == UC_MEM_WRITE else self.ram + self.literals
        require(contains(ranges, address, size), f"unexpected data access at {address:#010x} +{size}")

    def step(self, cpu, address, size, _):
        offset = address - BASE
        caller, self.previous = self.previous, offset
        if address not in STUBS:
            require(contains(self.code, address, size), f"unexpected execution at {address:#010x}")
            if address == CALLBACK:
                self.exit_events.append(["callback", self.cpu.mem_read(OVERLAY_INIT, 1)[0]])
            if offset in (ENTRY, INIT):
                self.event("enter", caller, offset)
            if offset in (WRITE, READ):
                require(self.operation is None, "nested codec operation")
                register, value = (cpu.reg_read(reg) for reg in (UC_ARM_REG_R0, UC_ARM_REG_R1))
                self.requests.append((caller, register, value if offset == WRITE else None))
                if self.exit_events is not None and offset == WRITE:
                    self.exit_events.append(["request", register, value])
                # A suppressed request has no open/send/close transaction.
                if self.cpu.mem_read(ERRORS, 1)[0] < 2:
                    self.operation = (caller, offset, register)
            return

        args = tuple(cpu.reg_read(reg) for reg in
                     (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3))
        self.services.append((address, *args))
        if offset in GPIO:
            self.event("gpio", caller, offset, simulated=True, operation=GPIO[offset],
                       bank=args[0], pin=args[1], value=args[2])
            if self.exit_events is not None and offset == 0x8FC2:
                self.exit_events.append(["gpio", *args[:3]])
        elif offset in DELAYS:
            self.event("delay", caller, offset, simulated=True, argument=args[0])
        elif offset in (OPEN, SEND, RECEIVE, CLOSE):
            require(self.operation is not None, "I2C call outside codec helper")
            if offset in (SEND, RECEIVE):
                require(contains(self.ram, args[2], args[3]), "transfer buffer outside slice RAM")
            write = offset == SEND and self.operation[1] == WRITE
            result = int(write and self.fail)
            if write:
                register = self.operation[2]
                previous = self.registers.get(register)
                self.transfer(offset, caller, args)
                if result:
                    # The shared model records all emitted writes. Undo failed writes in readback.
                    if previous is None:
                        del self.registers[register]
                    else:
                        self.registers[register] = previous
                if self.exit_events is not None:
                    self.exit_events.append(["transfer", self.events[-1]["payload"], result])
            else:
                self.transfer(offset, caller, args)
            if offset in (SEND, RECEIVE):
                cpu.reg_write(UC_ARM_REG_R0, result)
        elif STUBS[address] in ("dispatch", "cleanup"):
            if STUBS[address] == "dispatch":
                self.exit_events.append(["dispatch", *args[:2]])
            cpu.reg_write(UC_ARM_REG_R0, 0)

    def execute(self, entry):
        self.events.clear()
        self.requests.clear()
        self.services.clear()
        self.previous = None
        self.cpu.reg_write(UC_ARM_REG_SP, STACK)
        self.cpu.reg_write(UC_ARM_REG_LR, RETURN | 1)
        self.cpu.emu_start(entry | 1, RETURN, count=10_000)
        require(self.cpu.reg_read(UC_ARM_REG_PC) == RETURN
                and self.cpu.reg_read(UC_ARM_REG_SP) == STACK
                and self.operation is None and not self.bus_open,
                f"entry {entry:#010x} did not return cleanly")

    def startup(self):
        self.execute(BASE + ENTRY)
        self.event("return", None, ENTRY)
        require(self.cpu.mem_read(DRIVER_STATE, 3) == bytes(3), "startup did not clear driver state")
        return verify(self.events, *self.settings, self.status)

    def shutdown(self, *, stream=True, init=False, fail=False):
        self.cpu.mem_write(STREAM, int(stream).to_bytes(2, "little"))
        self.cpu.mem_write(OVERLAY_INIT, bytes((init,)))
        self.cpu.mem_write(OVERLAY_WORD, b"\xa5" * 4)
        self.cpu.mem_write(OVERLAY_STATE, bytes(2))
        self.cpu.mem_write(ERRORS, bytes(1))
        self.fail = fail
        self.exit_events = []
        try:
            self.execute(CALLBACK)
            return self.exit_events, self.cpu.mem_read(ERRORS, 1)[0]
        finally:
            self.exit_events = None
            self.fail = False


def verify_shutdown(driver, *, stream=True, init=False, fail=False):
    transcript, errors = driver.shutdown(stream=stream, init=init, fail=fail)
    power = stream and not init
    expected = [["callback", int(init)]]
    if power:
        require(driver.requests == list(SHUTDOWN_WRITES), "unexpected shutdown request sites")
        require(all(event["transport_call_offset"] == 0x155BC for event in driver.events
                    if event["event"] == "i2c_write"), "unexpected shutdown transport site")
        for index, (_, register, value) in enumerate(SHUTDOWN_WRITES):
            expected.append(["request", register, value])
            if index < 2 or not fail:
                expected.append(["transfer", f"{register:06x}01{value:02x}", int(fail)])
    if stream:
        expected.append(["dispatch", 0xF1, 1])
    if power:
        expected.append(["gpio", 2, 2, 0])
    require(transcript == expected and errors == (2 if power and fail else 0),
            f"unexpected shutdown transcript {transcript}, errors={errors}")
    require(driver.cpu.mem_read(OVERLAY_WORD, 4) == bytes(4)
            and driver.cpu.mem_read(OVERLAY_STATE, 2)[0] == (4 if stream else 0),
            "unexpected shutdown RAM state")
    gpio = [(e["operation"], e["bank"], e["pin"], e["value"]) for e in driver.events
            if e["event"] == "gpio"]
    require(gpio == ([("mux", 2, 2, 0), ("direction", 2, 2, 1), ("latch", 2, 2, 0)]
                     if power else []), "unexpected shutdown GPIO sequence")
    cleanup = [address - BASE for address, *_ in driver.services if STUBS[address] == "cleanup"]
    expected_cleanup = [0x19952] if stream else []
    if stream:
        expected_cleanup.extend([0x1B010, 0x1A41C, 0x973A, 0x9690, 0x218C6,
                                 0x1A41C, 0x973A, 0x9690, 0x218C6, 0x21570])
    require(cleanup == expected_cleanup, "unexpected shutdown cleanup sequence")
    return dict(events=transcript, errors=errors, gpio=gpio, cleanup_offsets=cleanup)


def check(slot):
    driver = DriverSlice(slot)
    startup = driver.startup()
    shutdown = {"active": verify_shutdown(driver)}
    for name, options in (("held", dict(init=True)), ("idle", dict(stream=False)),
                          ("failed_transfers", dict(fail=True))):
        shutdown[name] = verify_shutdown(DriverSlice(slot), **options)
    for settings in SETTINGS_CASES[1:]:
        case = DriverSlice(slot, settings)
        case.status.update({0xF0000: 0xA5, 0xF0001: 0x5A})
        case.startup()
    return dict(
        result="passed", hardware_measured=False, slot_sha256=SLOT_SHA256,
        stock_bytes=sum(r["end"] - r["start"] for r in driver.ranges),
        stock_ranges=driver.ranges, mapped_pages=sorted(driver.pages),
        synthetic_ram=[dict(start=start, end=end, purpose=purpose) for start, end, purpose in RAM],
        mocked_services=[dict(address=address, service=name) for address, name in sorted(STUBS.items())],
        startup=dict(cases=len(SETTINGS_CASES), default_counts=startup),
        shutdown=shutdown,
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("slot", type=Path, help="verified local Nano 1.6.0 slot-0.bin")
    args = parser.parse_args()
    try:
        print(json.dumps(check(read_slot(args.slot)), indent=2))
    except (OSError, ValueError, UcError) as error:
        parser.exit(1, f"driver_slice: {error}\n")


if __name__ == "__main__":
    main()
