"""Verify the Live menu's one-shot supply-only rail proof offline in Unicorn."""

import argparse
from bisect import bisect_left
from pathlib import Path
import struct
import subprocess

from elftools.common.exceptions import ELFError

from id_verify import IdCodec, waveform
from live_rx_verify import AUDIO_MMIO, DAC_ID, RxBoard, StreamingRxRegisters
from live_sustain_verify import COMPLETE, FAILED, IDLE, QUEUED, SustainedRxRegisters
from live_verify import Live, PAGE, TOP, load_image, reference
from rx_cases import cases
from tx_verify import I2S
from wake_verify import (
    CODEC_DATA, CODEC_DIR, CODEC_INPUT, CODEC_MUX, CODEC_REGS, GUARDS,
    MUTE, MUTE_DATA, MUTE_DIR, MUTE_INPUT, POWER,
    UC_ARM_REG_PC, UC_ARM_REG_PRIMASK, UC_MEM_READ, check,
)

STATUS, START = range(2)
TOKEN = b"EchoLab Rail"
POWER_REGISTER, PDN_HP = 0x020000, 0x10


PIN_SEQUENCE = (
    (MUTE_DIR, MUTE, MUTE, 0),
    (CODEC_DIR, POWER, POWER, 0),
    (CODEC_DATA, POWER, POWER, 400 * 256),
    (MUTE_DATA, MUTE, MUTE, 4096 * 256),
    (MUTE_DATA, MUTE, 0, 4096 * 256),
    (CODEC_DATA, POWER, 0, 4096 * 256),
    (CODEC_DIR, POWER, 0, 400 * 256),
    (MUTE_DIR, MUTE, 0, 0),
)
CLEANUP_READS = {MUTE_DATA, MUTE_DIR, MUTE_INPUT, CODEC_DATA, CODEC_DIR, CODEC_INPUT}
# A tuple encodes written bytes. Integers are the DAC's read responses.
TRANSCRIPT = (
    (0x010000, 0x43), (0x010001, 0x13), (0x010002, 0x10),
    (0x020000, 0xFE), (0x090001, 0x78), (0x090002, 0x78), (0x090003, 0xA8),
    (0x090003, (0xAB,)),
    (0x020000, 0xFE), (0x090001, 0x78), (0x090002, 0x78), (0x090003, 0xAB),
    (0x020000, 0xFE), (0x090003, 0xAB), (0x0B0000, 0x1E), (0x080000, 0x30),
    (0x0B0000, (0x1F,)), (0x0B0000, 0x1F),
    (0x020000, 0xFE), (0x090003, 0xAB), (0x0B0000, 0x1F),
    (0x080000, (0x10,)), (0x080000, 0x10), (0x020000, 0xFE), (0x090003, 0xAB),
    (0x0B0000, (0x1F,)), (0x0B0000, 0x1F),
    (0x020000, 0xFE), (0x090003, 0xAB), (0x0B0000, 0x1F), (0x080000, 0x10),
)
MODE_VERIFIED = 18
PRE_RISE = 25
FAULT_TRANSCRIPT = TRANSCRIPT[:PRE_RISE]
FAULT_ERROR = 8


class RailRegisters(SustainedRxRegisters):
    """Check GPIO transitions against the codec waveform and executed delays."""

    def __init__(self, startup, fault):
        super().__init__(0, (), None)
        self.values.update(startup.values)
        self.initial = self.values.copy()
        self.mapped = True
        self.fault = fault
        self.edges = []
        self.guard_reads = set()
        self.idle_samples = []
        self.cleanup_reads = set()
        self.read_at = {}
        self.last_access = None
        self.fault_sampled = False
        self.done = False

    def install_transcript(self, transcript):
        selectors, data = zip(*transcript, strict=True)
        check(all(isinstance(value, int) and value & PDN_HP
                  for reg, value in transcript if reg == POWER_REGISTER),
              "rail transcript permits headphone power or writes the power register")
        self.codec = IdCodec(self, data, None, None, selectors)
        self.codec.values = self.values
        self.codec.initial_dir = self.values[CODEC_DIR] | POWER
        self.stops = [
            len(waveform(data[:i], None, None, selectors[:i])) - 1
            for i in range(1, len(data) + 1)
        ]
        self.stop_at = {}

    def access(self, cpu, kind, address, size, value, user):
        check(address in GUARDS or address in CODEC_REGS,
              f"rail proof accessed routed TX or an unrelated audio register at {address:#x}")
        check(size == 4 and cpu.reg_read(UC_ARM_REG_PRIMASK) == 1,
              f"invalid rail MMIO at {address:#x}")
        self.nops = self.previous_nops + bisect_left(
            self.block_nops, cpu.reg_read(UC_ARM_REG_PC) - self.block_address)
        reading = kind == UC_MEM_READ
        if reading:
            self.guard_reads.add(address)
            self.read_at[address] = self.nops
            if address == CODEC_INPUT and not self.edges:
                self.idle_samples.append(self.nops)

        if self.values[CODEC_DATA] & POWER and address in CODEC_REGS and (
                reading or address == CODEC_DIR and (value ^ self.values[CODEC_DIR]) & POWER == 0):
            index = self.codec.index
            if not reading and value != self.values[CODEC_DIR]:
                check(self.last_access == (CODEC_DIR, True), "codec write lacked a fresh read")
                if index == 0:
                    self.check_sampled((MUTE_INPUT, CODEC_INPUT), 4096 * 256)
                if index == self.stops[MODE_VERIFIED - 1]:
                    check(self.nops - self.stop_at[index] >= 2048 * 256,
                          "codec mode readback guard was shorter than 2048 delay iterations")
                if index >= self.stops[PRE_RISE - 1]:
                    check(len(self.edges) == 4, "post-rise transfer outside the high-pin phase")
                    if index == self.stops[PRE_RISE - 1]:
                        self.check_sampled((MUTE_INPUT, CODEC_INPUT), 4096 * 256)
            self.codec.access(cpu, kind, address, value)
            edge = self.codec.edges[self.codec.index]
            if self.codec.index in self.stops and edge.reads and edge.release_checked:
                self.stop_at.setdefault(self.codec.index, self.nops)
        elif reading:
            value = self.values[address]
            if address == CODEC_INPUT:
                value = (value & ~POWER) | (self.values[CODEC_DATA] & self.values[CODEC_DIR] & POWER)
            if address == MUTE_INPUT:
                value = (value & ~MUTE) | (self.values[MUTE_DATA] & self.values[MUTE_DIR] & MUTE)
                if self.fault and len(self.edges) == 4:
                    check(self.nops - self.edges[-1] >= 4096 * 256,
                          "post-rise fault sampled before the high-pin settling delay")
                    value &= ~MUTE
                    self.fault_sampled = True
            cpu.mem_write(address, struct.pack("<I", value))
        else:
            self.write_pin(address, value)

        self.last_access = address, reading
        if len(self.edges) == len(PIN_SEQUENCE) and reading:
            self.cleanup_reads.add(address)
            self.done = CLEANUP_READS <= self.cleanup_reads

    def check_sampled(self, addresses, delay=0, *, since=None):
        threshold = (self.edges[-1] if since is None else since) + delay
        for address in addresses:
            check(self.read_at.get(address, -1) >= threshold,
                  f"missing or premature rail readback at {address:#x}")

    def write_pin(self, address, value):
        phase = len(self.edges)
        check(phase < len(PIN_SEQUENCE), f"extra rail pin write at {address:#x}")
        expected, mask, bits, delay = PIN_SEQUENCE[phase]
        check(address == expected and value == (self.values[address] & ~mask) | bits,
              f"rail pin write {phase + 1}: unexpected {address:#x} <- {value:#x}")
        check(self.last_access == (address, True), f"rail write at {address:#x} lacked a fresh read")
        if phase:
            check(self.nops - self.edges[-1] >= delay, f"rail pin write {phase + 1} was too early")
        if phase == 0:
            check(GUARDS.keys() | set(CODEC_REGS) <= self.guard_reads,
                  "rail proof claimed pins before the wake guards")
            check(len(self.idle_samples) >= 2 and self.idle_samples[1] - self.idle_samples[0] >= 256,
                  "rail proof claimed pins without a delayed bus idle recheck")
        elif phase == 2:
            self.check_sampled((MUTE_DIR, CODEC_DIR, MUTE_INPUT, CODEC_INPUT), 400 * 256)
        elif phase == 3:
            boundary = self.stops[PRE_RISE - 1]
            check(self.codec.index == boundary and boundary in self.stop_at,
                  "external pin rose before the mode, mute and power checks completed")
            self.check_sampled((MUTE_INPUT, CODEC_INPUT), since=self.stop_at[boundary])
        elif phase == 4:
            self.finish_powered()
        elif phase == 5:
            self.check_sampled((MUTE_INPUT, CODEC_INPUT), 4096 * 256)
        self.values[address] = value
        self.edges.append(self.nops)

    def finish_powered(self):
        self.codec.finish()
        check(self.fault_sampled == self.fault, "expected post-rise pad fault was not sampled")
        self.check_sampled((MUTE_INPUT, CODEC_INPUT), 4096 * 256)
        if not self.fault:
            self.check_sampled((MUTE_INPUT, CODEC_INPUT), since=self.stop_at[self.codec.index])

    def finish(self):
        check(self.done and all(self.values[address] == self.initial[address]
                                for address in (*CLEANUP_READS, CODEC_MUX)),
              "rail cleanup failed to restore both pins low and preserve unrelated bits")


class RailBoard(RxBoard):
    def __init__(self, image, status, transactions, fault):
        self.rail = None
        self.pending_rail = None
        super().__init__(image, False, StreamingRxRegisters(status, transactions, fault))

    def wait(self, condition, description, *, steps=2000, instructions=1024):
        def ready():
            if self.rail is not None and not self.rail.done:
                self.rail.end_slice(self.entry & ~1)
            return condition()

        super().wait(ready, description, steps=steps, instructions=instructions)

    def access(self, cpu, kind, address, size, value, user):
        if (self.menu_started and self.pending_rail is not None
                and address == CODEC_MUX and kind == UC_MEM_READ):
            self.rail, self.pending_rail = self.pending_rail, None
            self.attach_rx(self.rail)

        if self.rail is not None and not self.rail.done:
            if address in AUDIO_MMIO or I2S <= address < I2S + PAGE:
                self.rail.access(cpu, kind, address, size, value, user)
                if self.rail.done:
                    self.rail.finish()
                    self.cpu.hook_del(self.rx_hook)
                return

        super().access(cpu, kind, address, size, value, user)


def rail(live, command, *, payload=b"", reply_opcode=0x88):
    result = live.exchange(0x08, reply_opcode, bytes((command,)) + payload)
    if reply_opcode == 0xFF:
        check(not any(result), f"invalid Error payload: {result.hex()}")
        return None
    state, error = result[:2]
    check(not any(result[2:]), f"invalid rail reply padding: {result.hex()}")
    return state, error


def quiet(board, description):
    # Allow more than the queued Start delay. RxBoard's post-boot MMIO
    # checks reject a rail run whenever no transcript is armed.
    target = board.ticks + 510
    board.wait(lambda: board.ticks >= target, description)
    check(not board.reset_writes, "rail request initiated a reset")


def boot(image, rx_host, *, read_status=rail, watermark=False):
    status, transactions, result, fault = next(case[1:] for case in cases() if case[0] == "no flags")
    board = RailBoard(image, status, transactions, fault)
    if watermark:
        board.cpu.mem_write(TOP - PAGE, b"\xa5" * PAGE)
    board.wait(lambda: board.menu_started, "100 ms RX proof before menu startup",
               steps=1, instructions=16_000_000)
    board.enumerate()
    board.wait(lambda: board.panel.acks_read == 1, "OLED startup")
    live = Live(board, dac_id=DAC_ID)
    revision = live.frame(False, reference(rx_host, *map(str, (status, *result))))
    live.diagnostics(False, revision, 0)
    check(read_status(live, STATUS) == (IDLE, 0), "one-shot proof was not idle at boot")
    return live, revision


def run_rail(live, *, fault=False):
    board = live.board
    model = RailRegisters(board.rx, fault)
    model.install_transcript(FAULT_TRANSCRIPT if fault else TRANSCRIPT)
    board.pending_rail = model
    check(rail(live, START, payload=TOKEN) == (QUEUED, 0), "Start did not queue the rail proof")
    board.wait(lambda: model.done, "rail GPIO and codec cleanup", steps=3000, instructions=8192)
    expected = (FAILED, FAULT_ERROR) if fault else (COMPLETE, 0)
    check(rail(live, STATUS) == expected, f"rail proof did not reach terminal result {expected}")
    return expected


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path, help="thumbv7m-none-eabi menu ELF")
    parser.add_argument("host", type=Path, help="native menu renderer")
    parser.add_argument("rx_host", type=Path, help="native hello --features rxproof renderer")
    args = parser.parse_args()
    image = load_image(args.elf)
    live, revision = boot(image, args.rx_host)
    print("Startup: verified the 100 ms PCM proof, Live framebuffer and idle rail status", flush=True)

    rail(live, START, payload=b"EchoLab RaiL", reply_opcode=0xFF)
    rail(live, START, payload=TOKEN + b"\x01", reply_opcode=0xFF)
    quiet(live.board, "invalid rail Start grace period")
    check(rail(live, STATUS) == (IDLE, 0), "invalid Start changed rail state")
    print("Start validation: rejected a wrong token and nonzero padding", flush=True)

    result = run_rail(live)
    check(rail(live, START, payload=TOKEN) == result, "duplicate Start changed rail state")
    quiet(live.board, "duplicate rail Start grace period")
    check(rail(live, STATUS) == result, "duplicate Start requeued the rail proof")
    live.input(b"\x01" + struct.pack("<i", 1))
    notes = live.frame(False, reference(args.host, "right"), after=revision)
    live.diagnostics(False, notes, 1)
    print("Success: verified mode guard, pin timing, powered-down HP, zero TX, cleanup and duplicate rejection",
          flush=True)

    live, revision = boot(image, args.rx_host)
    run_rail(live, fault=True)
    live.diagnostics(False, revision, 0)
    print("Post-rise failure: verified powered-down HP, zero TX and both pins low after cleanup", flush=True)


if __name__ == "__main__":
    try:
        main()
    except (ELFError, OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"verification failed: {error}") from error
