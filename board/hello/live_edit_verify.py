"""Verify the muted live-edit64 menu and its stereo TX stream in Unicorn."""

import argparse
from pathlib import Path
import struct
import subprocess
from typing import NamedTuple

from elftools.common.exceptions import ELFError

from live_buffer_verify import MatrixBoard, STEREO_FRAME, exercise_live, metrics, mirror
from live_rx_verify import DAC_ID
from live_size_verify import RAM, map_scratch
from live_sustain_verify import (
    COMPLETE, FADE_FRAMES, IDLE, QUEUED, RUNNING, START, STATUS, STOP, STOPPING, muted,
)
from live_verify import Live, PAGE, TOP, load_image, reference, verify_loader
from rx_cases import cases
from tx_verify import DEPTH
from wake_verify import check

FULL_FRAMES = 96_000
EDIT_REPORT = struct.Struct("<4s6I")
QUERY, EDIT, PAUSE, RESUME = range(4)
PLAYING, FADING_DOWN, PAUSED, FADING_UP = range(4)
RUNNING_CASE = (2, 1, 24, 731)
PAUSED_CASE = (3, 3, 31, 1379)


class EditStatus(NamedTuple):
    accepted: int
    queued: int
    producer: int
    mode: int
    silent: int
    output_hash: int


class EditSession:
    def __init__(self, live):
        self.live = live
        self.commands = []
        self.last = None

    def exchange(self, command=QUERY, case=None, *, accepted=1, mode=None, active=False):
        payload = bytes((command,))
        if case is not None:
            payload += struct.pack("<BBBH", *case)
        reply = self.live.exchange(15, 0x8F, payload)
        magic, *fields = EDIT_REPORT.unpack_from(reply)
        status = EditStatus(*fields)
        check(magic == b"EDT1" and not any(reply[EDIT_REPORT.size:]),
              f"invalid edit reply {reply.hex()}")
        check(status.accepted == accepted and (mode is None or status.mode == mode),
              f"edit command {command} returned {status}, expected accepted={accepted}, mode={mode}")
        check(0 <= status.queued <= status.producer <= FULL_FRAMES
              and status.silent <= status.producer
              and status.mode in (PLAYING, FADING_DOWN, PAUSED, FADING_UP),
              f"invalid edit counters or mode: {status}")
        if active:
            check(self.live.board.rx.active and status.output_hash == 0,
                  f"active command {command} returned {status}")
        if self.last is not None:
            check(status.queued >= self.last.queued and status.producer >= self.last.producer
                  and status.silent >= self.last.silent,
                  f"edit counters went backwards: {self.last} to {status}")
        self.last = status
        if status.accepted and command != QUERY:
            self.commands.append((status.producer, command, *(case or (0, 0, 0, 0))))
        return status

    def wait_mode(self, mode):
        for _ in range(128):
            status = self.exchange(active=True)
            if status.mode == mode:
                return status
        raise ValueError(f"edit mode {mode} did not settle, last report was {status}")


def malformed_commands(live):
    bad_cases = (
        (0, 0, 18, 1000), (5, 0, 18, 1000), (1, 4, 18, 1000),
        (1, 0, 17, 1000), (1, 0, 61, 1000), (1, 0, 18, 19), (1, 0, 18, 20001),
    )
    payloads = [b"\x04", b"\xff", b"\x00\x01", b"\x02\x01", b"\x03\x01", b"\x01"]
    payloads.extend(struct.pack("<BBBBH", EDIT, *case) for case in bad_cases)
    payloads.append(struct.pack("<BBBBH", EDIT, *RUNNING_CASE) + bytes(53) + b"\x01")
    for payload in payloads:
        check(not any(live.exchange(15, 0xFF, payload)),
              f"malformed edit request accepted: {payload.hex()}")


def verify_output(board, fixture, commands, frames, silence, *, audible_fade):
    args = [",".join(map(str, command)) for command in commands]
    pcm = subprocess.check_output([fixture, str(frames), *args])
    check(len(pcm) == frames * STEREO_FRAME.size,
          f"fixture returned {len(pcm)} bytes for {frames} stereo frames")
    words = board.rx.output_words
    check(len(words) == 2 * frames, f"captured {len(words)} TX words for {frames} stereo frames")
    silent_from, silent_until = silence
    check(0 <= silent_from < silent_until <= frames, f"invalid paused interval {silence}")
    check(not any(words[2 * silent_from:2 * silent_until]),
          f"nonzero TX in paused frames {silent_from} through {silent_until - 1}")
    if audible_fade:
        check(any(words[-2 * FADE_FRAMES:]) and words[-2:] == [0, 0],
              "final fade did not carry audible PCM down to a zero stereo pair")

    output_hash = 0x811C9DC5
    for index, (sample,) in enumerate(struct.iter_unpack("<i", pcm)):
        expected = sample & 0xFFFFFFFF
        actual = words[index]
        if actual != expected:
            raise ValueError(f"TX differs at frame {index // 2}, channel {'LR'[index % 2]}: "
                             f"observed {actual:#010x}, expected {expected:#010x}")
        output_hash = ((output_hash ^ actual) * 0x01000193) & 0xFFFFFFFF
    return output_hash


def run_proof(live, startup, fixture, *, stop_mode):
    board = live.board
    session = EditSession(live)
    first_packet = len(board.panel.packets)
    board.pending_proof = board.proof_args
    check(muted(live, START) == (QUEUED, 0), "Start did not queue a fresh proof")
    board.wait(lambda: board.sustaining and board.rx.frames_written >= 512,
               "live-edit PCM reaching 512 frames", steps=3000, instructions=8192)

    initial = session.exchange(mode=PLAYING, active=True)
    check(initial.queued > 0 and initial.silent == 0, f"unexpected startup report {initial}")
    malformed_commands(live)
    session.exchange(RESUME, accepted=0, mode=PLAYING, active=True)
    edit = session.exchange(EDIT, RUNNING_CASE, mode=PLAYING, active=True)
    # Let the edited waveform reach the sink before pausing.
    board.wait(lambda: board.rx.frames_written >= edit.producer + 2 * FADE_FRAMES,
               "running edit reaching TX", steps=3000, instructions=8192)
    pause = session.exchange(PAUSE, mode=PLAYING, active=True)
    paused = session.wait_mode(PAUSED)
    session.exchange(PAUSE, accepted=0, mode=PAUSED, active=True)

    exercise_live(live, startup, first_packet)
    session.exchange(EDIT, PAUSED_CASE, mode=PAUSED, active=True)
    board.wait(lambda: board.rx.frames_written >= paused.producer + 512,
               "paused silence reaching TX", steps=3000, instructions=8192)
    held = session.exchange(mode=PAUSED, active=True)
    check(held.silent > pause.silent and held.silent - paused.silent == held.producer - paused.producer,
          f"producer did not continue rendering silence while paused: {paused} to {held}")

    if stop_mode != PAUSED:
        resume = session.exchange(RESUME, mode=PAUSED, active=True)
        session.wait_mode(PLAYING)
        board.wait(lambda: board.rx.frames_written >= resume.producer + 2 * FADE_FRAMES,
                   "resumed waveform reaching TX", steps=3000, instructions=8192)
        expected_silent = resume.silent
        silent_until = resume.producer

    frames = FULL_FRAMES
    if stop_mode is not None:
        before_stop = session.exchange(mode=stop_mode, active=True)
        state, stopped_at = muted(live, STOP)
        check(state == STOPPING and before_stop.queued <= stopped_at < FULL_FRAMES - FADE_FRAMES,
              f"active Stop returned state {state}, {stopped_at} frames")
        frames = stopped_at + FADE_FRAMES
        if stop_mode == PAUSED:
            silent_until = frames

    board.wait(lambda: not board.sustaining, "wake, codec and I²S cleanup",
               steps=2048, instructions=100_000)
    check(muted(live, STATUS) == (COMPLETE, frames) and board.rx.frames == frames,
          f"terminal Status or captured length disagrees with {frames} frames")
    check(muted(live, STOP) == (COMPLETE, frames), "terminal Stop changed the muted report")

    report = metrics(live)
    check(report["frames"] == frames and report["blocks"] >= 2
          and report["fifo_underruns"] == report["queue_underruns"] == 0,
          f"invalid frame, block or underrun counts in BUF1: {report}")
    check(report["polls"] > 0 and report["inputs"] == 3
          and bool(report["oled_bytes"]) == board.panel.ack
          and 0 < report["min_fifo_words"] <= DEPTH and 0 < report["stack_bytes"] < PAGE
          and report["clock_hz"] == 48_000_000, f"invalid Live or TX metrics in BUF1: {report}")

    output_hash = verify_output(board, fixture, session.commands, frames,
                                (paused.producer, silent_until), audible_fade=stop_mode != PAUSED)
    terminal = session.exchange()
    check(terminal.queued == terminal.producer == frames and terminal.output_hash == output_hash,
          f"terminal EDT1 {terminal}, expected {frames} frames and hash {output_hash:#010x}")
    if stop_mode == PAUSED:
        expected_silent = paused.silent + terminal.producer - paused.producer
        check(terminal.mode == PAUSED, f"Stop exited the paused source mode: {terminal}")
    check(terminal.silent == expected_silent,
          f"terminal silent count {terminal.silent}, expected {expected_silent}")
    check(session.exchange(PAUSE, accepted=0) == terminal._replace(accepted=0),
          "Pause after completion changed the terminal edit report")

    outcome = {None: "Timed completion", PAUSED: "Stop while paused", PLAYING: "Stop after resume"}
    print(f"{outcome[stop_mode]} with OLED {'ACK' if board.panel.ack else 'NACK'}: "
          f"verified {frames} stereo frames and hash {output_hash:#010x}", flush=True)


def verify(image, host_hello, fixture, *, oled_healthy, stop_mode):
    status, transactions, result, fault = next(case[1:] for case in cases() if case[0] == "no flags")
    board = MatrixBoard(image, status, transactions, fault, gain=False)
    board.panel.ack = oled_healthy
    map_scratch(board)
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
    malformed_commands(live)
    idle = EditSession(live)
    initial = idle.exchange()
    check((initial.queued, initial.producer, initial.silent, initial.output_hash) == (0, 0, 0, 0),
          f"idle query returned {initial}")
    for command, case in ((EDIT, RUNNING_CASE), (PAUSE, None), (RESUME, None)):
        check(idle.exchange(command, case, accepted=0) == initial._replace(accepted=0),
              f"idle command {command} changed EDT1 state")

    run_proof(live, startup, fixture, stop_mode=stop_mode)
    revision, pixels = mirror(live, oled_healthy, after=revision)
    expected = reference(host_hello.with_name("menu"), "right", "right", "select", "back")
    check(pixels == expected, "GPIO and Live wheel/buttons did not update the menu")
    live.diagnostics(oled_healthy, revision, 3)
    if not oled_healthy:
        check(board.panel.packets == [b"\x78"] and board.panel.bits is None
              and board.panel.acks_read == 1, "unexpected OLED traffic after the address NACK")
        verify_loader(live, revision, 3)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path, help="thumbv7m-none-eabi live-edit64 menu ELF")
    parser.add_argument("host_hello", type=Path, help="native hello --features rxproof renderer")
    parser.add_argument("fixture", type=Path, help="native live-edit stereo PCM fixture")
    args = parser.parse_args()
    image = load_image(args.elf, profile="menu64")
    check(len(image[0]) == 65536, "expected the full 64 KiB RX span")
    for oled_healthy, stop_mode in ((True, None), (False, PAUSED), (False, PLAYING)):
        verify(image, args.host_hello, args.fixture.resolve(),
               oled_healthy=oled_healthy, stop_mode=stop_mode)


if __name__ == "__main__":
    try:
        main()
    except (ELFError, OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"verification failed: {error}") from error
