"""Verify the muted 64 KiB buffered Live menu offline in Unicorn."""

import argparse
from pathlib import Path
import struct
import subprocess

from elftools.common.exceptions import ELFError
from unicorn import UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE, UC_MEM_READ

from live_rx_verify import AUDIO_MMIO, DAC_ID, trunc_div
from live_size_verify import RAM, map_scratch
from live_sustain_verify import (
    COMPLETE, FADE_FRAMES, FULL_FRAMES, IDLE, QUEUED, RUNNING, START, STATUS,
    STOP, STOPPING, SustainBoard, SustainedRxRegisters, muted,
)
from live_verify import (
    CURRENT, GPIO2, PAGE, REVERSE_BITS, TOP, Board, Live, load_image, reference, verify_loader,
)
from rx_cases import cases
from tx_verify import DEPTH
from wake_verify import check

BLOCK_BYTES = 128 * 2 * 4
BUFFER_BYTES = 2 * BLOCK_BYTES
METRICS = struct.Struct("<4s14I")
MATRIX_REPORT = struct.Struct("<4sIII")
MATRIX_FRAMES = {1: 72_528, 2: 72_000}
STEREO_FRAME = struct.Struct("<ii")
METRIC_NAMES = (
    "frames", "blocks", "max_slice_ticks", "max_refill_ticks", "min_fifo_words",
    "fifo_underruns", "queue_underruns", "stop_ticks", "stack_bytes", "polls",
    "inputs", "oled_bytes", "max_poll_gap_ticks", "clock_hz",
)


class BufferBoard(SustainBoard):
    menu_pin_sample = False

    def access(self, cpu, kind, address, size, value, user):
        if self.sustaining and self.rx.active:
            if address == CURRENT and kind == UC_MEM_READ:
                self.menu_pin_sample = True
            if address == GPIO2 and kind == UC_MEM_READ and self.menu_pin_sample:
                # GPIO2 is shared with the codec bus. The Live callback
                # advances its clock before sampling the menu's inputs.
                self.menu_pin_sample = False
                Board.access(self, cpu, kind, address, size, value, user)
                return
            if address in AUDIO_MMIO:
                self.menu_pin_sample = False
        super().access(cpu, kind, address, size, value, user)


class MatrixRegisters(SustainedRxRegisters):
    def verify_burst(self):
        self.output_words = self.capture_burst()


class MatrixBoard(BufferBoard):
    sustained_registers = MatrixRegisters


def matrix_report(live, selection=0):
    reply = live.exchange(14, 0x8E, bytes((selection,)))
    magic, plan, frames, output_hash = MATRIX_REPORT.unpack_from(reply)
    check(magic == b"MAT1" and not any(reply[MATRIX_REPORT.size:]),
          f"invalid matrix report {reply.hex()}")
    return plan, frames, output_hash


def fixture_pcm(fixture, plan):
    pcm = subprocess.check_output([fixture, str(plan)])
    expected_bytes = MATRIX_FRAMES[plan] * STEREO_FRAME.size
    check(len(pcm) == expected_bytes,
          f"matrix fixture {plan} returned {len(pcm)} bytes, expected {expected_bytes}")
    return pcm


def verify_matrix_output(live, plan, pcm, frames, stopped_at):
    output_hash = 0x811C9DC5
    words = live.board.rx.output_words
    for frame, samples in enumerate(STEREO_FRAME.iter_unpack(pcm[:frames * STEREO_FRAME.size])):
        for channel, sample in enumerate(samples):
            if stopped_at is not None and frame >= stopped_at:
                gain = FADE_FRAMES - 1 - (frame - stopped_at)
                sample = trunc_div(sample * gain, FADE_FRAMES)
            expected = sample & 0xFFFFFFFF
            actual = words[2 * frame + channel]
            check(actual == expected,
                  f"matrix {plan} TX differs at frame {frame}, channel {'LR'[channel]}: "
                  f"observed {actual:#010x}, expected {expected:#010x}")
            output_hash = ((output_hash ^ expected) * 0x01000193) & 0xFFFFFFFF
    report = matrix_report(live)
    check(report == (plan, MATRIX_FRAMES[plan], output_hash),
          f"matrix {plan} terminal report {report}, expected hash {output_hash:#010x}")
    print(f"Matrix {plan}: verified {frames} stereo TX frames and hash {output_hash:#010x}",
          flush=True)


def metrics(live):
    magic, *values = METRICS.unpack(live.exchange(0x0D, 0x8D))
    check(magic == b"BUF1", f"invalid buffer metrics signature {magic!r}")
    return dict(zip(METRIC_NAMES, values, strict=True))


def track_buffers(board):
    # Install after boot so the RX64 scratch test cannot satisfy this check.
    reads = bytearray(BUFFER_BYTES)
    writes = bytearray(BUFFER_BYTES)

    def access(cpu, kind, address, size, value, user):
        offset = address - TOP
        check(offset + size <= BUFFER_BYTES,
              f"unexpected scratch access at {address:#010x} ({size} bytes)")
        seen = reads if kind == UC_MEM_READ else writes
        seen[offset:offset + size] = b"\x01" * size

    hook = board.cpu.hook_add(UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, access,
                             begin=TOP, end=TOP + RAM - 1)
    return hook, reads, writes


def mirror(live, oled_healthy, *, after=None):
    for _ in range(128):
        revision = live.status(oled_healthy)
        if revision != after:
            break
    else:
        raise ValueError(f"mirror did not advance past revision {after}")

    pixels = bytearray()
    for index in range(16):
        page = live.exchange(3, 0x83, bytes((index,)))
        check(struct.unpack_from("<IB", page) == (revision, index) and not any(page[37:]),
              f"incoherent mirror page {index} at revision {revision}")
        pixels.extend(page[5:37])
    check(live.status(oled_healthy) == revision, "mirror revision changed during read")
    return revision, bytes(pixels)


def exercise_live(live, startup, first_packet):
    board = live.board
    oled_healthy = board.panel.ack
    board.wheel_right()
    check(board.rx.active, "wheel sampled outside TX")
    for inputs, event in enumerate((struct.pack("<Bi", 1, 1), b"\x02", b"\x03"), 1):
        live.input(event)
        revision, pixels = mirror(live, oled_healthy)
        check(pixels == startup, "in-flight snapshot was mutated")
        live.diagnostics(oled_healthy, revision, inputs)
        state, frames = muted(live, STATUS)
        check(state == RUNNING and frames > 0 and board.rx.active,
              f"Live input {event.hex()} or its mirror read outlasted playback")

    if oled_healthy:
        rotated = startup[::-1].translate(REVERSE_BITS)

        def displayed():
            pixels = b"".join(packet[2:] for packet in board.panel.packets[first_packet:]
                              if packet.startswith(b"\x78\x40"))
            return pixels == rotated

        board.wait(lambda: displayed() or not board.rx.active, "OLED redraw during buffered TX",
                   steps=3000, instructions=8192)
        check(board.rx.active and displayed(), "in-flight OLED pixels differ from the USB mirror")


def run_proof(live, startup, *, early_stop, matrix=None):
    board = live.board
    full_frames = FULL_FRAMES
    if matrix is not None:
        plan, pcm = matrix
        full_frames = MATRIX_FRAMES[plan]
        for invalid in (b"\x03", b"\x01\x01"):
            check(not any(live.exchange(14, 0xFF, invalid)), "accepted malformed matrix selector")
        selected = matrix_report(live, plan)
        check(selected[:2] == (plan, full_frames) and matrix_report(live) == selected,
              f"matrix {plan} selection did not report {full_frames} frames: {selected}")
    first_packet = len(board.panel.packets)
    board.pending_proof = board.proof_args
    check(muted(live, START) == (QUEUED, 0), "Start did not queue a fresh proof")
    board.wait(lambda: board.sustaining and board.rx.frames_written >= 512,
               "buffered PCM reaching 512 frames", steps=3000, instructions=8192)
    state, first = muted(live, STATUS)
    check(state == RUNNING and 0 < first < full_frames and board.rx.active,
          f"first in-flight Status returned state {state}, {first} frames")
    if matrix is not None:
        check(matrix_report(live, 3 - plan)[:2] == (plan, full_frames),
              "active plan changed before teardown")
    exercise_live(live, startup, first_packet)
    state, second = muted(live, STATUS)
    check(state == RUNNING and first < second < full_frames and board.rx.active,
          f"in-flight Status returned state {state}, {second} frames after {first}")

    stopped_at = None
    if early_stop:
        state, stopped_at = muted(live, STOP)
        check(state == STOPPING and second <= stopped_at < full_frames - FADE_FRAMES,
              f"early Stop returned state {state}, {stopped_at} frames")
        expected_frames = stopped_at + FADE_FRAMES
    else:
        expected_frames = full_frames

    board.wait(lambda: not board.sustaining, "wake, codec and I²S cleanup",
               steps=2048, instructions=100_000)
    state, frames = muted(live, STATUS)
    check(state == COMPLETE and frames == board.rx.frames == expected_frames,
          f"terminal state {state}, reported {frames}, captured {board.rx.frames}, "
          f"expected {expected_frames} frames")
    check(muted(live, STOP) == (COMPLETE, frames) and muted(live, STATUS) == (COMPLETE, frames),
          "Stop after completion changed the terminal report")
    report = metrics(live)
    check(report["frames"] == frames and report["blocks"] >= 2,
          f"invalid frame or block count in buffer metrics {report}")
    check(report["fifo_underruns"] == report["queue_underruns"] == 0,
          f"buffer metrics reported underruns {report}")
    check(report["polls"] > 0 and report["inputs"] == 3
          and bool(report["oled_bytes"]) == board.panel.ack,
          f"buffer metrics disagree with in-flight Live traffic {report}")
    check(0 < report["min_fifo_words"] <= DEPTH and 0 < report["stack_bytes"] < PAGE
          and report["clock_hz"] == 48_000_000, f"invalid buffer metric fields {report}")
    if matrix is not None:
        verify_matrix_output(live, plan, pcm, frames, stopped_at)
    fade = " with fade" if early_stop or matrix is None else ""
    print(("Early Stop" if early_stop else "Timed completion")
          + f" with OLED {'ACK' if board.panel.ack else 'NACK'}: "
          f"{frames} stereo frames{fade}, full cleanup", flush=True)
    print("Buffer metrics (emulated): "
          + ", ".join(f"{name}={value}" for name, value in report.items()), flush=True)


def verify(image, host_hello, *, oled_healthy, matrix=None):
    status, transactions, result, fault = next(case[1:] for case in cases() if case[0] == "no flags")
    board_type = BufferBoard if matrix is None else MatrixBoard
    board = board_type(image, status, transactions, fault, gain=False)
    board.panel.ack = oled_healthy
    map_scratch(board)
    check(len(image[0]) == 65536, "expected the full 64 KiB RX span")
    board.wait(lambda: board.menu_started, "100 ms muted RX startup",
               steps=1, instructions=16_000_000)
    board.enumerate()
    board.wait(lambda: len(board.panel.packets) >= (43 if oled_healthy else 1), "OLED startup",
               instructions=8192)
    check(board.cpu.mem_read(TOP, RAM) == bytes(RAM), "RX64 scratch proof did not clear RAM")
    live = Live(board, dac_id=DAC_ID)
    startup = reference(host_hello, *map(str, (status, *result)))
    revision = live.frame(oled_healthy, startup)
    live.diagnostics(oled_healthy, revision, 0)
    check(muted(live, STATUS) == (IDLE, 0), "muted proof ran without Start")
    check(not any(live.exchange(0x0D, 0xFF, b"\x01")), "accepted malformed buffer metrics request")

    hook, reads, writes = track_buffers(board)
    run_proof(live, startup, early_stop=not oled_healthy, matrix=matrix)
    board.cpu.hook_del(hook)
    for block in range(2):
        start = block * BLOCK_BYTES
        end = start + BLOCK_BYTES
        check(all(reads[start:end]) and all(writes[start:end]),
              f"scratch block at {TOP + start:#010x} was not fully written and read")
    check(board.cpu.mem_read(TOP + BUFFER_BYTES, RAM - BUFFER_BYTES) == bytes(RAM - BUFFER_BYTES),
          "buffered run modified scratch outside its two blocks")
    revision, pixels = mirror(live, oled_healthy, after=revision)
    expected = reference(host_hello.with_name("menu"), "right", "right", "select", "back")
    check(pixels == expected, "GPIO and Live wheel/buttons did not update the menu")
    live.diagnostics(oled_healthy, revision, 3)
    if not oled_healthy:
        check(board.panel.packets == [b"\x78"] and board.panel.bits is None
              and board.panel.acks_read == 1, "unexpected OLED traffic after the address NACK")
        verify_loader(live, revision, 3)

    stack = len(board.cpu.mem_read(TOP - PAGE, PAGE).lstrip(b"\xa5"))
    check(0 < stack < PAGE, "stack watermark absent or exhausted")
    print(f"Scratch: two {BLOCK_BYTES}-byte blocks used. Stack: {stack}/{PAGE} bytes touched.",
          flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--matrix", type=Path, metavar="FIXTURE_PATH",
                        help="verify live-matrix64 using a native stereo PCM fixture executable")
    parser.add_argument("elf", type=Path, help="thumbv7m-none-eabi live-buffer64 or live-matrix64 menu ELF")
    parser.add_argument("host_hello", type=Path, help="native hello --features rxproof renderer")
    args = parser.parse_args()
    image = load_image(args.elf, profile="menu64")
    if args.matrix is None:
        for oled_healthy in (False, True):
            verify(image, args.host_hello, oled_healthy=oled_healthy)
    else:
        fixture = args.matrix.resolve()
        for plan in MATRIX_FRAMES:
            pcm = fixture_pcm(fixture, plan)
            for oled_healthy in (True, False):
                verify(image, args.host_hello, oled_healthy=oled_healthy, matrix=(plan, pcm))


if __name__ == "__main__":
    try:
        main()
    except (ELFError, OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"verification failed: {error}") from error
