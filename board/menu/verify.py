# /// script
# requires-python = ">=3.11"
# dependencies = ["pyelftools==0.32", "unicorn==2.1.4"]
# ///
"""Drive the linked Cortex-M3 menu with synthetic inputs and decode the OLED bus.

SysTick advances on reads, so this checks input logic, not hardware latency.
"""

import argparse
from pathlib import Path
import struct
import subprocess
import sys

from elftools.common.exceptions import ELFError
from elftools.elf.elffile import ELFFile
from unicorn import (
    UC_ARCH_ARM, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE, UC_MEM_READ,
    UC_MODE_MCLASS, UC_MODE_THUMB, UC_PROT_EXEC, UC_PROT_READ, UC_PROT_WRITE,
    Uc, UcError,
)
from unicorn.arm_const import (
    UC_ARM_REG_PC, UC_ARM_REG_PRIMASK, UC_ARM_REG_SP, UC_CPU_ARM_CORTEX_M3,
)

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from hello.verify import (
    DATA, DIR, IMAGE, INPUT, LINES, MUX, PAGE, SCL, TOP, VTOR,
    Registers, check, expected_packets, inspect,
)

GPIO2 = 0x50030050
CTRL, LOAD, CURRENT = 0xE000E010, 0xE000E014, 0xE000E018
MASK = 0xFFFFFF
SETUP = [(CTRL, 0), (LOAD, MASK), (CURRENT, 0), (CTRL, 5)]
RELEASED, POWER, PLAY = 0x02, 0x22, 0x00
# A physical detent ends halfway through the quadrature cycle.
RIGHT = [0x8002, 0xC002]
LEFT = [0x8002, RELEASED]
EVENTS = ["right", "left", "select", "right", "back", "play"]
BOOT = 43  # 27 setup commands and four pages of four transactions each
FLUSH = 16


def references(host):
    packets = []
    frames = []
    for i in range(len(EVENTS) + 1):
        result = subprocess.check_output([host, *EVENTS[:i]], text=True)
        frame = bytes.fromhex(result)
        check(len(frame) == 512 and any(frame), f"invalid host frame {i}")
        frames.append(frame)
        # Wheel-left mounting reverses both page/column order and bits in each byte.
        mounted = bytes(int(f"{b:08b}"[::-1], 2) for b in reversed(frame))
        batch = expected_packets(mounted)
        packets.extend(batch if i == 0 else batch[-FLUSH:])
    check(frames[0] == frames[2] and len(set(frames[:5])) == 4,
          "expected distinct Home, Notes highlight and two tone editor frames")
    return packets


def inputs(panel, startup):
    # Advance only on GPIO2 reads. Wait for actual STOPs, independent of
    # instruction counts and how frequently the bus polls during transfers.
    packets = panel.packets

    rest_phase = RELEASED

    def wait_for(target):
        # Bound a missed event even if the main loop keeps reading GPIO2.
        for _ in range(2048):
            if len(packets) >= target:
                return
            yield rest_phase
        raise ValueError(f"timed out waiting for packet {target}")

    def wait_frame(redraws):
        target = BOOT + redraws * FLUSH
        yield from wait_for(target)
        check(len(packets) == target, f"missed frame {redraws}")

    def quiet(count, message):
        check(len(packets) == count and panel.bits is None, message)

    yield from [startup] * 32
    yield from wait_frame(0)
    yield from [RELEASED] * 32
    quiet(BOOT, "unexpected redraw after startup release")
    yield from RIGHT
    rest_phase = RIGHT[-1]
    yield from wait_for(BOOT + 1)
    # Reverse during the first redraw. Both complete frames must still arrive.
    yield from LEFT
    rest_phase = LEFT[-1]
    check(len(packets) < BOOT + FLUSH, "insufficient input polling during redraw")
    yield from wait_frame(2)

    def click(key, redraws, rest=RELEASED):
        # A 9.6 ms glitch must not select. Then press and debounce the release.
        yield from [key] * 24
        yield from [rest] * 32
        yield from [key] * 32
        yield from [rest] * 25
        quiet(BOOT + redraws * FLUSH, "action before debounced release")
        yield rest
        check(panel.bits is not None or len(packets) > BOOT + redraws * FLUSH,
              "no action at 10 ms release")
        yield from wait_frame(redraws + 1)

    yield from click(POWER, 2)
    yield from RIGHT
    rest_phase = RIGHT[-1]
    yield from wait_frame(4)

    # 1375 intervals of 400 us span multiple 24-bit wraps. The first sample
    # starts the hold, so Back should begin a redraw on sample 1376.
    yield from [POWER | 0xC000] * 1375
    quiet(BOOT + 4 * FLUSH, "Back before 550 ms")
    yield POWER | 0xC000
    check(panel.bits is not None or len(packets) > BOOT + 4 * FLUSH, "no Back at 550 ms")
    yield from wait_frame(5)
    yield from [RIGHT[-1]] * 64
    quiet(BOOT + 5 * FLUSH, "extra action on hold release")

    # Play requests a redraw even if the displayed pixels stay the same.
    yield from click(PLAY | 0xC000, 5, RIGHT[-1])
    yield from [RIGHT[-1]] * 64


class MenuRegisters(Registers):
    def __init__(self, nack, startup):
        super().__init__(True)
        self.nack = nack
        self.inputs = inputs(self.panel, startup)
        self.setup = 0
        self.ticks = 0
        self.done = False
        self.sampling = False

    def access(self, cpu, kind, address, size, value, data):
        if address == VTOR:
            return super().access(cpu, kind, address, size, value, data)
        if self.setup < len(SETUP) or address in (CURRENT, GPIO2):
            check(size == 4 and cpu.reg_read(UC_ARM_REG_PRIMASK) == 1 and VTOR in self.values,
                  f"invalid access at {address:#x}")
            if self.setup < len(SETUP):
                check(kind != UC_MEM_READ and (address, value) == SETUP[self.setup],
                      f"unexpected SysTick setup step {self.setup} at {address:#x}")
                self.setup += 1
                return
            check(kind == UC_MEM_READ, f"unexpected write to {address:#x}")
            if address == CURRENT:
                # Synthetic 96 MHz, one 400 us interval per timer read.
                check(not self.sampling, "missing GPIO2 sample")
                self.sampling = True
                self.ticks += 1
                value = (-38400 * self.ticks) & MASK
            else:
                check(self.sampling, "GPIO2 read without timestamp")
                self.sampling = False
                check(self.panel.bits is None or self.values[DIR] & SCL, "polled during high SCL")
                value = next(self.inputs, None)
                if value is None:
                    self.done = True
                    cpu.emu_stop()
                    return
            cpu.mem_write(address, struct.pack("<I", value))
            return
        if address == INPUT:
            self.panel.ack = self.panel.acks_read + 1 != self.nack
        super().access(cpu, kind, address, size, value, data)


def emulate(image, expected, nack=None, startup=RELEASED):
    code, reset, _, fault = image
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    cpu.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M3)
    cpu.mem_map(IMAGE, (len(code) + PAGE - 1) // PAGE * PAGE, UC_PROT_READ | UC_PROT_EXEC)
    cpu.mem_write(IMAGE, code)
    cpu.mem_map(TOP - PAGE, PAGE, UC_PROT_READ | UC_PROT_WRITE)
    for address in (DATA, MUX, GPIO2, VTOR):
        cpu.mem_map(address & -PAGE, PAGE, UC_PROT_READ | UC_PROT_WRITE)
    io = MenuRegisters(nack, startup)
    cpu.hook_add(UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, io.access,
                 begin=IMAGE + len(code), end=0xFFFFFFFF)
    cpu.reg_write(UC_ARM_REG_SP, TOP)
    try:
        cpu.emu_start(reset, fault - 1, count=40_000_000)
        if nack:
            check(cpu.reg_read(UC_ARM_REG_PC) == fault - 1 and not io.done, "fault not reached")
            cpu.emu_start(fault, 0, count=4)
            check(cpu.reg_read(UC_ARM_REG_PC) == fault + 1 and cpu.reg_read(UC_ARM_REG_SP) == TOP,
                  "fault loop or stack mismatch")
        else:
            check(io.done, "did not finish input trace")
    except (UcError, ValueError) as error:
        raise ValueError(f"PC {cpu.reg_read(UC_ARM_REG_PC):#x}, {io.ticks} ticks, "
                         f"{len(io.panel.packets)} packets: {error}") from error

    check(cpu.reg_read(UC_ARM_REG_PRIMASK) == 1, "interrupts enabled")
    check(io.values[DIR] & LINES == 0 and io.panel.bits is None, "bus not released")
    actual = io.panel.packets
    check(len(actual) == len(expected), f"expected {len(expected)} transactions, got {len(actual)}")
    for i, (packet, wanted) in enumerate(zip(actual, expected)):
        check(packet == wanted, f"transaction {i} differs from host reference")
    check(io.panel.acks_read == sum(map(len, expected)), "incorrect ACK sample count")
    if nack:
        print(f"NACK at byte {nack}: STOP, released bus, fault loop")
    else:
        print(f"ACK: {len(actual)} transactions, {io.ticks} SysTick reads, "
              f"512-byte frames match host at boot and after {', '.join(EVENTS)}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    parser.add_argument("host", type=Path, help="native menu reference executable")
    args = parser.parse_args()
    with args.elf.open("rb") as file:
        image = inspect(ELFFile(file))
    print(f"Cortex-M3 RX {len(image[0])} bytes, SP {TOP:#010x}, Reset {image[1]:#010x}")
    packets = references(args.host)
    emulate(image, packets)
    emulate(image, [b"\x78"], nack=1)
    # Both keys held at entry must be ignored. Reject a pixel byte on the
    # first wheel redraw, after three page commands.
    page = BOOT + 3
    partial = packets[:page] + [packets[page][:17]]
    emulate(image, partial, nack=sum(map(len, partial)), startup=0x20)


if __name__ == "__main__":
    try:
        main()
    except (ELFError, OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"verification failed: {error}") from error
