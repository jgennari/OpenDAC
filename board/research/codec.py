"""Extract CS43131 call arguments from verified Nano 1.6.0 code, offline."""

import argparse
import hashlib
from pathlib import Path
import stat

import capstone as cs
from capstone import arm

import board_map

BASE = 0x03050000
OFFSET = 0xF8C
LENGTH = 0x266E4
DIGEST = "8a134e0975efbf21759a0dfbf6e6d44fbb4cb6d5f1aad4729adc73ee354ee63e"


def read_code(path):
    # The same M0 range occurs in the retail IMG and application backup.
    if not stat.S_ISREG(path.stat().st_mode):
        raise ValueError("expected a regular file")
    with path.open("rb") as source:
        source.seek(OFFSET)
        code = source.read(LENGTH)
    if hashlib.sha256(code).hexdigest() != DIGEST:
        raise ValueError("expected Nano 1.6.0 M0 code")
    return code


def blocks(filter_index, gain):
    # Select straight-line spans by inspection. Exclude branches and literal pools.
    yield 0x416E, 0x419C
    yield 0x3E8A, 0x3F34
    start = (0x3F3C, 0x3F4E, 0x3F60, 0x3F72, 0x3F84)[filter_index]
    yield start, start + 10
    yield 0x3F8E, 0x3FBE
    yield (0x3FC6, 0x3FD0) if gain else (0x4158, 0x4160)
    yield 0x3FD0, 0x40BA
    yield 0x41A0, 0x41C2


def trace(code, spans, balance):
    """Fold local constants at direct calls. Leave power readbacks symbolic."""
    decoder = cs.Cs(cs.CS_ARCH_ARM, cs.CS_MODE_THUMB | cs.CS_MODE_MCLASS)
    decoder.detail = True
    values = {}
    power = None
    for start, end in spans:
        cursor = start
        for ins in decoder.disasm(code[start:end], BASE + start):
            off = ins.address - BASE
            cursor = off + ins.size
            op = ins.mnemonic
            args = ins.operands
            if op in ("mov", "movs", "mov.w"):
                if args[1].type == arm.ARM_OP_IMM:
                    values[args[0].reg] = args[1].imm
                elif args[1].reg != arm.ARM_REG_SP:
                    values[args[0].reg] = values[args[1].reg]
            elif op == "ldr" and args[1].mem.base == arm.ARM_REG_PC:
                pos = ((off + 4) & ~3) + args[1].mem.disp
                values[args[0].reg] = board_map.word(code, pos)
            elif op == "add.w":
                values[args[0].reg] = values[args[1].reg] + args[2].imm
            elif op == "lsls":
                values[args[0].reg] = values[args[1].reg] << args[2].imm
            elif op == "bic":
                power = f"read@{power:04x} & {0xff ^ args[2].imm:02x}"
            elif op == "ldrb.w" and args[0].reg == arm.ARM_REG_R1:
                values[arm.ARM_REG_R1] = power
            elif op in ("add", "strb.w", "ldrb.w", "pop.w"):
                # Stack pointer arguments, read/modify/write scratch, epilogue.
                continue
            elif op in ("bl", "b.w", "b"):
                target = args[0].imm - BASE
                reg = values[arm.ARM_REG_R0]
                if target == 0x15518:
                    data = values[arm.ARM_REG_R1]
                    if reg in (0x90001, 0x90002) and data != 255:
                        delta = balance - 12 if reg == 0x90001 else 12 - balance
                        data = (data + max(0, delta)) & 255
                    value = f"{data:02x}" if isinstance(data, int) else data
                    yield f"{off:05x} W {reg:06x} 01 {value}"
                elif target == 0x155D6:
                    yield f"{off:05x} R {reg:06x} 01 -> 1 byte"
                    if reg == 0x20000:
                        power = off
                elif target in (0x19214, 0x19238):
                    yield f"{off:05x} wait +{target:x}({reg})"
                elif target in (0x4DF8, 0x8F88, 0x8FC2):
                    pin, level = values[arm.ARM_REG_R1], values[arm.ARM_REG_R2]
                    yield f"{off:05x} GPIO{reg}.{pin} +{target:x}({level})"
                else:
                    raise ValueError(f"unexpected target +{target:x}")
                for scratch in (arm.ARM_REG_R0, arm.ARM_REG_R1, arm.ARM_REG_R2):
                    values.pop(scratch, None)
            else:
                raise ValueError(f"unexpected +{off:x} {op}")
        if cursor != end:
            raise ValueError(f"decode stopped at +{cursor:x}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("--filter", type=int, choices=range(5), default=0)
    parser.add_argument("--gain", type=int, choices=(0, 1), default=0,
                        help="0 for settings byte +245 zero, 1 for nonzero")
    parser.add_argument("--balance", type=int, default=12, help="raw +24d byte")
    args = parser.parse_args()
    if not 0 <= args.balance <= 255:
        parser.error("expected byte for balance")
    try:
        code = read_code(args.image)
        print("M0+4162 via +3e86, successful transfers assumed")
        print(*trace(code, blocks(args.filter, args.gain), args.balance), sep="\n")
        # M0+1564a for 48000: taken +156be -> +1570e.
        print("Separate +1564a(48000)")
        print(*trace(code, [(0x15654, 0x15664), (0x1566C, 0x1566E),
                            (0x15714, 0x1571A)], args.balance), sep="\n")
        print("Separate +15794(0)")
        print(*trace(code, [(0x15796, 0x15798), (0x1579A, 0x1579E),
                            (0x157FA, 0x1580C)], args.balance), sep="\n")
        print("Separate +3e5e (conditional call at M33+2f9a)")
        print(*trace(code, [(0x3E60, 0x3E86)], args.balance), sep="\n")
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
