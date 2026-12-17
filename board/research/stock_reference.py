"""Export a normalized offline trace of the Nano 1.6.0 codec driver slice."""

from unicorn.arm_const import UC_ARM_REG_R0, UC_ARM_REG_R2

from driver_slice import BASE, ENTRY, SHUTDOWN_WRITES, STUBS, WRITE, DriverSlice
from trace_startup import DELAYS, GPIO, RECEIVE, SEND, require

FAULTS = ("none", "write", "select", "receive", "shutdown")


class _ReferenceSlice(DriverSlice):
    def __init__(self, slot, settings, fault):
        self.trace = []
        self.fault = fault
        self.injected = False
        super().__init__(slot, settings)

    def step(self, cpu, address, size, data):
        offset = address - BASE
        if offset in (SEND, RECEIVE):
            self.transfer_step(cpu, address, size, data)
            return

        super().step(cpu, address, size, data)
        if offset in GPIO:
            event = self.events[-1]
            self.trace.append(["gpio", offset, event["bank"], event["pin"], event["value"]])
        elif offset in DELAYS:
            self.trace.append(["delay", offset, self.events[-1]["argument"]])
        elif STUBS.get(address) == "cleanup":
            self.trace.append(["cleanup", offset])
        elif STUBS.get(address) == "dispatch":
            self.trace.append(self.exit_events[-1].copy())

    def transfer_step(self, cpu, address, size, data):
        require(self.operation is not None, "transfer outside codec operation")
        site, helper, register = self.operation
        if address == BASE + RECEIVE:
            kind = "receive"
        elif helper == WRITE:
            kind = "write"
        else:
            kind = "select"

        if self.exit_events is None:
            candidate = kind
        else:
            candidate = "shutdown" if kind == "write" and site == SHUTDOWN_WRITES[-1][0] else None
        failed = int(not self.injected and candidate == self.fault)

        if kind == "receive" and failed:
            pointer = cpu.reg_read(UC_ARM_REG_R2)
            previous = bytes(cpu.mem_read(pointer, 1))
        # DriverSlice's write fault path already rolls back failed writes.
        self.fail = bool(failed and kind == "write")
        try:
            super().step(cpu, address, size, data)
        finally:
            self.fail = False

        if kind == "select":
            self.trace.append([kind, register, failed])
        else:
            value = self.events[-1]["value"]
            if kind == "receive" and failed:
                # The linked service leaves the destination byte untouched.
                cpu.mem_write(pointer, previous)
                value = 0
            self.trace.append([kind, register, value, failed])
        if failed:
            cpu.reg_write(UC_ARM_REG_R0, 0xFFFFFFFF)
            self.injected = True


def reference(slot, settings, fault):
    """Return startup and active M33 shutdown operations in execution order.

    Pass verified Nano 1.6.0 slot bytes (see trace_startup.read_slot) and
    a tuple of three settings bytes (filter, gain, balance). The fault is
    "none", "write" (first startup write), "select" (first selector SEND),
    "receive" (first RECEIVE), or "shutdown" (last shutdown write).

    Each row contains an operation name followed by integers.

      ["write", register, value, failed]
      ["select", register, failed]
      ["receive", register, value, failed]
      ["gpio", m0_service_offset, bank, pin, value]
      ["delay", m0_service_offset, argument]
      ["cleanup", m0_service_offset]
      ["dispatch", event, argument]

    The failure flag is 0 or 1. A failed RECEIVE writes no byte and uses
    zero as its trace value. A failed selector still allows RECEIVE.
    Rows cover dispatched transfers. Each fault targets one transfer, so
    these cases stay below the stock write suppression threshold.
    Status bytes are synthetic zeros and other read values use simulated
    register readback. Delay arguments are raw service inputs.
    """
    require(fault in FAULTS, f"unknown stock reference fault {fault!r}")
    require(isinstance(settings, tuple) and len(settings) == 3
            and all(type(value) is int and 0 <= value <= 255 for value in settings),
            "expected (filter, gain, balance) settings bytes")
    driver = _ReferenceSlice(slot, settings, fault)
    if fault in ("none", "shutdown"):
        driver.startup()
    else:
        driver.execute(BASE + ENTRY)
    driver.shutdown()
    require(driver.injected == (fault != "none"), f"stock reference fault {fault!r} was not injected")
    return driver.trace
