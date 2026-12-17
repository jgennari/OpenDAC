"""Check early GPIO state and replay an on-disk candidate with a known factory loader."""
import argparse
from hashlib import sha256
from pathlib import Path
import struct
import sys

from unicorn import UC_ARCH_ARM, UC_HOOK_MEM_WRITE, UC_MODE_MCLASS, UC_MODE_THUMB, Uc
from unicorn.arm_const import UC_ARM_REG_PC, UC_CPU_ARM_CORTEX_M3

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "image"))
import loader_check
import nano
from nano import require

PACKAGES = {
    "a121dff253444d216dcedc5edcf25241be2ffdf97dbfbb1d1ae92e7a84b5ef11": "1.4",
    "4677acb6954d7263264161649c4f4ad8dd6d2d530d36ef42bb935c857340f58c": "1.5",
}


def reference(image):
    label = PACKAGES.get(sha256(image).hexdigest())
    require(label, "unrecognized factory package")
    # Fixed BOOT entry in these two packages only. Rockchip restarts the
    # scrambling sequence for each sector. See docs/hello.md for format sources.
    key = bytes.fromhex("7c4e0304550509072d2c7b38170d1711")
    box = list(range(256))
    j = 0
    for i in range(256):
        j = (j + box[i] + key[i % 16]) % 256
        box[i], box[j] = box[j], box[i]
    mask = bytearray()
    j = 0
    for n in range(512):
        i = (n + 1) % 256
        j = (j + box[i]) % 256
        box[i], box[j] = box[j], box[i]
        mask.append(box[(box[i] + box[j]) % 256])
    raw = bytes(v ^ mask[k % 512] for k, v in enumerate(image[0x3cf7:0x3cf7 + 18432]))
    require(sha256(raw).hexdigest() == loader_check.RAW_HASH, "unexpected stage 2")
    print(f"Factory reference {label}, verified NandBoot2")
    return raw


def early_gpio(raw, seed):
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    cpu.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M3)
    for addr in (0x0304A000, 0x50010000, 0x50030000):
        cpu.mem_map(addr, 4096)
    cpu.mem_write(0x0304A000, raw[0x114:0x1114])
    cpu.mem_write(0x50030000, struct.pack("<II", seed, seed))
    writes = []
    cpu.hook_add(UC_HOOK_MEM_WRITE, lambda uc, kind, addr, size, value, data:
                 writes.append((addr, size, value)))
    cpu.emu_start(0x0304A8CF, 0x0304A8EA, count=16)
    require(cpu.reg_read(UC_ARM_REG_PC) == 0x0304A8EA and writes == [
        (0x50010040, 4, 0x30000000),
        (0x50030004, 4, seed | 64),
        (0x50030000, 4, seed | 64),
    ], "unexpected early GPIO writes")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("slot", type=Path)
    parser.add_argument("elf", type=Path)
    parser.add_argument("--profile", choices=nano.PROFILES, default="hello")
    args = parser.parse_args()
    raw = reference(nano.read(args.package, 23102747))
    for seed in (0, 0xffffffbf):
        early_gpio(raw, seed)
    print("Loader entry sets GPIO2.6 high and preserves .4 and .15 in both initial states")
    slot = nano.read(args.slot, nano.SLOT)
    rx = nano.verify(slot, nano.read(args.elf, 32 << 20), args.profile)
    vtor = loader_check.replay(raw, slot, rx, nano.vectors(rx, args.profile))
    require(vtor == nano.BASE, "wrong candidate vector table")


if __name__ == "__main__":
    main()
