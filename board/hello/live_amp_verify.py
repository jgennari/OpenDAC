"""Verify the Live menu's one-shot muted headphone power cycle in Unicorn."""

from bisect import bisect_left
import math
import struct

from id_verify import IdCodec, waveform
from live_rail_verify import RailRegisters, TRANSCRIPT as RAIL_TRANSCRIPT
from load_verify import MUTE as BOOT_MUTE
from rx_cases import cases
from rx_verify import ROUTE_REGS, RxRegisters
from tx_verify import TXDR, XFER
from wake_verify import (
    CODEC_DATA, CODEC_DIR, CODEC_INPUT, MUTE_DIR, MUTE_INPUT, MUTE_MUX, POWER,
    UC_ARM_REG_PC, UC_ARM_REG_PRIMASK, UC_MEM_READ, check,
)


TONE = False
POWER_REG, PCM = 0x020000, 0x090003
IRQ1, IRQ2, MASK1 = 0x0F0000, 0x0F0001, 0x0F0010
STEP = 256
ROUTED_MMIO = ROUTE_REGS - {MUTE_MUX}
RECOVERY_IRQ2 = 0x08


def write(reg, value):
    return (reg, (value,))


def checked(reg, value):
    return write(reg, value), (reg, value)


def cycle_transcript(fault, *, bench=False):
    """Return expected bus operations and delay guards indexed by transaction."""
    _, _, rx, _, _ = next(case for case in cases() if case[0] == "no flags")
    first_irq = next(i for i, (reg, _) in enumerate(rx) if reg == IRQ2)
    # Reuse the normal RX setup through the last pre-route IRQ2 read.
    transactions = list(RAIL_TRANSCRIPT + rx[len(BOOT_MUTE):first_irq + 4])
    timed = bench and fault == "timed"
    if timed:
        fault = False
    legacy = fault in ("legacy-timeout", "legacy-late")
    if not legacy:
        assert transactions[-3] == write(POWER_REG, 0xB6)
        transactions[-3:-3] = [write(0x010010, 0x99), write(0x080032, 0x20)]
    tx_start = len(transactions)
    delays = [(len(RAIL_TRANSCRIPT), 15_000 * STEP)]

    transactions.extend((
        (IRQ2, 0), (0x010006, 4), (0x01000D, 2),
        (0x0B0000, 0x1F), (0x080000, 0x10), (0x090001, 0x78), (0x090002, 0x78),
        (PCM, 0xAB), (POWER_REG, 0xB6), (IRQ1, 0),
    ))
    if legacy:
        transactions.extend((write(0x010010, 0x99), write(0x080032, 0x20),
                             (PCM, 0xAB), (POWER_REG, 0xB6)))
    transactions.extend(checked(POWER_REG, 0xA6))
    delays.append((len(transactions), 2250 * STEP))
    transactions.extend((
        write(0x080032, 0), write(0x010010, 0), (POWER_REG, 0xA6), (PCM, 0xAB),
        (IRQ1, 0), (IRQ2, 0x08 if fault == "irq" else 0),
    ))

    if TONE and fault != "irq":
        for reg in (0x090001, 0x090002):
            transactions.extend(checked(reg, 0x24))
        transactions.extend(((0x0B0000, 0x1F), (0x080000, 0x10), (POWER_REG, 0xA6),
                             (PCM, 0xAB), (IRQ1, 0x10), (IRQ2, 0)))
        transactions.extend(checked(PCM, 0xAC))
        transactions.append(write(PCM, 0xAB))
        if fault != "unmute":
            transactions.extend(((PCM, 0xAB), (IRQ2, 0)))
            for reg in (0x090001, 0x090002):
                transactions.extend(checked(reg, 0x78))
        else:
            transactions[-2] = (PCM, 0xAB)

    # Keep XTAL_READY set through polling, as in the observed final 0x10.
    late = fault in ("late", "late-b6-mismatch", "legacy-late")
    timed_out = late or fault in ("timeout", "legacy-timeout")

    def poll(timeout, waiting=0x10):
        for _ in range(100 if timeout else 1):
            transactions.append((IRQ1, waiting))
            delays.append((len(transactions), 188 * STEP))
        transactions.append((IRQ1, waiting if timeout else 0x11))

    if fault not in ("irq", "unmute"):
        transactions.extend((write(0x010010, 0x99), write(0x080046, 0x21))
                            + checked(PCM, 0xAB))
        delays.append((len(transactions), 28_125 * STEP))
        transactions.extend(checked(MASK1, 0xE6) + (
            (IRQ1, 1), (IRQ1, int(fault == "stale")),
        ))
        if fault != "stale":
            transactions.extend(((PCM, 0xAB), (POWER_REG, 0xA6)) + checked(POWER_REG, 0xB6))
            if bench:
                delays.append((len(transactions), 18_750 * STEP))
                # Missing XTAL_READY is outside the allowed fallback signature.
                transactions.append((IRQ1, 0 if timed_out else (0x10 if timed else 0x11)))
                if not timed_out:
                    transactions.extend(((IRQ2, 0), (PCM, 0xAB)))
            else:
                delays.append((len(transactions), 1500 * STEP))
                poll(timed_out)
    if timed_out and not legacy:
        # The original B6 remains in force. No second baseline or B6 write.
        delays.append((len(transactions), 28_125 * STEP))
        if late:
            transactions.append((IRQ1, 0x11))
        else:
            poll(True)
    elif fault:
        transactions.extend((write(0x010010, 0x99), write(0x080046, 0x21), write(PCM, 0xAB)))
        delays.append((len(transactions), 28_125 * STEP))
        transactions.extend(checked(MASK1, 0xE6) + (
            (IRQ1, 0x11 if late else 0x10), (IRQ1, 0x10), write(POWER_REG, 0xB6),
        ))
        delays.append((len(transactions), 1500 * STEP))
        # Exercise an IRQ1 bit seen during polling and absent from the final sample.
        poll(timed_out, waiting=0x14 if fault == "stale" else 0x10)
    if fault and not legacy:
        # Fifth physical run had no ASP flags. Keep nonzero coverage on other paths.
        transactions.append((IRQ2, 0 if fault == "timeout" else RECOVERY_IRQ2))
        if fault == "timeout":
            transactions.append((POWER_REG, 0xB6))
    confirmed = False
    if not timed_out or (late and not legacy):
        b6 = 0xA6 if fault == "late-b6-mismatch" else 0xB6
        transactions.append((POWER_REG, b6))
        if b6 == 0xB6:
            transactions.extend(checked(POWER_REG, 0xF6))
            confirmed = True
    transactions.extend((write(0x080046, 0x20), write(0x010010, 0)))
    if not fault:
        transactions.extend(checked(MASK1, 0xE7))
    tx_stop = len(transactions)
    if not confirmed:
        # An unconfirmed ASP shutdown permits only mask and mute cleanup.
        transactions.extend((write(0x0F0011, 0xF8), write(MASK1, 0xFF), (PCM, 0xAB)))
    else:
        transactions.extend(rx[-9:])
    if not legacy:
        # Table 3-21 note 6. Count full blocks from write STOP to next START.
        for source in ([4, 6] if confirmed else [4]):
            delays.append((transactions.index(write(0x010006, source)) + 1, 32 * STEP))
    return transactions, tx_start, tx_stop, delays


class AmpRegisters(RailRegisters):
    def __init__(self, startup, fault, *, bench=False):
        # The rail model injects a different fault (GPIO1.4 immediately after
        # assertion). The AMP fault is a codec response after HP power-up.
        super().__init__(startup, False)
        self.require_final_tx_health_check = not fault or fault == "timed"
        self.tx.update(startup.tx)
        self.original = self.tx.copy()
        transactions, tx_start, tx_stop, delays = cycle_transcript(fault, bench=bench)
        selectors, data = zip(*transactions, strict=True)
        self.codec = IdCodec(self, data, None, None, selectors)
        self.codec.values = self.values
        self.codec.initial_dir = self.values[CODEC_DIR] | POWER
        self.stops = []
        for reg, response in transactions:
            count = len(waveform((response,), None, None, (reg,))) - 1
            self.stops.append((self.stops[-1] if self.stops else 0) + count)
        self.burst_edge = (self.stops[transactions.index((PCM, 0xAC))]
                           if (PCM, 0xAC) in transactions else None)
        self.stop_at = {}
        self.sample_start, self.sample_end = self.stops[tx_start - 1], self.stops[tx_stop - 1]
        self.delays = {self.stops[after - 1]: nops for after, nops in delays}
        self.rail_end = self.stops[len(RAIL_TRANSCRIPT) - 1]
        self.rail_pad_checks = set()

    def access(self, cpu, kind, address, size, value, user):
        now = self.previous_nops + bisect_left(
            self.block_nops, cpu.reg_read(UC_ARM_REG_PC) - self.block_address)
        reading = kind == UC_MEM_READ
        index = self.codec.index
        if reading and index == self.rail_end and index in self.stop_at:
            elapsed = now - self.stop_at[index]
            if address in (MUTE_INPUT, CODEC_INPUT) and elapsed < self.delays[index]:
                self.rail_pad_checks.add(address)
        routed = (address in ROUTED_MMIO
                  or address in (MUTE_DIR, MUTE_MUX) and self.sample_start <= index <= self.sample_end)
        if routed:
            check(size == 4 and cpu.reg_read(UC_ARM_REG_PRIMASK) == 1,
                  f"invalid AMP routed MMIO at {address:#x}")
            check(len(self.edges) == 4 and self.sample_start <= index <= self.sample_end,
                  f"routed MMIO outside AMP clock window at {address:#x}")
            if not self.tx_reads:
                check(index == self.sample_start and index in self.stop_at,
                      "routed guard preceded the ASP power readback")
            if reading:
                result = RxRegisters.read_tx(self, address, now)
                cpu.mem_write(address, struct.pack("<I", result))
            else:
                if address == TXDR:
                    check(value == 0 or index == self.burst_edge, "unexpected AMP TX word")
                self.write_tx(address, value)
            self.last_access = address, reading
            return

        if address == CODEC_DIR and not reading and value != self.values[address]:
            if index in self.delays and self.values[CODEC_DATA] & POWER:
                minimum = self.delays[index]
                elapsed = now - self.stop_at[index]
                check(elapsed >= minimum, f"AMP guard at codec edge {index}: {elapsed} NOPs, expected {minimum}")
            if index == self.rail_end:
                check(self.rail_pad_checks == {MUTE_INPUT, CODEC_INPUT},
                      "rail pads were not checked before the AMP wait")
                self.check_sampled((MUTE_INPUT, CODEC_INPUT),
                                   since=self.stop_at[index] + self.delays[index])
            if self.sample_start <= index < self.sample_end:
                check(self.active and self.last_active_poll is not None
                      and now - self.last_active_poll <= 3 * STEP,
                      "AMP codec edge without active serviced TX")
            elif index == self.sample_end:
                self.check_tx_restored()

        super().access(cpu, kind, address, size, value, user)

    def check_tx_restored(self):
        check(self.stopped and self.tx[XFER] == self.level == 0
              and self.clear_count == self.txui_clears == 2 and self.clear_checked,
              "AMP TX stop, FIFO clear, or TXUI cleanup incomplete")
        check(self.touched == self.restored <= self.restore_reads
              and all(self.tx[address] == self.original[address] for address in self.touched),
              "AMP clocks or routed pads were left changed")

    def finish_powered(self):
        self.codec.finish()
        self.check_tx_restored()

    def finish(self):
        super().finish()
        if self.burst_edge is not None:
            start = next((i for i, w in enumerate(self.tx_words) if w), 0) - 2
            expected = []
            for n in range(96000):
                sample = round(math.sin(math.tau * (n % 48) / 48) * 2**20)
                expected.extend([(sample * min(n, 96000 - n, 512)) & 0xFFFFFFFF] * 2)
            end = start + len(expected)
            check(start >= 32 and start % 2 == 0 and self.tx_words[start:end] == expected
                  and len(self.tx_words) >= end + 32 and not any(self.tx_words[end:]),
                  "wrong stereo scope envelope, duration, amplitude, or zero tail")
            return
        check(self.prefill and self.refilled and not any(self.tx_words)
              and len(self.tx_words) % 2 == 0, "AMP TX was not serviced with silent stereo pairs")
