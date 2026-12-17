"""Verify the routed I²S receive diagnostic offline in Unicorn."""

from bisect import bisect_left
from math import pi, sin
import struct
import subprocess

from id_verify import DELAY, IdCodec, waveform
from rx_cases import cases
from tx_verify import (
    CKR, CLEAR, CLOCK_GUARDS, CLOCKS, CONFIG_POLLS, DEPTH, DMA, FIFO, FRACTION,
    GATES, GPIO0A, GPIO1A, I2S, INT, MASKS, OPERATING, REVERSE_BITS, ROUTE,
    SELECT, STATUS, TXCR, TXDR, XFER,
)
from wake_verify import (
    CLOCK, CODEC_DIR, CODEC_INPUT, GUARDS, MUTE, MUTE_DIR,
    MUTE_INPUT, PAGE, UC_ARM_REG_PC, UC_ARM_REG_PRIMASK, UC_MEM_READ, UC_PROT_READ,
    UC_PROT_WRITE, VTOR, WakeRegisters, check, emulate,
)

PAD_MASK = 0xFC
PAD_ROUTE = 0x54
CONFIG = {TXCR: 0x401F, CKR: 0x33F3F}
I2S_REGS = {TXCR, CKR, CLEAR, DMA, FIFO, INT, STATUS, TXDR, XFER}
ROUTE_REGS = I2S_REGS | CLOCK_GUARDS.keys() | CLOCKS.keys() | {GPIO0A, GPIO1A, ROUTE}
PAD_GUARDS = {GPIO0A, GPIO1A, MUTE_DIR, ROUTE}
BUSY_GUARDS = {XFER, CLEAR, FIFO, DMA, INT}
BURST_WORDS = [
    word
    for n in range(480)
    for word in [round(1048576 * sin(2 * pi * n / 48)) & 0xFFFFFFFF] * 2
]


class RxRegisters(WakeRegisters):
    require_final_tx_health_check = True

    def __init__(self, status, transactions, fault):
        initial = {GPIO1A: 0xA400, MUTE_DIR: 0xA5A0}
        if not transactions and status == 7:
            initial[CLOCK] = GUARDS[CLOCK]
        super().__init__(initial, probe=0 if transactions else None)
        self.tx = {
            **CLOCK_GUARDS, **CLOCKS, GPIO1A: initial[GPIO1A],
            GPIO0A: 0x55, ROUTE: 0x180, TXCR: 0xF, CKR: 0x1F1F,
            DMA: 0x001F0000, INT: 0, XFER: 0, CLEAR: 0,
        }
        if fault == "mux":
            self.tx[GPIO1A] |= 1 << 2
            self.values[GPIO1A] = self.tx[GPIO1A]
        elif fault == "busy":
            self.tx[XFER] = 1
        self.original = self.tx.copy()
        self.status = status
        self.mapped = False
        self.tx_reads = set()
        self.touched = set()
        self.restored = set()
        self.clock_writes = []
        self.setup_reads = set()
        self.restore_reads = set()
        self.config_reads = set()
        self.started = False
        self.stopped = False
        self.level = 0
        self.prefill = 0
        self.tx_words = []
        self.refilled = 0
        self.service_calls = 0
        self.service_words = self.expected_words = 0
        self.last_active_poll = None
        self.last_poll_in_burst = False
        self.last_tx_read = None
        self.stopped_fifo_checked = False
        self.empty_checked = False
        self.clear_checked = False
        self.prefill_checked = False
        self.clear_count = 0
        self.clear_polls = 0
        self.txui_clears = 0
        self.sample_start = self.burst_edge = self.sample_end = None
        if transactions:
            selectors, values = zip(*transactions, strict=True)
            for register, value in transactions:
                if register == 0x020000 and isinstance(value, tuple):
                    check(value in ((0xFE,), (0xF6,), (0xB6,)), "unsafe codec power write")
            self.codec = IdCodec(self, values, None, None, selectors)
            # Two IRQ2 reads precede TX. After the two active reads, one
            # more IRQ2 read samples the unrouted state.
            irq_reads = [i for i, reg in enumerate(selectors) if reg == 0x0F0001]
            sampled = len(irq_reads) == 5
            if sampled or fault in ("mux", "busy"):
                first = irq_reads[2] if sampled else irq_reads[1] + 1
                self.sample_start = len(waveform(values[:first], None, None, selectors)) - 1
                if sampled:
                    # The bus stays on the final ON edge until RUN starts.
                    self.burst_edge = len(waveform(values[:irq_reads[3]], None, None, selectors)) - 1
                    end = irq_reads[4]
                    self.sample_end = len(waveform(values[:end], None, None, selectors)) - 1

    def block(self, cpu, address, size, user):
        if not self.mapped:
            cpu.mem_map(I2S, PAGE, UC_PROT_READ | UC_PROT_WRITE)
            self.mapped = True
        super().block(cpu, address, size, user)

    @property
    def active(self):
        return self.started and not self.stopped

    def read_tx(self, address, now):
        previous, self.last_tx_read = self.last_tx_read, address
        self.tx_reads.add(address)
        if address in self.restored:
            self.restore_reads.add(address)
        elif address in self.touched:
            self.setup_reads.add(address)
        if address in CONFIG and self.tx[address] == CONFIG[address]:
            self.config_reads.add(address)
        if address == FIFO:
            if self.active:
                check(previous == STATUS, "TX FIFO sampled without checking TXUI")
                check(self.service_words == self.expected_words, "incorrect stereo-pair refill")
                self.level = max(0, self.level - 1)
                check(self.level > 0, "TX FIFO emptied between services")
                in_burst = self.codec.index == self.burst_edge
                if self.last_active_poll is not None:
                    elapsed = now - self.last_active_poll
                    # A clock operation includes both halves of SCL. STOP adds
                    # the release delay before the next transaction.
                    check(elapsed <= 3 * DELAY and (elapsed or not self.service_calls),
                          f"TX service interval was {elapsed} NOPs")
                    if in_burst and self.last_poll_in_burst:
                        check(elapsed == DELAY, f"TX burst poll interval was {elapsed} NOPs")
                    self.service_calls += 1
                    self.service_words = 0
                    self.expected_words = min(8, (DEPTH - self.level) & ~1)
                self.last_active_poll = now
                self.last_poll_in_burst = in_burst
            elif self.prefill == self.level == DEPTH:
                self.prefill_checked = True
            if self.stopped and self.clear_count == 1:
                check(previous == STATUS and self.level, "final TX health check incomplete")
                self.stopped_fifo_checked = True
            if self.clear_count and not self.tx[CLEAR] and self.level == 0:
                self.empty_checked = True
            return self.level
        if address == STATUS:
            if not self.active and self.empty_checked and self.txui_clears == self.clear_count:
                self.clear_checked = True
            return int(self.level == 0)
        if address == CLEAR and self.tx[CLEAR] and self.clear_count:
            self.clear_polls += 1
            check(self.clear_polls <= CONFIG_POLLS, "TX clear poll budget exceeded")
            if self.clear_polls >= 3:
                self.tx[CLEAR] = 0
                self.level = 0
        if address == MUTE_DIR:
            check(self.values[address] & MUTE, "GPIO1.4 released during route guard")
            return self.values[address]
        check(address in self.tx, f"unexpected TX read at {address:#x}")
        return self.tx[address]

    def write_saved(self, address, value):
        masks = {**MASKS, GPIO1A: PAD_MASK}
        mask = masks.get(address, 0xFFFFFFFF)
        setup = address not in self.touched
        target = ({**OPERATING, GPIO1A: PAD_ROUTE}[address]
                  if setup else self.original[address] & mask)
        check(value == target | ((mask << 16) if address in masks else 0),
              f"unexpected routed write at {address:#x}: {value:#x}")
        check(not self.active, "clock or pins changed while TX was running")
        if address in CLOCKS:
            order = (GATES, FRACTION, SELECT, SELECT, FRACTION, GATES)
            check(len(self.clock_writes) < len(order) and address == order[len(self.clock_writes)],
                  "unexpected CRU setup or restore order")
            self.clock_writes.append(address)
        if setup:
            guards = CLOCK_GUARDS.keys() | PAD_GUARDS | BUSY_GUARDS
            check(guards <= self.tx_reads, "routed setup preceded clock, pad, or busy guards")
            if address == GPIO1A:
                check(self.prefill_checked, "pads routed before verifying the zero prefill")
            self.touched.add(address)
        else:
            check(address not in self.restored, f"double restore at {address:#x}")
            if address in CLOCKS:
                check(GPIO1A in self.restore_reads and self.clear_count == 2 and self.clear_checked,
                      "clock restored before pads and TX cleanup")
            self.restored.add(address)
        self.tx[address] = (self.tx[address] & ~mask) | target
        if address == GPIO1A:
            self.values[address] = self.tx[address]

    def write_tx(self, address, value):
        check(self.status not in (30, 31, 32), "routed MMIO write after failed guard")
        if address in CLOCKS or address == GPIO1A:
            self.write_saved(address, value)
            return
        if address == TXDR:
            check(self.clear_checked and not self.tx[CLEAR] and not self.stopped
                  and self.level < DEPTH, "invalid TX FIFO write")
            if self.active:
                check(self.service_calls and self.service_words < self.expected_words,
                      "TX service exceeded four stereo pairs")
                check(value == 0 or self.codec.index == self.burst_edge,
                      "nonzero TX word outside the burst window")
                self.service_words += 1
                self.refilled += 1
            else:
                check(value == 0, "nonzero TX prefill word")
                self.prefill += 1
            self.tx_words.append(value & 0xFFFFFFFF)
            self.level += 1
            return
        if address == XFER:
            if value == 1:
                check(not self.started and self.prefill_checked and self.prefill == self.level == DEPTH,
                      "TX started without sixteen prefilled zero pairs")
                check(self.config_reads == CONFIG.keys() and self.txui_clears,
                      "TX started without verifying the format and clearing TXUI")
                check(self.setup_reads.issuperset((*CLOCKS, GPIO1A)) and not self.restored,
                      "TX started without clock and pad setup")
                check(self.codec.index == self.sample_start, "TX started outside the sample window")
                check(self.tx[DMA] & 0x01000100 == self.tx[INT] & 0x30003 == 0,
                      "TX started with DMA or IRQ enabled")
                self.started = True
            else:
                check(value == 0, "RX or synchronized transfer enabled")
                if self.started:
                    check(not self.stopped and self.service_words == self.expected_words,
                          "invalid TX stop or incomplete final stereo pair")
                    check(self.codec.index == self.sample_end, "TX stopped outside the sample window")
                    self.codec.validate_edge()
                    self.stopped = True
        elif address == CLEAR:
            check(value == 1 and not self.tx[XFER] & 7, "clear must target stopped TX only")
            if self.stopped:
                check(GPIO1A in self.restore_reads and
                      (self.stopped_fifo_checked or not self.require_final_tx_health_check),
                      "TX cleanup preceded pad restore or final health check")
            self.clear_count += 1
            self.clear_polls = 0
            self.empty_checked = self.clear_checked = False
        elif address == INT:
            check(value == 4 and not self.active and self.empty_checked
                  and self.txui_clears < self.clear_count,
                  "expected a TX underrun clear with IRQs disabled after empty FIFO")
            self.txui_clears += 1
            return
        elif address in CONFIG:
            check(not self.active and CLOCKS.keys() <= self.setup_reads and value == CONFIG[address],
                  f"wrong or premature I²S format at {address:#x}")
        else:
            raise ValueError(f"unexpected routed write at {address:#x}")
        self.tx[address] = value

    def access(self, cpu, kind, address, size, value, user):
        tx_access = address in ROUTE_REGS or address == MUTE_DIR
        if not tx_access or (address in (GPIO1A, MUTE_DIR) and self.phase != 3):
            codec_write = self.phase == 3 and self.probing and kind != UC_MEM_READ
            if codec_write and address == CODEC_DIR:
                i = self.codec.index
                if value != self.codec.values[CODEC_DIR]:
                    in_sample = self.sample_end is not None and self.sample_start <= i < self.sample_end
                    check(self.active == in_sample, "TX state disagrees with the codec sample window")
                    if self.active:
                        check(self.service_calls, "codec transfer began without servicing TX")
                    elif self.started:
                        check(self.touched == self.restored <= self.restore_reads,
                              "codec resumed before routed restoration")
            if codec_write and address != CODEC_DIR:
                check(not self.active, "wake or OLED MMIO while routed TX was active")
                if self.started:
                    check(self.touched == self.restored <= self.restore_reads,
                          "wake teardown preceded routed restoration")
            super().access(cpu, kind, address, size, value, user)
            return
        check(self.phase == 3 and self.ready_reads == {CODEC_INPUT, MUTE_INPUT}
              and size == 4 and cpu.reg_read(UC_ARM_REG_PRIMASK) == 1
              and VTOR in self.values and not self.display_started,
              f"unexpected routed MMIO at {address:#x}")
        if not self.tx_reads:
            check(self.probing and self.codec.index == self.sample_start,
                  "routed guard outside the codec sample boundary")
            self.codec.validate_edge()
        if kind == UC_MEM_READ:
            offset = cpu.reg_read(UC_ARM_REG_PC) - self.block_address
            now = self.previous_nops + bisect_left(self.block_nops, offset)
            cpu.mem_write(address, struct.pack("<I", self.read_tx(address, now)))
        else:
            self.write_tx(address, value)

    def finish(self):
        super().finish()
        if self.status in (30, 31, 32):
            required = set(CLOCK_GUARDS)
            if self.status >= 31:
                required |= PAD_GUARDS
            if self.status == 32:
                required |= BUSY_GUARDS
            check(self.tx_reads == required and not self.touched, "unexpected routed guard reads")
        if self.touched:
            check(self.touched == self.restored <= self.restore_reads, "routed restore incomplete")
            for address in self.touched:
                check(self.tx[address] == self.original[address], f"restore mismatch at {address:#x}")
        if self.started:
            check(self.stopped and self.tx[XFER] == self.tx[CLEAR] == self.level == 0
                  and self.clear_count == 2 and self.txui_clears == 2,
                  "TX stop, FIFO clear, or TXUI cleanup incomplete")
            check(self.service_calls and self.refilled, "TX was not serviced")
            self.verify_burst()
        if self.sample_end is not None:
            check(self.started, "receive sample never started routed TX")

    def verify_burst(self):
        # The first nonzero word is the left sample of frame n=1.
        first = next((i for i, word in enumerate(self.tx_words) if word), 0)
        start = first - 2
        end = start + len(BURST_WORDS)
        check(start >= self.prefill and start % 2 == len(self.tx_words) % 2 == 0,
              "TX burst lacks a stereo-aligned silent prefill")
        check(self.tx_words[start:end] == BURST_WORDS,
              "TX burst differs from the expected 480 stereo sine frames")
        check(len(self.tx_words) - end >= 32 and not any(self.tx_words[end:]),
              "TX burst lacks sixteen trailing silent frames or contains extra samples")


def verify(image, host):
    frames = {}
    for name, status, transactions, result, fault in cases():
        try:
            args = (status, *result)
            if args not in frames:
                frame = bytes.fromhex(subprocess.check_output([host, *map(str, args)], text=True))
                check(len(frame) == 512, "need a 512-byte host frame")
                frames[args] = frame[::-1].translate(REVERSE_BITS)
            io = RxRegisters(status, transactions, fault)
            emulate(image, frames[args], io, instruction_budget=16_000_000)
        except (subprocess.CalledProcessError, ValueError) as error:
            raise ValueError(f"RX proof {name} ({status}): {error}") from error
        print(f"RX proof {name} ({status}): MMIO, codec waveform, and 512 OLED frame bytes verified")
