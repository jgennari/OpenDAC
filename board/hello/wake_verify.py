"""Verify the Hello codec wake sequence and OLED status offline in Unicorn."""

from bisect import bisect_left
import struct
import subprocess

from unicorn import UC_HOOK_BLOCK

from ack_verify import (
    CODEC_DATA, CODEC_DIR, CODEC_INPUT, CODEC_MUX, SCL, SDA, Codec, expected_packets,
)
from verify import (
    DATA, DIR, IMAGE, INPUT, LINES, MUX, PAGE, TOP, VTOR, Registers,
    UC_ARCH_ARM, UC_CPU_ARM_CORTEX_M3, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE,
    UC_MEM_READ, UC_MODE_MCLASS, UC_MODE_THUMB, UC_PROT_EXEC, UC_PROT_READ,
    UC_PROT_WRITE, UC_ARM_REG_PC, UC_ARM_REG_PRIMASK, UC_ARM_REG_SP,
    Uc, UcError, check,
)

MUTE_DATA, MUTE_DIR, MUTE_INPUT = 0x40170000, 0x40170004, 0x40170050
MUTE_MUX, POWER_MUX, CLOCK = 0x50010020, 0x50010040, 0x401800A4
MUTE, POWER, HOLD = 1 << 4, 1 << 2, 1 << 6
GUARDS = {
    CLOCK: 1 << 5,
    MUTE_MUX: 0x300,
    POWER_MUX: 0x30,
    MUTE_DATA: MUTE,
    MUTE_DIR: MUTE,
    MUTE_INPUT: MUTE,
    CODEC_DATA: POWER,
    CODEC_DIR: POWER,
    CODEC_INPUT: POWER,
}
SEQUENCE = (
    (MUTE_DIR, MUTE, MUTE, 0),
    (CODEC_DIR, POWER, POWER, 0),
    (CODEC_DATA, POWER, POWER, 400 * 256),
    (CODEC_DATA, POWER, 0, 0),
    (CODEC_DIR, POWER, 0, 400 * 256),
    (MUTE_DIR, MUTE, 0, 0),
)
CODEC_REGS = (CODEC_DATA, CODEC_DIR, CODEC_INPUT, CODEC_MUX)
CLEANUP_REGS = (CODEC_DATA, CODEC_DIR, MUTE_DIR)
NOP = b"\x00\xbf"


class WakeRegisters(Registers):
    def __init__(self, initial, *, probe=None, ready_fault=None, arm_fault=None,
                 cleanup_fault=None, late_idle=False):
        super().__init__(True)
        self.probe_code = probe
        self.ready_fault = ready_fault
        self.arm_fault = arm_fault
        self.arm_reads = set()
        self.cleanup_fault = cleanup_fault
        self.late_idle = late_idle
        self.codec = Codec(probe, {})
        self.values.update(dict.fromkeys(GUARDS, 0))
        self.values.update({
            CODEC_DATA: HOLD, CODEC_DIR: HOLD, CODEC_MUX: 0xA0A5, CODEC_INPUT: 0xFF4B,
        })
        self.values.update(initial)
        self.hold = self.values[CODEC_DATA] & HOLD, self.values[CODEC_DIR] & HOLD
        self.phase = 0
        self.last = None
        self.reads = set()
        self.ready_reads = set()
        self.cleanup_reads = set()
        self.idle_samples = []
        self.probing = False
        self.display_started = False
        self.nops = 0
        self.phase_start = 0
        self.blocks = {}
        self.block_address = IMAGE
        self.block_nops = ()
        self.previous_nops = 0

    def block(self, cpu, address, size, _):
        # Count the fixed delay body in executed blocks without a per-NOP hook.
        key = address, size
        if key not in self.blocks:
            instructions = cpu.mem_read(address, size)
            offsets = []
            offset = 0
            while offset < size:
                first = instructions[offset:offset + 2]
                if first == NOP:
                    offsets.append(offset)
                offset += 4 if first[1] >= 0xE8 else 2
            self.blocks[key] = offsets
        self.previous_nops += len(self.block_nops)
        self.block_address = address
        self.block_nops = self.blocks[key]

    def read(self, address):
        self.reads.add(address)
        if self.phase == len(SEQUENCE):
            self.cleanup_reads.add(address)
        if self.phase == 2 and address in (MUTE_DIR, CODEC_DIR, MUTE_INPUT, CODEC_INPUT):
            check(self.nops - self.phase_start >= 400 * 256, "pin settling delay too short")
            self.arm_reads.add(address)
            if self.arm_fault == address:
                return self.values[address] ^ GUARDS[address]
        if self.phase == 3 and address in (CODEC_INPUT, MUTE_INPUT):
            check(self.nops - self.phase_start >= 4096 * 256, "wake settling delay too short")
            self.ready_reads.add(address)
        if address == MUTE_INPUT and self.phase == 3 and self.ready_fault == address:
            return self.values[address] | MUTE
        if address == CODEC_INPUT:
            if self.phase == 0:
                self.idle_samples.append(self.nops)
                if self.late_idle and len(self.idle_samples) == 2:
                    return self.values[address] & ~SDA
            if self.values[CODEC_DIR] & POWER:
                value = (self.values[address] & ~POWER) | (self.values[CODEC_DATA] & POWER)
                return value & ~POWER if self.phase == 3 and self.ready_fault == address else value
        return self.values[address]

    def write(self, address, value):
        if self.phase == 2 and self.arm_fault is not None:
            check(self.arm_fault in self.arm_reads, "pin fault was not sampled")
            self.phase = 3
        check(self.phase < len(SEQUENCE)
              and (self.probe_code is not None or self.ready_fault or self.arm_fault),
              f"unexpected wake write at {address:#x}")
        expected, mask, bits, delay = SEQUENCE[self.phase]
        check(address == expected and value == (self.values[address] & ~mask) | bits,
              f"wake write {self.phase + 1}: unexpected address or value {address:#x} <- {value:#x}")
        check(self.nops - self.phase_start >= delay, f"wake delay before write {self.phase + 1} too short")
        if self.phase == 2:
            check(self.arm_reads == {MUTE_DIR, CODEC_DIR, MUTE_INPUT, CODEC_INPUT},
                  "power raised before checking claimed pins")
        if self.phase == 0:
            check(self.reads.issuperset((*GUARDS, *CODEC_REGS)),
                  "wake started before bus and pin guards")
            check(len(self.idle_samples) >= 2 and self.idle_samples[1] - self.idle_samples[0] >= 256,
                  "wake started without a delayed bus idle recheck")
        if self.phase == 3:
            if self.probe_code is not None:
                check(self.probing, "missing codec probe after wake")
                self.codec.finish()
                self.values[CODEC_DIR] = self.codec.values[CODEC_DIR]
            elif self.arm_fault is None:
                check(self.ready_fault in self.ready_reads, "wake fault was not sampled")
        if not (self.phase >= 3 and self.cleanup_fault == address):
            self.values[address] = value
        self.phase += 1
        self.phase_start = self.nops

    def finish(self):
        if self.probe_code is None and self.ready_fault is None and self.arm_fault is None:
            check(self.phase == 0 and not self.probing, "wake ran after a failed guard")
            return
        check(self.phase == len(SEQUENCE), "wake cleanup sequence incomplete")
        expected = {CODEC_DATA, CODEC_DIR}
        if self.cleanup_fault not in expected:
            expected.add(MUTE_DIR)
        check(expected <= self.cleanup_reads, "wake cleanup readback incomplete")
        check((self.values[CODEC_DATA] & HOLD, self.values[CODEC_DIR] & HOLD) == self.hold,
              "GPIO2.6 changed")

    def access(self, cpu, kind, address, size, value, user):
        if address in (DATA, DIR, INPUT, MUX) and not self.display_started:
            self.finish()
            self.display_started = True
        if address not in GUARDS and address not in CODEC_REGS:
            super().access(cpu, kind, address, size, value, user)
            return
        check(size == 4 and cpu.reg_read(UC_ARM_REG_PRIMASK) == 1
              and VTOR in self.values and not self.display_started,
              f"unexpected wake MMIO at {address:#x}")
        reading = kind == UC_MEM_READ
        offset = cpu.reg_read(UC_ARM_REG_PC) - self.block_address
        self.nops = self.previous_nops + bisect_left(self.block_nops, offset)
        if self.phase == 3 and address == CODEC_MUX and not self.probing:
            check(self.probe_code is not None and self.ready_reads == {CODEC_INPUT, MUTE_INPUT},
                  "codec probe preceded wake readiness")
            self.probing = True
            self.codec.values = {reg: self.values[reg] for reg in (CODEC_DATA, CODEC_DIR, CODEC_MUX)}
            self.codec.initial_dir = self.values[CODEC_DIR]
            if self.probe_code == 2:
                self.codec.values[CODEC_MUX] |= 0x100
            if self.probe_code == 3:
                self.codec.stuck = SDA

        if not reading:
            check(self.last == address, f"wake write at {address:#x} lacked a fresh read")
        self.last = address if reading else None
        if self.probing and self.phase == 3 and address in CODEC_REGS and (
                reading or address != CODEC_DATA):
            self.codec.access(cpu, kind, address, value)
        elif reading:
            cpu.mem_write(address, struct.pack("<I", self.read(address)))
        else:
            self.write(address, value)


def emulate(image, frame, io, *, instruction_budget=8_000_000):
    program, reset, idle, _ = image
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    cpu.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M3)
    cpu.mem_map(IMAGE, (len(program) + PAGE - 1) // PAGE * PAGE, UC_PROT_READ | UC_PROT_EXEC)
    cpu.mem_write(IMAGE, program)
    cpu.mem_map(TOP - PAGE, PAGE, UC_PROT_READ | UC_PROT_WRITE)
    for address in (DATA, MUX, CODEC_DATA, VTOR, MUTE_DATA, CLOCK):
        cpu.mem_map(address & -PAGE, PAGE, UC_PROT_READ | UC_PROT_WRITE)
    cpu.hook_add(UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, io.access,
                 begin=IMAGE + len(program), end=0xFFFFFFFF)
    cpu.hook_add(UC_HOOK_BLOCK, io.block, begin=IMAGE, end=IMAGE + len(program) - 1)
    cpu.reg_write(UC_ARM_REG_SP, TOP)
    try:
        cpu.emu_start(reset, idle - 1, count=instruction_budget)
        check(cpu.reg_read(UC_ARM_REG_PC) == idle - 1, "idle loop not reached")
        cpu.emu_start(idle, 0, count=4)
        check(cpu.reg_read(UC_ARM_REG_PC) == idle - 1, "idle loop did not hold")
        check(cpu.reg_read(UC_ARM_REG_SP) == TOP and cpu.reg_read(UC_ARM_REG_PRIMASK) == 1,
              "unexpected final stack or interrupt mask")
        check(io.display_started and io.values[DIR] & LINES == 0 and io.panel.bits is None,
              "OLED transfer incomplete or bus not released")
        expected = expected_packets(frame)
        check(len(io.panel.packets) == len(expected), "unexpected OLED transaction count")
        for index, (actual, wanted) in enumerate(zip(io.panel.packets, expected)):
            check(actual == wanted, f"OLED transaction {index} differs from host reference")
        check(io.panel.acks_read == sum(map(len, expected)), "incorrect OLED ACK sample count")
    except (UcError, ValueError) as error:
        raise ValueError(f"PC {cpu.reg_read(UC_ARM_REG_PC):#x}: {error}") from error


def verify(image, host):
    cases = [
        (code, label, {}, {"probe": code}) for code, label in enumerate((
            "ACK", "NACK", "post-wake mux mismatch", "post-wake idle low",
            "clock timeout", "release fault", "contention",
        ))
    ]
    cases.extend([
        (3, "delayed idle low", {}, {"late_idle": True}),
        (8, "GPIO2.2 failed to rise", {}, {"ready_fault": CODEC_INPUT}),
        (8, "GPIO1.4 failed to hold low", {}, {"ready_fault": MUTE_INPUT}),
        (0, "ACK with GPIO2.6 clear and unrelated GPIO bits set",
         {CODEC_DIR: 0x5BA54AA1, CODEC_DATA: 0xA7558A51, MUTE_DIR: 0xA5A5}, {"probe": 0}),
    ])
    for bit in range(8, 12):
        cases.append((2, f"I²C mux mismatch bit {bit}", {CODEC_MUX: 0xA0A5 | (1 << bit)}, {}))
    for pin, mask in (("SDA", SDA), ("SCL", SCL)):
        cases.extend([
            (2, f"{pin} direction mismatch", {CODEC_DIR: HOLD | mask}, {}),
            (2, f"{pin} latch mismatch", {CODEC_DATA: HOLD | mask}, {}),
            (3, f"{pin} initially low", {CODEC_INPUT: 0xFF4B & ~mask}, {}),
        ])
    for address, mask in GUARDS.items():
        baseline = {CODEC_DATA: HOLD, CODEC_DIR: HOLD, CODEC_INPUT: 0xFF4B}.get(address, 0)
        for bit in range(mask.bit_length()):
            if mask & (1 << bit):
                cases.append((7, f"pin or clock guard {address:#x} bit {bit}",
                              {address: baseline | (1 << bit)}, {}))
    for address in (MUTE_DIR, CODEC_DIR, MUTE_INPUT, CODEC_INPUT):
        cases.append((8, f"pin failed low-output check {address:#x}", {}, {"arm_fault": address}))
    for address in CLEANUP_REGS:
        cases.append((9, f"cleanup readback {address:#x}", {}, {"probe": 0, "cleanup_fault": address}))

    cases.append((9, "cleanup failure after bus timeout", {},
                  {"probe": 4, "cleanup_fault": CODEC_DATA}))

    frames = {}
    reverse_bits = bytes(int(f"{byte:08b}"[::-1], 2) for byte in range(256))
    for code, label, initial, faults in cases:
        try:
            if code not in frames:
                frame = bytes.fromhex(subprocess.check_output([host, str(code)], text=True))
                check(len(frame) == 512, "need a 512-byte host frame")
                frames[code] = frame[::-1].translate(reverse_bits)
            emulate(image, frames[code], WakeRegisters(initial, **faults))
        except (subprocess.CalledProcessError, ValueError) as error:
            raise ValueError(f"{label} ({code}): {error}") from error
        print(f"Wake {label} ({code}): GPIO sequence and 512 OLED frame bytes verified")
