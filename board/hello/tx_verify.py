"""Verify the pin-isolated I2S1 transmit proof and OLED report offline."""

from collections import Counter
import math
import struct
import subprocess

from verify import (
    DATA, DIR, INPUT, MUX, PAGE, VTOR, Registers, UC_ARM_REG_PRIMASK,
    UC_MEM_READ, UC_PROT_READ, UC_PROT_WRITE, check,
)
from wake_verify import emulate

CRU = 0x40180000
SELECT, FRACTION, GATES, APB, RESET, RESET1 = (CRU + i for i in (0x20, 0x54, 0x84, 0xA0, 0xC0, 0xC4))
PLL = dict(zip((CRU + i for i in (0, 4, 8, 0x10, 0x14, 0x18)),
               (0x4020, 0x9501, 1, 1, 0x0330, 0x0100), strict=True))
CLOCK_GUARDS = {**PLL, APB: 0, RESET: 0, RESET1: 0}
GPIO0A, GPIO1A, ROUTE = 0x50010000, 0x50010020, 0x500100BC
I2S = 0x40030000
TXCR, CKR, FIFO, DMA, INT, STATUS, XFER, CLEAR, TXDR = (
    I2S + i for i in (0, 8, 0x0C, 0x10, 0x14, 0x18, 0x1C, 0x20, 0x24)
)
CTRL, LOAD, VAL = 0xE000E010, 0xE000E014, 0xE000E018
RELOAD = 0xFFFFFF
CONFIG_POLLS = 20_000
STREAM_POLLS = 65_536
POLL_CYCLES = 25
DEPTH = 32
MASKS = {SELECT: 0x937F, GATES: 0xF}
CLOCKS = {SELECT: 0x1007, FRACTION: 0x0BB8EA60, GATES: 0x5D}
OPERATING = {SELECT: 0x0100, FRACTION: 0x0020007D, GATES: 4}
SAMPLES = tuple(round((1 << 24) * math.sin(math.tau * i / 48)) & 0xFFFFFFFF
                for i in range(48))
WAVE = (0,) * DEPTH + tuple(sample for sample in SAMPLES * 10 for _ in range(2)) + (0,) * DEPTH
REVERSE_BITS = bytes(int(f"{byte:08b}"[::-1], 2) for byte in range(256))


class TxRegisters(Registers):
    def __init__(self, status, initial, fault, word_cycles):
        super().__init__(True)
        self.values.update({
            **CLOCK_GUARDS, **CLOCKS, FIFO: 0, GPIO0A: 0x55, GPIO1A: 0, ROUTE: 0,
            TXCR: 0xF, CKR: 0x1F1F, DMA: 0x001F0000, INT: 0, XFER: 0,
            CLEAR: 0, CTRL: 0, LOAD: 0,
        })
        self.values.update(initial)
        self.initial = self.values.copy()
        self.status = status
        self.fault = fault
        self.word_cycles = word_cycles
        self.mapped = False
        self.display_started = False
        self.reads = Counter()
        self.total_reads = 0
        self.touched = set()
        self.restored = set()
        self.restore_reads = set()
        self.cleared_underrun = False
        self.written = 0
        self.level = initial.get(FIFO, 0) & 0x3F
        self.started = False
        self.stopped = False
        self.drained = False
        self.clears = 0
        self.clear_polls = 0
        self.underrun = False
        self.ticks = 0
        self.active_polls = 0
        self.last_word = 0
        self.timer_reset = False
        self.timer_sampled = False

    def block(self, cpu, _address, _size, _):
        if not self.mapped:
            cpu.mem_map(I2S, PAGE, UC_PROT_READ | UC_PROT_WRITE)
            self.mapped = True

    def read(self, address):
        self.reads[address] += 1
        if address == FIFO:
            if self.values[XFER] & 1:
                # The synthetic serializer consumes a word on each deadline.
                # Polls in between see an unchanged FIFO and exercise the wait path.
                self.active_polls += 1
                check(self.active_polls <= STREAM_POLLS, "stream poll budget exceeded")
                self.ticks += POLL_CYCLES
                stalled = self.fault == "refill stall" or (
                    self.fault == "drain stall" and self.written == len(WAVE))
                if not stalled and self.ticks - self.last_word >= self.word_cycles:
                    self.last_word += self.word_cycles
                    if self.level:
                        self.level -= 1
                    else:
                        self.underrun = True
                if self.fault == "invalid level":
                    return DEPTH + 1
                if self.fault == "empty while feeding":
                    return 0
                if not self.level and self.written == len(WAVE):
                    self.drained = True
            return (self.initial[FIFO] & 0x3F000000) | self.level
        if address == STATUS:
            if self.values[XFER] & 1 and (
                    self.fault == "underrun"
                    or (self.fault == "drain underrun" and self.written == len(WAVE))
                    or (self.fault == "underrun at final empty" and self.drained)):
                self.underrun = True
            return (2 if self.underrun else 0) | int(self.level == 0)
        if address == VAL:
            check(self.timer_reset, "SysTick sampled before reset")
            if self.drained and not self.stopped:
                self.timer_sampled = True
            return (RELOAD + 1 - self.ticks) & RELOAD if self.ticks else 0
        if address == CTRL and self.values[CTRL] and self.fault == "timer wrap":
            return self.values[CTRL] | (1 << 16)
        if address == CLEAR and self.values[CLEAR] and self.clears:
            self.clear_polls += 1
            check(self.clear_polls <= CONFIG_POLLS, "clear poll budget exceeded")
            stuck = (self.fault == "initial clear stuck" and self.clears == 1
                     or self.fault == "cleanup clear stuck" and self.stopped)
            if not stuck and self.clear_polls >= 3:
                self.values[CLEAR] = 0
                self.level = 0
        if address == TXCR and self.fault == "config readback" and self.values[TXCR] == 0x401F:
            return self.values[TXCR] ^ 1
        if address in self.restored:
            self.restore_reads.add(address)
        check(address in self.values, f"unexpected read at {address:#010x}")
        return self.values[address]

    def write(self, address, value):
        regs = self.values
        check(self.status not in (1, 2, 3), "diagnostic write after a failed guard")
        if address in CLOCKS:
            guards = set(CLOCK_GUARDS) | {GPIO0A, GPIO1A, XFER, CLEAR, FIFO, DMA, INT}
            check(guards <= self.reads.keys(), "clock write preceded clock, mux, or busy guards")
            check(not self.started or self.stopped, "clock changed while TX was running")
            mask = MASKS.get(address, 0xFFFFFFFF)
            getting_ready = address not in self.touched
            expected = OPERATING[address] if getting_ready else self.initial[address] & mask
            if address in MASKS:
                expected |= mask << 16
            check(value == expected, f"unexpected CRU write at {address:#x}: {value:#x}")
            if getting_ready:
                self.touched.add(address)
            else:
                check(address not in self.restored, "CRU restored twice")
                check(not self.started or (self.clears >= 2 and not regs[CTRL]),
                      "CRU restored before TX and timer cleanup")
                self.restored.add(address)
                if self.fault == "restore" and address == FRACTION:
                    return
            value = (regs[address] & ~mask) | (value & mask)
        elif address == CTRL:
            check(value in (0, 5), "SysTick enabled without processor clock or with IRQ")
            if value:
                check(self.written == DEPTH and not self.started and self.timer_reset
                      and regs[LOAD] == RELOAD, "SysTick enabled outside the prefilled start")
        elif address == LOAD:
            check(value == RELOAD and not regs[CTRL], "unexpected SysTick reload")
        elif address == VAL:
            check(value == 0 and not regs[CTRL], "unexpected SysTick reset")
            self.timer_reset = True
            return
        elif address == TXDR:
            check(self.clears and not regs[CLEAR] and not self.stopped and not self.underrun,
                  "TXDR outside a healthy transfer")
            check(self.level < DEPTH and self.written < len(WAVE), "TX FIFO or sample budget overflow")
            check(self.started or self.written < DEPTH, "prefill exceeds sixteen stereo frames")
            if self.started and self.written % 2 == 0:
                check(0 < self.level <= DEPTH - 2, "stereo pair written without FIFO room")
            check(value == WAVE[self.written],
                  f"TX word {self.written}: {value:#010x} != {WAVE[self.written]:#010x}")
            self.written += 1
            self.level += 1
            return
        elif address == XFER:
            check(value in (0, 1), "RX or synchronized transfer enabled")
            if value:
                check(not self.started and self.written == DEPTH and self.level == DEPTH,
                      "TX started without exactly sixteen stereo frames prefilled")
                check(regs[CTRL] == 5 and regs[TXCR] == 0x401F and regs[CKR] == 0x33F3F
                      and regs[DMA] & 0x01000100 == 0 and regs[INT] & 0x30003 == 0,
                      "TX started without the required timer, format, or DMA/IRQ settings")
                check(regs[SELECT] & 0x837F == 0x100 and regs[FRACTION] == 0x0020007D
                      and regs[GATES] & 0xF == 4 and regs[APB] == 0,
                      "TX started without the required clock path")
                self.started = True
            elif self.started:
                self.stopped = True
        elif address == CLEAR:
            check(value == 1 and not regs[XFER] & 3, "clear must target stopped TX only")
            self.clears += 1
            self.clear_polls = 0
            self.cleared_underrun = False
        elif address in (TXCR, CKR, DMA, INT):
            check(not regs[XFER] & 3, "I2S configuration while transfer active")
            if address in (TXCR, CKR):
                expected = {TXCR: 0x401F, CKR: 0x33F3F}[address]
                check(value in (expected, self.initial[address]), f"incorrect I2S configuration {address:#x}")
            elif address == DMA:
                check(value & 0x01000100 == 0, "DMA enabled")
            else:
                check(value & 0x30003 == 0, "IRQ enabled")
                if value & 4:
                    self.underrun = False
                    self.cleared_underrun = True
                value &= ~0x40004  # write-only interrupt clear bits
        else:
            raise ValueError(f"unexpected write at {address:#010x}")
        regs[address] = value

    def finish(self):
        check(not self.values[CTRL], "SysTick left running")
        if self.status in (1, 2, 3):
            check(not self.started and not self.clears and not self.written, "TX ran after a failed guard")
        elif self.status == 4:
            check(not self.started, "TX ran after a configuration failure")
        else:
            check(self.started and self.stopped and self.clears >= 2,
                  "TX start, stop, or cleanup clear missing")
        if self.status in (0, 7) or self.fault in ("restore", "cleanup clear stuck"):
            check(self.drained and self.timer_sampled and self.written == len(WAVE)
                  and self.level == 0, "waveform, FIFO drain, or timer measurement incomplete")
        check(self.touched == self.restored, "missing CRU restore")
        if self.fault == "restore":
            check(FRACTION in self.restore_reads, "failed CRU restore was not detected with readback")
        elif self.touched:
            check(self.touched <= self.restore_reads, "missing CRU restore readback")
        for address in self.touched:
            if address != FRACTION or self.fault != "restore":
                check(self.values[address] == self.initial[address], f"CRU not restored at {address:#x}")
        if self.touched and self.fault != "cleanup clear stuck":
            check(not self.values[CLEAR] and not self.values[XFER] & 3 and not self.level
                  and self.cleared_underrun, "I2S cleanup or underrun clear incomplete")

    def access(self, cpu, kind, address, size, value, user):
        if address in (DATA, DIR, INPUT, MUX, VTOR):
            if address != VTOR and not self.display_started:
                self.finish()
                self.display_started = True
            super().access(cpu, kind, address, size, value, user)
            return
        check(size == 4 and cpu.reg_read(UC_ARM_REG_PRIMASK) == 1 and VTOR in self.values
              and not self.display_started, f"unexpected diagnostic MMIO at {address:#x}")
        if self.values[CTRL] and not self.started:
            check(kind != UC_MEM_READ and address == XFER and value == 1,
                  "SysTick enable was not followed immediately by TX start")
        if kind == UC_MEM_READ:
            self.total_reads += 1
            check(self.total_reads <= 2 * STREAM_POLLS + CONFIG_POLLS + 100,
                  "diagnostic poll budget exceeded")
            cpu.mem_write(address, struct.pack("<I", self.read(address)))
        else:
            self.write(address, value)


def verify(image, host):
    cases = [
        ("nominal", 0, {}, None, 500),
        ("alternate route disconnected", 0, {ROUTE: 1 << 13}, None, 500),
        ("busy TX", 3, {XFER: 1}, None, 500),
        ("busy RX", 3, {XFER: 2}, None, 500),
        ("synchronized transfer armed", 3, {XFER: 4}, None, 500),
        ("busy clear", 3, {CLEAR: 2}, None, 500),
        ("TX FIFO already occupied", 3, {FIFO: 2}, None, 500),
        ("RX FIFO already occupied", 3, {FIFO: 1 << 24}, None, 500),
        ("TX DMA armed", 3, {DMA: 1 << 8}, None, 500),
        ("RX DMA armed", 3, {DMA: 1 << 24}, None, 500),
        ("TX IRQ armed", 3, {INT: 1}, None, 500),
        ("RX IRQ armed", 3, {INT: 1 << 16}, None, 500),
        ("config readback", 4, {}, "config readback", 500),
        ("initial clear stuck", 4, {}, "initial clear stuck", 500),
        ("cleanup clear stuck", 8, {}, "cleanup clear stuck", 500),
        ("invalid FIFO level", 5, {}, "invalid level", 500),
        ("refill stall", 5, {}, "refill stall", 500),
        ("drain stall", 5, {}, "drain stall", 500),
        ("underrun", 6, {}, "underrun", 500),
        ("drain underrun", 6, {}, "drain underrun", 500),
        ("underrun at final empty", 6, {}, "underrun at final empty", 500),
        ("empty FIFO while feeding", 6, {}, "empty while feeding", 500),
        ("SysTick wrap", 7, {}, "timer wrap", 500),
        ("minimum accepted rate count", 0, {}, None, 475),
        ("maximum accepted rate count", 0, {}, None, 525),
        ("rate too fast", 7, {}, None, 450),
        ("rate too slow", 7, {}, None, 550),
        ("restore readback", 8, {}, "restore", 500),
    ]
    for address, bit in zip(PLL, (5, 8, 0, 0, 0, 8), strict=True):
        cases.append((f"loader clock {address:#x}", 1, {address: PLL[address] ^ (1 << bit)}, None, 500))
    cases.extend((f"loader clock {address:#x}", 1, {address: value}, None, 500)
                 for address, value in ((APB, 4), (RESET, 16), (RESET1, 1)))
    for pin in range(5):
        cases.append((f"I2S1A GPIO1.{pin}", 2, {GPIO1A: 1 << (2 * pin)}, None, 500))
        cases.append((f"I2S1B GPIO0.{pin}", 2,
                      {GPIO0A: (0x55 & ~(3 << (2 * pin))) | (2 << (2 * pin)), ROUTE: 1 << 13}, None, 500))
    frames = {}
    for name, status, initial, fault, word_cycles in cases:
        ticks = len(WAVE) * word_cycles if status == 0 else 0
        args = status, ticks
        try:
            if args not in frames:
                output = subprocess.check_output([host, *map(str, args)], text=True)
                frame = bytes.fromhex(output)
                check(len(frame) == 512, "need a 512-byte host frame")
                frames[args] = frame[::-1].translate(REVERSE_BITS)
            emulate(image, frames[args], TxRegisters(status, initial, fault, word_cycles))
        except (subprocess.CalledProcessError, ValueError) as error:
            raise ValueError(f"TX proof {name} ({status}): {error}") from error
        print(f"TX proof {name} ({status}): MMIO and 512 OLED frame bytes verified")
