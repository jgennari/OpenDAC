"""Verify the menu's USB-controlled muted sustain proof offline in Unicorn."""

import argparse
from bisect import bisect_left
from pathlib import Path
import struct
import subprocess

from elftools.common.exceptions import ELFError

from ack_verify import Codec
from live_rx_verify import AUDIO_MMIO, DAC_ID, RxBoard, StreamingRxRegisters, stream_words
from live_verify import PAGE, TOP, Live, load_image, reference, verify_loader
from load_verify import MUTE as MUTE_TRANSCRIPT
from rx_cases import cases
from wake_verify import (
    CODEC_DATA, CODEC_DIR, CODEC_MUX, HOLD, MUTE, MUTE_DATA, MUTE_DIR, POWER, SEQUENCE,
    UC_MEM_READ, check,
)

STATUS, START, STOP = range(3)
IDLE, QUEUED, RUNNING, STOPPING, COMPLETE, FAILED = range(6)
FULL_FRAMES = 144_000
FADE_FRAMES = 480
STARTUP_FRAMES = 4800
# CS43131 PCM volume steps are 0.5 dB below 0x00, so 0x78 is -60 dB.
GAIN = ((0x090001, (0x84,)), (0x090002, (0x80,)),
        (0x090001, 0x84), (0x090002, 0x80), (0x090003, 0xAB), (0x020000, 0xFE),
        (0x090001, (0x78,)), (0x090002, (0x78,)),
        (0x090001, 0x78), (0x090002, 0x78), (0x090003, 0xAB), (0x020000, 0xFE))
GAIN_MISMATCH_ERROR = 37
STAGE = ((0x020000, 0xFE), (0x090003, 0xAB), (0x0B0000, 0x1E), (0x080000, 0x30),
         (0x0B0000, (0x1F,)), (0x0B0000, 0x1F), (0x020000, 0xFE), (0x090003, 0xAB),
         (0x0B0000, 0x1F), (0x080000, (0x10,)), (0x080000, 0x10),
         (0x020000, 0xFE), (0x090003, 0xAB))


class SustainedRxRegisters(StreamingRxRegisters):
    block_end = 0

    def block(self, cpu, address, size, user):
        super().block(cpu, address, size, user)
        self.block_end = address + size

    def end_slice(self, pc):
        # The next emu_start reports the unexecuted tail as a new block.
        # Count only the NOPs already executed in the interrupted block.
        if self.block_address <= pc < self.block_end:
            count = bisect_left(self.block_nops, pc - self.block_address)
            self.block_nops = self.block_nops[:count]

    def capture_burst(self):
        start, stop = self.burst_start, self.burst_end
        check(start is not None and stop is not None and self.prefill <= start < stop
              and start % 2 == stop % 2 == len(self.tx_words) % 2 == 0,
              "sustained PCM burst is missing or lacks stereo alignment")
        end = stop - 32
        self.frames = (end - start) // 2
        check(FADE_FRAMES <= self.frames <= FULL_FRAMES,
              f"unexpected sustained PCM length: {self.frames} frames")
        check(not any(self.tx_words[:start]) and not any(self.tx_words[end:]),
              "nonzero PCM outside the sustained burst and fade")
        return self.tx_words[start:end]

    def verify_burst(self):
        actual = self.capture_burst()
        expected = stream_words(self.frames)
        if actual != expected:
            mismatch = next(i for i, (a, b) in enumerate(zip(actual, expected)) if a != b)
            raise ValueError(f"sustained PCM differs at frame {mismatch // 2}: "
                             f"observed {actual[mismatch]:#x}, expected {expected[mismatch]:#x}")

    @property
    def frames_written(self):
        return (len(self.tx_words) - self.burst_start) // 2 if self.burst_start is not None else 0


class SustainBoard(RxBoard):
    sustained_registers = SustainedRxRegisters

    def __init__(self, image, status, transactions, fault, *, gain, observe=False, stage=False):
        # Exercise both retained mute and a return to reset defaults on wake.
        already_muted = MUTE_TRANSCRIPT[:6] + (MUTE_TRANSCRIPT[-1],)
        setup = (GAIN if gain else ()) + (STAGE if stage else ()) + transactions[len(MUTE_TRANSCRIPT):]
        reentry = already_muted + setup
        self.proof_args = status, reentry, fault
        # The gain guard returns as soon as channel A reads back incorrectly.
        self.gain_mismatch_args = status, already_muted + GAIN[:3] + ((0x090002, 0x78),), fault
        self.observe = observe
        self.low = None
        self.reset_args = status, MUTE_TRANSCRIPT + setup, fault
        self.stage_mismatch_args = status, already_muted + GAIN + STAGE[:5] + ((0x0B0000, 0x1E),), fault
        self.pending_proof = None
        self.sustaining = False
        super().__init__(image, False, StreamingRxRegisters(status, transactions, fault))

    def wait(self, condition, description, *, steps=2000, instructions=1024):
        if self.pending_proof is not None or self.sustaining:
            # Start's EP0 status handshake can overlap the codec wake.
            instructions = max(instructions, 8192)
        def ready():
            if self.sustaining:
                self.rx.end_slice(self.entry & ~1)
            return condition()

        super().wait(ready, description, steps=steps, instructions=instructions)

    def access(self, cpu, kind, address, size, value, user):
        if self.pending_proof is not None and address == CODEC_MUX and kind == UC_MEM_READ:
            status, tx, fault = self.pending_proof
            if self.observe:
                self.low_nack = self.pending_proof is self.reset_args
                ctrl, slot = (0xA8, 14) if self.low_nack else (0xAB, 15)
                self.snapshot = bytes([1, int(not self.low_nack), 0xFE, ctrl, 0x1E, 0x30, slot])
                tx = ((0x020000, 0xFE), (0x090003, ctrl), (0x0B0000, 0x1E),
                      (0x080000, 0x30), (0x05000B, slot)) + tx
            rx = self.sustained_registers(status, tx, fault)
            # Reset the transcript and per-run counters, carrying the register
            # state from startup or the preceding run into the next wake.
            rx.values.update(self.rx.values)
            rx.tx.update(self.rx.tx)
            rx.original = rx.tx.copy()
            rx.mapped = True  # The startup proof already mapped I²S.
            self.attach_rx(rx)
            self.pending_proof = None
            self.sustaining = True
        if self.sustaining and address in AUDIO_MMIO:
            if self.observe and self.rx.phase == 2:
                if address == CODEC_MUX:
                    check(self.low is None and not self.rx.values[CODEC_DATA] & POWER,
                          "unexpected low-pin address probe")
                    initial = {r: self.rx.values[r] for r in (CODEC_DATA, CODEC_DIR, CODEC_MUX)}
                    self.low = Codec(int(self.low_nack), initial)
                if self.low is not None:
                    if address != CODEC_DATA or kind == UC_MEM_READ:
                        self.low.access(cpu, kind, address, value)
                        if address == CODEC_DATA:
                            self.rx.last = address
                        return
                    self.low.finish()
                    self.low = None
            self.audio_access(cpu, kind, address, size, value, user)
            if address == MUTE_DIR and kind == UC_MEM_READ and self.rx.phase == len(SEQUENCE):
                self.finish_rx()
                values = self.rx.values
                check(not (values[CODEC_DATA] & POWER or values[CODEC_DIR] & POWER
                           or values[MUTE_DIR] & MUTE or values[MUTE_DATA] & MUTE)
                      and values[CODEC_DATA] & HOLD and values[CODEC_DIR] & HOLD,
                      "wake teardown left a claimed pin or changed power hold")
                self.sustaining = False
            return
        super().access(cpu, kind, address, size, value, user)


def muted(live, command, *, expected_error=0):
    payload = bytes((command,)) + (b"EchoLab Muted" if command == START else b"")
    reply = live.exchange(0x06, 0x86, payload)
    state, error, frames, flags = struct.unpack_from("<BBI4s", reply)
    check(error == expected_error and flags == bytes(4) and not any(reply[10:]),
          f"invalid muted proof status: {reply.hex()}")
    return state, frames


def run_proof(live, *, stop_after=None):
    board = live.board
    board.pending_proof = board.reset_args if board.observe and stop_after == 5000 else board.proof_args
    check(muted(live, START) == (QUEUED, 0), "Start did not queue a fresh proof")
    first_poll = stop_after if stop_after is not None else 5000
    board.wait(lambda: board.sustaining and board.rx.frames_written >= first_poll,
               f"PCM reaching {first_poll} frames", steps=3000, instructions=8192)
    state, first = muted(live, STATUS)
    check(state == RUNNING and STARTUP_FRAMES < first < FULL_FRAMES and board.rx.active,
          f"first in-flight Status returned state {state}, {first} frames")
    board.wait(lambda: board.rx.frames_written >= first + 512,
               "sustained PCM progress", steps=400, instructions=8192)
    state, second = muted(live, STATUS)
    check(state == RUNNING and first < second < FULL_FRAMES and board.rx.active,
          f"second in-flight Status returned state {state}, {second} frames after {first}")
    if stop_after is not None:
        state, stopped_at = muted(live, STOP)
        check(state == STOPPING and second <= stopped_at < FULL_FRAMES - FADE_FRAMES,
              f"early Stop returned state {state}, {stopped_at} frames")

    board.wait(lambda: not board.sustaining, "wake, codec and I²S cleanup",
               steps=2048, instructions=100_000)
    state, frames = muted(live, STATUS)
    check(state == COMPLETE and frames == board.rx.frames,
          f"terminal state {state} and {frames} frames disagree with captured {board.rx.frames}")
    check(muted(live, STOP) == (COMPLETE, frames) and muted(live, STATUS) == (COMPLETE, frames),
          "Stop after completion changed the terminal report")
    if board.observe:
        check(live.exchange(7, 0x87) == board.snapshot.ljust(60, b"\0"),
              "wake snapshot differs from sampled pins and registers")
    if stop_after is not None:
        check(stopped_at + FADE_FRAMES == frames,
              f"expected a {FADE_FRAMES}-frame fade at {stopped_at}, finished at {frames}")
        outcome = f"Early Stop at {stopped_at} frames"
    else:
        check(frames == FULL_FRAMES, f"timed proof ended at {frames} frames")
        outcome = "Timed completion"
    print(f"{outcome}: USB progress {first} to {second}, "
          f"{frames} stereo frames with fade, full codec and I²S cleanup", flush=True)


def run_mismatch(live, stage):
    board = live.board
    board.pending_proof = board.stage_mismatch_args if stage else board.gain_mismatch_args
    name = "Class H" if stage else "gain"
    error = 38 if stage else GAIN_MISMATCH_ERROR
    check(muted(live, START) == (QUEUED, 0), "Start did not queue a fresh proof")
    board.wait(lambda: board.pending_proof is None and not board.sustaining,
               f"wake cleanup after {name} mismatch", steps=1200, instructions=8192)
    check(muted(live, STATUS, expected_error=error) == (FAILED, 0),
          f"{name} mismatch did not fail with zero frames")
    check(not (board.rx.tx_reads or board.rx.touched or board.rx.started or board.rx.tx_words
               or board.rx.clear_count or board.rx.txui_clears) and board.rx.tx == board.rx.original,
          f"{name} mismatch touched routed TX")
    check(muted(live, STOP, expected_error=error) == (FAILED, 0),
          f"Stop cleared the {name} mismatch report")
    if board.observe:
        check(not any(live.exchange(7, 0x87)), "failed run published a snapshot")
    print(f"{name} mismatch: rejected readback, zero TX activity, full wake cleanup",
          flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage", action="store_true", help="check Class H and low gain readback")
    parser.add_argument("--observe", action="store_true", help="verify wake observations")
    parser.add_argument("--stock", action="store_true", help="guard recorder RAM during Live")
    parser.add_argument("--gain", action="store_true", help="verify sustained DAC gain staging")
    parser.add_argument("elf", type=Path, help="thumbv7m-none-eabi menu ELF")
    parser.add_argument("host", type=Path, help="native menu renderer")
    parser.add_argument("rx_host", type=Path, help="native hello --features rxproof renderer")
    args = parser.parse_args()
    image = load_image(args.elf)
    status, transactions, result, fault = next(case[1:] for case in cases() if case[0] == "no flags")
    board = SustainBoard(image, status, transactions, fault, gain=args.gain, observe=args.observe, stage=args.stage)
    if not args.stock:
        board.cpu.mem_write(TOP - PAGE, b"\xa5" * PAGE)
    board.wait(lambda: board.menu_started, "100 ms RX proof before menu startup",
               steps=1, instructions=16_000_000)
    if args.stock:
        from unicorn import UC_HOOK_MEM_WRITE

        def clobber(cpu, kind, address, size, value, data):
            raise ValueError(f"Live overwrote stock recorder at {address:#x}")

        check(int.from_bytes(board.cpu.mem_read(0x03003000, 4), "little") == 65,
              "stock recorder missing after startup")
        board.cpu.hook_add(UC_HOOK_MEM_WRITE, clobber, begin=0x03003000, end=0x030032ff)
    board.enumerate()
    board.wait(lambda: board.panel.acks_read == 1, "OLED startup")
    live = Live(board, dac_id=DAC_ID)
    startup = reference(args.rx_host, *map(str, (status, *result)))
    revision = live.frame(False, startup)
    live.diagnostics(False, revision, 0)
    check(muted(live, STATUS) == (IDLE, 0), "muted proof ran without a Start request")
    print("Startup: verified 100 ms muted PCM and the upright Live USB startup frame", flush=True)

    if args.observe:
        check(not any(live.exchange(7, 0x87)), "startup published an observation")
        check(live.exchange(7, 0xFF, b"\x01") is not None, "invalid observation request accepted")
    for stop_after in (5000, 12000):
        run_proof(live, stop_after=stop_after)
        live.diagnostics(False, revision, 0)
    run_proof(live)
    live.diagnostics(False, revision, 0)
    if args.gain:
        print("Gain: verified B/A -66/-64 dB, matched -60 dB writes and mute, power and volume readbacks before RX",
              flush=True)
        run_mismatch(live, args.stage)
        live.diagnostics(False, revision, 0)
    live.input(b"\x01" + struct.pack("<i", 1))
    notes = live.frame(False, reference(args.host, "right"), after=revision)
    live.diagnostics(False, notes, 1)
    print("Menu: Live USB diagnostics, input and framebuffer remain responsive", flush=True)
    verify_loader(live, notes, 1)
    if not args.stock:
        stack = board.cpu.mem_read(TOP - PAGE, PAGE)
        untouched = len(stack) - len(stack.lstrip(b"\xa5"))
        check(0 < untouched < PAGE, "stack watermark absent or exhausted")
        print(f"Stack watermark: {PAGE - untouched} of {PAGE} bytes touched in emulation")


if __name__ == "__main__":
    try:
        main()
    except (ELFError, OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"verification failed: {error}") from error
