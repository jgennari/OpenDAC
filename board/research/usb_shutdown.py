"""Build and exercise the first-drop probe against a verified local 1.6.0 backup."""

from hashlib import sha256
from pathlib import Path
from struct import pack
import sys

from unicorn import UC_HOOK_MEM_WRITE
from unicorn.arm_const import UC_ARM_REG_LR, UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_SP, UC_ARM_REG_PC

from read_shutdown import decode
from trace_exit import exercise
from trace_startup import BASE, Replay, read_slot, require
from usb_capture import ROOT, build, STRINGS, PRODUCT, PADS, check_usb, nano, loader_check

AREAS = STRINGS + [(0x23390, 0x233AC), (0x233B0, 0x233CC), (0x23754, 0x23770)]
CALLS = (0x3E64, 0x419C, 0x8FDE, 0x19AEE)
DR = [pad - 0x50 for pad in PADS]


def configure(cpu):
    for addr, bit in zip(DR, (16, 4)):
        cpu.mem_map(addr, 4096)
        cpu.mem_write(addr, pack("<I", bit))
        cpu.mem_write(addr + 0x50, pack("<I", bit))

    def mirror(uc, access, addr, size, value, data):
        if addr in DR:
            uc.mem_write(addr + 0x50, pack("<I", value))
        elif BASE <= addr < BASE + 0x266E4:
            require(PRODUCT + 4 <= addr and addr + size <= PRODUCT + 20, "unexpected text store")
    cpu.hook_add(UC_HOOK_MEM_WRITE, mirror)


def sample(cpu):
    return decode(bytes(cpu.mem_read(PRODUCT, 20)))


class Startup(Replay):
    def run(self):
        self.running = True
        try:
            return super().run()
        finally:
            self.running = False

    running = False

    def step(self, cpu, address, size, data):
        if not self.running:
            return
        if not any(start <= address - BASE < end for start, end in AREAS):
            super().step(cpu, address, size, data)


def gpio(cpu, bank, bit, high, caller):
    for reg, v in [(UC_ARM_REG_R0, bank), (UC_ARM_REG_R1, bit), (UC_ARM_REG_R2, high),
                   (UC_ARM_REG_LR, caller + 5)]:
        cpu.reg_write(reg, v)
    sp = cpu.reg_read(UC_ARM_REG_SP)
    cpu.emu_start(BASE + 0x8FC3, caller + 4, count=160)
    require(cpu.reg_read(UC_ARM_REG_PC) == caller + 4 and cpu.reg_read(UC_ARM_REG_SP) == sp, "return")
    latch = int.from_bytes(cpu.mem_read(DR[bank-1], 4), "little")
    require((latch >> bit) & 1 == high, "GPIO write")


def check(stock, out):
    check_usb(out)
    model = Startup(out, 0, 0, 12)
    cpu = model.cpu
    configure(cpu)
    cpu.reg_write(UC_ARM_REG_SP, 0x03040000)
    gpio(cpu, 1, 4, 0, 0x30554E4)
    require(not sample(cpu)["armed"], "premature capture")
    gpio(cpu, 1, 4, 1, 0x3054198)
    require(model.run() == Replay(stock, 0, 0, 12).run(), "startup changed")
    armed = bytes(cpu.mem_read(PRODUCT, 20))
    require(sample(cpu)["armed"] and not sample(cpu)["edges"], "arming")
    for bank, bit in [(1, 2), (2, 4)]:
        for high in [1, 0]:
            gpio(cpu, bank, bit, high, BASE)
    require(not sample(cpu)["edges"], "other pins")
    gpio(cpu, 2, 2, 0, 0x30798E8)
    first = sample(cpu)
    require(first["edges"][0]["candidate"] == "M22+500", "overlay")
    gpio(cpu, 2, 2, 1, BASE)
    gpio(cpu, 2, 2, 0, 0x306411C)
    require(sample(cpu) == first, "lost first drop")
    for active in (True, False):
        for fail in (True, False):
            models = []

            def observe(uc):
                configure(uc)
                uc.mem_write(PRODUCT, armed)
                models.append(uc)

            opts = dict(stream=active, fail=fail)
            require(exercise(stock, **opts) == exercise(out, observe=observe, execute_gpio=True, **opts),
                    "USB teardown changed")
            uc = models[0]
            result = sample(uc)
            expected = ["M33+2fd4", "M0+19b0c"] if active else ["M0+19b0c", "M0+19b2a"]
            require([e["candidate"] for e in result["edges"]] == expected, str(result))
            require(result["walks"] == 1 and result["power_calls"] == int(active), str(result))
            for e in result["edges"]:
                require(e["usb_started"] and e["power_helper_started"] == active and
                        e["write_errors"] == 2 * (active and fail), str(e))
            uc.emu_start(BASE + 0x19AE7, BASE + 0x19B2E, count=1000)
            again = sample(uc)
            require(again == dict(result, walks=2, raw=again["raw"]), "repeated walk")
            if active and not fail:
                # HW 1.0.0, one battery player session followed by USB attachment.
                require(again["raw"] == "1403530011e3a6e118e019e00de21de002e001e0",
                        "active callback replay disagrees with hardware")
    rx, _ = nano.layout(out, 91)
    loaders = list((ROOT / "target/ref").glob("NANO_*.raw"))
    require(bool(loaders), "missing loader")
    for path in loaders:
        require(loader_check.replay(path.read_bytes(), out, rx, 0x3058941) == nano.SP, "loader")


if __name__ == "__main__":
    stock = read_slot(Path(sys.argv[1]))
    out = build(stock, Path(__file__).with_suffix(".S"), AREAS, CALLS, 0x23770)
    check(stock, out)
    digest = sha256(out).hexdigest()
    path = ROOT / "target" / f"usb-shutdown-{digest[:16]}.candidate"
    path.write_bytes(out)
    print(path, digest)
