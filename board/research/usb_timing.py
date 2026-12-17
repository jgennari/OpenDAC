"""Build stock timer and PDN_DONE variants offline. Never opens USB."""

from hashlib import sha256
from pathlib import Path
from struct import pack
import sys

from unicorn import UC_HOOK_MEM_READ
from unicorn.arm_const import UC_ARM_REG_R0, UC_ARM_REG_R2, UC_ARM_REG_R3, UC_ARM_REG_LR, UC_ARM_REG_PC
from read_timing import decode
from trace_exit import exercise
from trace_startup import BASE, Replay, read_slot, require
from usb_capture import ROOT, build, STRINGS, PRODUCT, check_usb, nano, loader_check

TIMER = 0xE0001000
AREAS = [(0x1644, 0x1668), (0x166C, 0x1698), (0x169C, 0x16D0), (0x1B50, 0x1B84)]
EXTRA = [(0x1BF0, 0x1C14), (0x20C8, 0x20EC), (0x20EC, 0x2118)]


def test(stock, out, active, fault=None):
    models, calls = [], []

    def setup(cpu):
        models.append(cpu)
        cpu.mem_map(TIMER & ~4095, 4096)
        cpu.mem_map(0xE000E000,4096)
        cpu.mem_write(0x03007CD8, pack("<I", 225000000))
        cycles = iter((0, 64000, 72000, 75000, 75050))

        def count(uc, access, addr, size, value, data):
            if addr == TIMER + 4:
                uc.mem_write(addr, pack("<I", (0xffff0000 + next(cycles) + (0x1000000 if fault == "wrap" and uc.mem_read(PRODUCT+4,2) != b"-\0" else 0)) & 0xffffffff))
                if fault == "clock" and uc.mem_read(PRODUCT+4,2) != b"-\0":
                    uc.mem_write(0x03007CD8, pack("<I", 48000000))

        cpu.hook_add(UC_HOOK_MEM_READ, count, begin=TIMER, end=TIMER+11)

    def bus(cpu, pc):
        if pc == BASE + 0x1C97C and cpu.reg_read(UC_ARM_REG_R3) == 4:
            require(cpu.mem_read(cpu.reg_read(UC_ARM_REG_R2), 4) == bytes.fromhex("0f000001"), "selector")
            calls.append("select")
        elif pc == BASE + 0x1CC28:
            value = 1 if len(calls) == 3 or fault == "stale" else 0
            cpu.mem_write(cpu.reg_read(UC_ARM_REG_R2), bytes([value]))
            calls.append("read")
        elif pc != BASE + 0x21DF8:
            return False
        cpu.reg_write(UC_ARM_REG_R0, int(len(calls) == fault))
        cpu.reg_write(UC_ARM_REG_PC, cpu.reg_read(UC_ARM_REG_LR))
        return True

    opts = dict(fail=fault == "writes")
    baseline = exercise(stock, **opts)
    require(exercise(out, observe=setup, read_bus=bus, **opts) == baseline, "stock calls changed")
    cpu = models[0]
    require(cpu.mem_read(TIMER, 4) == bytes(4) and cpu.mem_read(0xE000EDFC,4) == bytes(4), "timer left running")
    raw = bytes(cpu.mem_read(PRODUCT, 20))
    if active and fault in ("clock", "wrap"):
        status = decode(raw)
        require(status["state"] == "status_only" and status["fresh_done"], str(status))
        return
    if fault is not None and fault != "stale":
        try:
            decode(raw)
        except ValueError:
            return
        raise ValueError(f"accepted fault {fault}: {raw.hex()}")
    require(calls == ["select", "read"] * (2 if active else 0), str(calls))
    result = decode(raw)
    require(result["gpio2_cycles"] == 72000 and result["gpio1_cycles"] == 75000, str(result))
    if active:
        require(result["fresh_done"] == (fault != "stale"), str(result))
    cpu.emu_start(BASE + 0x19AE7, BASE + 0x19B2E, count=1000)
    require(raw == cpu.mem_read(PRODUCT, 20), "second list walk changed capture")


def candidate(stock, active):
    areas = AREAS + (EXTRA if active else []) + [
        (0x2880, 0x28A4), (0x28AC, 0x28D0), (0x63AC, 0x63D4), (0x6484, 0x64A8)
    ] + STRINGS + [(0x23390, 0x233B0)]
    calls = [0x3E64, 0x3E6C, 0x3E76, 0x19B0C] + ([0x15614, 0x15622] if active else [])
    out = build(stock, Path(__file__).with_suffix(".S"), areas, calls, 0x33418,
                defines=["-DACTIVE"] if active else [], overlays=[(0x77D5C + 0x2FD4, 0x33414)])
    check_usb(out)
    require(Replay(stock, 0, 0, 12).run() == Startup(out, 0, 0, 12).run(), "startup changed")
    for fault in [None, "clock", "wrap", "writes"] + ([1, 2, 3, 4, "stale"] if active else []):
        test(stock, out, active, fault)
    rx, _ = nano.layout(out, 91)
    loaders = list((ROOT / "target/ref").glob("NANO_*.raw"))
    require(bool(loaders), "missing loader")
    for path in loaders:
        require(loader_check.replay(path.read_bytes(), out, rx, 0x3058941) == nano.SP, "loader")
    return out


class Startup(Replay):
    def step(self, cpu, address, size, data):
        if not any(start <= address - BASE < end for start, end in EXTRA):
            super().step(cpu, address, size, data)


if __name__ == "__main__":
    # HW 1.0.0 returned zero elapsed fields even with a stable clock cache.
    try:
        decode(bytes.fromhex("14035400e1402d002d0000400040004000400040"))
    except ValueError:
        pass
    else:
        raise ValueError("accepted stopped hardware counter")
    observed = decode(bytes.fromhex("14035000e1481040104000400040004000400040"))
    require(observed["state"] == "status_only" and observed["clock_changed"]
            and observed["status_before"] == observed["status_after"] == "10"
            and not observed["fresh_done"] and "gpio2_us" not in observed, str(observed))
    stock = read_slot(Path(sys.argv[1]))
    for active in (False, True):
        out = candidate(stock, active)
        digest = sha256(out).hexdigest()
        path = ROOT / "target" / f"usb-{'pdn' if active else 'timing'}-{digest[:16]}.candidate"
        path.write_bytes(out)
        print(path, digest)
