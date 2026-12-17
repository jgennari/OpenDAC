"""Build and verify the offline Nano DAC read and USB teardown capture."""

from hashlib import sha256
from pathlib import Path
import sys

from unicorn import UC_HOOK_CODE, UC_HOOK_MEM_WRITE
from unicorn.arm_const import UC_ARM_REG_R0, UC_ARM_REG_R1

from read_dac import decode
from trace_exit import exercise
from trace_startup import BASE, Replay, read_slot, require, SEND, RECEIVE
from usb_capture import ROOT, build, STRINGS, PRODUCT, PADS, check_usb, nano, loader_check

AREAS = STRINGS + [(0x233B0, 0x233C8)]
CALLS = (0x419C, 0x15614, 0x15622, 0x19AEE, 0x19B0C, 0x19B2A)


def bounds(cpu, access, address, size, value, data):
    require((size == 2 and address - PRODUCT in range(4, 20, 2)) or
            (size == 1 and address - PRODUCT in (18, 19)), "unexpected code write")


class Model(Replay):
    def __init__(self, slot, fault):
        super().__init__(slot, 0, 0, 12)
        self.status.update({0xF0000: 0x00, 0xF0001: 0xFF})
        self.fault = fault
        self.phase = 0
        self.cpu.hook_add(UC_HOOK_MEM_WRITE, bounds, begin=BASE, end=BASE + 0x266E3)

    def step(self, cpu, address, size, data):
        off = address - BASE
        if any(start <= off < end for start, end in AREAS):
            return
        super().step(cpu, address, size, data)
        if off == RECEIVE or (off == SEND and self.selector is not None):
            if self.phase == self.fault:
                cpu.reg_write(UC_ARM_REG_R0, 0xFFFFFFFF)
            self.phase += 1


def shutdown(stock, out, registered, stream, fail):
    models = []

    def observe(cpu):
        models.append(cpu)
        for addr in PADS:
            cpu.mem_map(addr & ~4095, 4096)
        cpu.mem_write(PADS[0], bytes([16]))
        cpu.mem_write(PADS[1], bytes([4]))

        def gpio(uc, pc, size, data):
            bank = uc.reg_read(UC_ARM_REG_R0)
            bit = uc.reg_read(UC_ARM_REG_R1)
            require((bank, bit) in ((1, 4), (2, 2)), "wrong pad")
            uc.mem_write(PADS[bank - 1], bytes(4))

        cpu.hook_add(UC_HOOK_CODE, gpio, begin=BASE + 0x8FC2, end=BASE + 0x8FC2)
        cpu.hook_add(UC_HOOK_MEM_WRITE, bounds, begin=BASE, end=BASE + 0x266E3)

    opts = dict(registered=registered, stream=stream, fail=fail)
    require(exercise(stock, **opts) == exercise(out, observe=observe, **opts), "exit changed")
    pads = decode(bytes(models[0].mem_read(PRODUCT, 20)))["teardown"]
    expected = [3, 1, 0, 0] if registered and stream else [3, 3, 2, 0]
    require([p["GPIO1.4"] + 2*p["GPIO2.2"] for p in pads.values()] == expected, str(pads))


def check_capture():
    # Direct GET_DESCRIPTOR after the HW 1.0.0 battery-player run.
    capture = decode(bytes.fromhex("1403520000e0f6e010e000e010e0f6e0b6e000e0"))
    require([row["result"] for row in capture["reads"]] ==
            ["00", "F6", "10", "00", "10", "F6", "B6"], "bench readback decoding")
    require(len(capture["teardown"]) == 4 and
            all(not any(p.values()) for p in capture["teardown"].values()), "bench pads")


def check(stock, out):
    check_capture()
    check_usb(out)
    reference = Replay(stock, 0, 0, 12)
    reference.status.update({0xF0000: 0, 0xF0001: 255})
    baseline = reference.run()
    for fault in range(-1, 14):
        model = Model(out, fault)
        require(model.run() == baseline and model.phase == 14, "startup changed")
        reads = decode(bytes(model.cpu.mem_read(PRODUCT, 20)))["reads"]
        expected = ["00", "F6", "00", "FF", "00", "F6", "B6"]
        if fault >= 0:
            expected[fault // 2] = "transfer_error"
        require([r["result"] for r in reads] == expected, str(reads))
    for registered, stream in [(True, True), (True, False), (False, False)]:
        for fail in (True, False):
            shutdown(stock, out, registered, stream, fail)
    rx, _ = nano.layout(out, 91)
    loaders = list((ROOT / "target/ref").glob("NANO_*.raw"))
    require(bool(loaders), "missing loader")
    for path in loaders:
        require(loader_check.replay(path.read_bytes(), out, rx, 0x3058941) == nano.SP, "loader")


if __name__ == "__main__":
    stock = read_slot(Path(sys.argv[1]))
    out = build(stock, Path(__file__).with_suffix(".S"), AREAS, CALLS, 0x233C8)
    check(stock, out)
    digest = sha256(out).hexdigest()
    path = ROOT / "target" / f"usb-readback-{digest[:16]}.candidate"
    path.write_bytes(out)
    print(path, digest)
