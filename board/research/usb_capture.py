"""Build an offline stock 1.6.0 bench candidate with a nine-character USB trace."""

from hashlib import sha256
from pathlib import Path
import subprocess
import sys
import tempfile

from elftools.elf.elffile import ELFFile
from unicorn import UC_HOOK_MEM_WRITE

from trace_startup import BASE, Replay, read_slot, require

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "board/image"))
import loader_check
import nano

PRODUCT = BASE + 0x22F28
STRINGS = [(0x22DF8, 0x22E4C), (0x22EC8, 0x22F14), (0x22F24, 0x22F68)]
PADS = (0x40170050, 0x50030050)


def build(slot, source, strings, sites, size, *, defines=(), overlays=()):
    with tempfile.TemporaryDirectory() as work:
        obj = Path(work) / "usb_capture.o"
        subprocess.run(["clang", "--target=arm-none-eabi", "-mcpu=cortex-m3", "-mthumb",
                        *defines, "-c", source, "-o", obj], check=True)
        with obj.open("rb") as stream:
            elf = ELFFile(stream)
            require(not any(x["sh_type"] in ("SHT_REL", "SHT_RELA") for x in elf.iter_sections()),
                    "unexpected relocation")
            code = elf.get_section_by_name(".text").data()
    require(len(code) == size, "shim length")
    unused = bytearray(code)
    for site in [*sites, *(pos for _, pos in overlays)]:
        unused[site:site + 4] = bytes(4)
    for start, end in strings:
        unused[start + 4:end] = bytes(end - start - 4)
    require(not any(unused), f"shim bounds {[hex(i) for i,v in enumerate(unused) if v][:6]}")
    out = bytearray(slot)
    for start, end in strings:
        raw = slot[0xF8C + start:0xF8C + end]
        require(all(c in range(32, 127) or c in (0, 10, 13) for c in raw), "string shape")
        # Terminate the original diagnostic before any substituted bytes.
        out[0xF8C + start:0xF8C + end] = bytes(4) + code[start + 4:end]
    for site in sites:
        out[0xF8C + site:0xF90 + site] = code[site:site + 4]
    for offset, site in overlays:
        out[offset:offset + 4] = code[site:site + 4]
    # M10+1120 and +112e both load this product string pointer.
    require(slot[0x549DC:0x549E0] == (0x0300E6FC).to_bytes(4, "little"), "USB pointer")
    out[0x549DC:0x549E0] = PRODUCT.to_bytes(4, "little")
    return bytes(out)


def candidate(slot):
    return build(slot, Path(__file__).with_suffix(".S"), STRINGS, (0x4174, 0x419C), 0x22F68)


class Capture(Replay):
    def __init__(self, slot, pre, post, hz, error):
        super().__init__(slot, 0, 0, 12)
        self.post, self.error = post, error
        for addr in PADS:
            self.cpu.mem_map(addr & ~4095, 4096)
        self.pads(pre)
        self.cpu.mem_write(0x03007CD8, hz.to_bytes(4, "little"))
        self.cpu.hook_add(UC_HOOK_MEM_WRITE, self.bounds, begin=BASE, end=BASE + 0x266E3)

    def bounds(self, cpu, access, address, size, value, data):
        require(size == 1 and address - PRODUCT in range(6, 20, 2), "unexpected text write")

    def pads(self, bits):
        for i, addr in enumerate(PADS):
            bit = 4 if i == 0 else 2
            self.cpu.mem_write(addr, (0xFFFFFFFF ^ ((1 - ((bits >> i) & 1)) << bit)).to_bytes(4, "little"))

    def step(self, cpu, address, size, data):
        off = address - BASE
        if any(start <= off < end for start, end in STRINGS):
            return
        if off == 0x419C:
            self.pads(self.post)
        super().step(cpu, address, size, data)
        if off == 0x1C97C and self.error and len(self.events) == 2:
            from unicorn.arm_const import UC_ARM_REG_R0
            cpu.reg_write(UC_ARM_REG_R0, 1)

    def product(self):
        raw = self.cpu.mem_read(PRODUCT, 20)
        require(raw[:2] == bytes([20, 3]), "invalid descriptor")
        return raw[2:].decode("utf-16le")


def check_usb(out):
    from unicorn import Uc, UC_ARCH_ARM, UC_MODE_MCLASS, UC_MODE_THUMB
    from unicorn.arm_const import (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2,
                                  UC_ARM_REG_R4, UC_ARM_REG_R7, UC_ARM_REG_PC)
    m10 = 0x030793E8
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    cpu.mem_map(0x03000000, 0x90000)
    cpu.mem_write(BASE, out[0xF8C:0xF8C + 0x266E4])
    cpu.mem_write(m10, out[0x537E4:0x54A48])
    for length in (0, 2, 9, 20, 255):
        cpu.reg_write(UC_ARM_REG_R0, 2)
        cpu.reg_write(UC_ARM_REG_R4, length)
        cpu.reg_write(UC_ARM_REG_R7, 0x03012000)
        cpu.emu_start((m10 + 0x10DE) | 1, BASE + 0x7A36, count=32)
        require([cpu.reg_read(r) for r in (UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2)]
                == [BASE + 0x7A36, 0x03012000, PRODUCT, min(length, 20)], "USB copy bounds")


def check(stock, out):
    check_usb(out)
    baseline = Replay(stock, 0, 0, 12).run()
    for pre in range(4):
        for post in range(4):
            for error in (0, 1):
                mhz = (24, 48, 96, 144)[pre]
                model = Capture(out, pre, post, mhz * 1000000, error)
                require(model.product() == "ET-------", "initial product")
                require(model.run() == baseline, "startup sequence changed")
                require(model.product() == f"ET{error}{pre}{post}{error}{mhz:03}",
                        f"bad product {model.product()}")
    rx, _ = nano.layout(out, 91)
    loaders = list((ROOT / "target/ref").glob("NANO_*.raw"))
    require(bool(loaders), "missing pinned loader")
    for path in loaders:
        require(loader_check.replay(path.read_bytes(), out, rx, 0x3058941) == nano.SP, "loader mismatch")


if __name__ == "__main__":
    stock = read_slot(Path(sys.argv[1]))
    out = candidate(stock)
    check(stock, out)
    digest = sha256(out).hexdigest()
    path = ROOT / "target" / f"usb-capture-{digest[:16]}.candidate"
    path.write_bytes(out)
    print(path, digest)
