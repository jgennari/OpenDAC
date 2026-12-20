"""Scope acceptance for removing the card during ECHO01 and playing it again.

Start with the scope fixture's ECHO01.WAV highlighted in Folders on the
first page of the card root. Leave Live connected and handle the card only
when prompted. This check emits tones.
"""

import argparse
from dataclasses import asdict, dataclass
import json
import struct
import sys
import time
import zlib

from phase5_verify import Frame, HidTransport, Live, VerificationError


TRACK = "ECHO01"
TRACK_FRAMES = 2_880_000
CARD_DETECT = 1 << 11
STEP_TIMEOUT = 5


@dataclass(frozen=True)
class Pcm:
    frames: int
    total: int
    min_words: int
    media: int
    refill_us: int
    codec: int
    fifo: int
    shutdown: int


@dataclass(frozen=True)
class Card:
    absent: bool
    stage: int
    sectors: int
    worst_read_us: int
    lba0_fnv: int
    stack_bytes: int


def require(condition, message):
    if not condition:
        raise VerificationError(message)


def selected(frame):
    return frame.selected_library_row(TRACK, "WAV")


def no_card(frame):
    return frame.library_tile("FOLDERS") and frame.text(2, 25, "NO CARD")


def card_ready(frame):
    return frame.library_tile("FOLDERS") and frame.blank_footer()


def log(step, **values):
    print(json.dumps(dict(step=step, **values)), flush=True)


class RemovalCheck:
    def __init__(self, live, operator_timeout):
        self.live = live
        self.operator_timeout = operator_timeout
        self.inputs = 0

    def wait(self, label, observe, matches, start, timeout=STEP_TIMEOUT):
        last_error = None
        while time.monotonic() - start < timeout:
            try:
                sample = observe()
            except OSError as error:
                last_error = error
            else:
                if sample is not None and matches(sample) and time.monotonic() - start < timeout:
                    values = ({"revision": sample.revision,
                               "frame_crc32": f"{zlib.crc32(sample.pixels):08x}"}
                              if isinstance(sample, Frame) else asdict(sample))
                    log(label, observed_ms=round((time.monotonic() - start) * 1000, 1), **values)
                    return sample
            time.sleep(0.05)
        detail = f" (last transport error: {last_error})" if last_error is not None else ""
        raise VerificationError(f"Timed out waiting for {label}{detail}")

    def mirror(self, label, matches, start=None, previous=None):
        def observe():
            status = self.live.status()
            if status[0] != previous:
                return self.live.frame(status)
            return None

        return self.wait(label, observe, matches, time.monotonic() if start is None else start)

    def pcm(self):
        reply = self.live.exchange(18, b"", 64)
        require(reply[4:8] == b"PCM1", "Missing PCM1")
        pcm = Pcm(*struct.unpack_from("<8I", reply, 8))
        require(not (pcm.codec or pcm.fifo), f"Codec or FIFO fault: {pcm}")
        require(pcm.shutdown in (0, 1) and pcm.frames <= pcm.total, f"Invalid PCM state: {pcm}")
        return pcm

    def card(self):
        reply = self.live.exchange(17, b"", 64)
        require(reply[4:8] == b"SD01", "Missing SD01")
        level = struct.unpack_from("<I", reply, 8)[0]
        return Card(bool(level & CARD_DETECT), *struct.unpack_from("<5I", reply, 44))

    def send(self, step, action, detents=0):
        start = time.monotonic()
        try:
            self.live.input(action, detents)
        except (OSError, VerificationError) as error:
            raise VerificationError(f"{step} input outcome uncertain: {error}") from error
        self.inputs += 1
        log(step, ack_ms=round((time.monotonic() - start) * 1000, 1))
        return start

    def play(self, step, previous, idle):
        start = self.send(step, "play")
        self.mirror(f"{step} Now Playing", lambda f: f.now_playing(TRACK, "WAV", legacy=True),
                    start, previous.revision)

        def active(pcm):
            if pcm == idle:
                return False
            require(not pcm.media and not pcm.shutdown, f"Playback ended or faulted: {pcm}")
            return 0 < pcm.frames < pcm.total == TRACK_FRAMES

        return self.wait(f"{step} PCM active", self.pcm, active, start)

    def reselect(self, ready):
        start = self.send("show SD Card source", "select")
        source = self.mirror("SD Card source", lambda f: f.library_tile("SD CARD") and f.blank_footer(),
                             start, ready.revision)
        start = self.send("open Folders", "select")
        frame = self.mirror("first Folders row", self.folder_entry, start, source.revision)
        for _ in range(7):
            if selected(frame):
                return frame
            start = self.send("move to next Folders row", "rotate", 1)
            old = frame
            cursor = old.library_cursor()
            frame = self.mirror("next Folders row",
                                lambda f: self.folder_entry(f) and (
                                    f.pixels != old.pixels if cursor is None
                                    else f.library_cursor() == (cursor + 1) % 4
                                ), start, old.revision)
        require(selected(frame), "ECHO01.WAV is missing from the first Folders page")
        return frame

    @staticmethod
    def folder_entry(frame):
        return (frame.selected_library_row(kind="GROUP")
                or frame.selected_library_row(kind="WAV"))

    def run(self):
        before = self.live.diagnostics()
        require(before.dac_id == "431310" and before.flags & 2, "Live audio capability unavailable")
        first = self.mirror("ECHO01 highlighted", selected)
        original = self.card()
        require(not original.absent and original.stage == 4 and original.sectors,
                "Expected a mounted card before playback")
        log("initial mount", **asdict(original))
        idle = self.pcm()
        require(idle.total == 0 or idle.shutdown, "Expected idle playback before starting")
        active = self.play("start ECHO01", first, idle)

        print("Remove the microSD card now. Wait for the reinsertion prompt.", file=sys.stderr,
              flush=True)
        start = time.monotonic()

        def removed(pcm):
            require(active.frames <= pcm.frames < pcm.total == TRACK_FRAMES,
                    f"ECHO01 did not end early during removal: {pcm}")
            require(pcm.media in (0, 1, 2), f"Unexpected media fault: {pcm}")
            require(not pcm.shutdown or pcm.media, f"Playback stopped without a media fault: {pcm}")
            return pcm.media != 0

        self.wait("removal media fault", self.pcm, removed, start, self.operator_timeout)
        ended = self.wait("removal shutdown", self.pcm, lambda p: removed(p) and p.shutdown == 1,
                          time.monotonic())
        self.mirror("Folders shows No Card", no_card, previous=first.revision)
        absent = self.card()
        require(absent.absent, "Keep the card out until reinsertion is requested")
        log("card absent", **asdict(absent))
        require(self.pcm() == ended, "PCM changed after removal shutdown")

        print("Reinsert the same microSD card now.", file=sys.stderr, flush=True)
        self.wait("card reinserted", self.card, lambda card: not card.absent, time.monotonic(),
                  self.operator_timeout)
        retry_frame = self.mirror("Folders before mount retry", no_card)
        retry = self.send("retry mount", "play")
        ready = self.mirror("card ready", card_ready, retry, retry_frame.revision)
        mounted = self.card()
        require(not mounted.absent and mounted.stage == 4
                and (mounted.sectors, mounted.lba0_fnv) == (original.sectors, original.lba0_fnv),
                f"Remounted card does not match initial SD01 identity: {mounted}")
        log("verified remount", **asdict(mounted))
        restored = self.reselect(ready)
        require(self.pcm() == ended, "Playback state changed before explicit restart")
        restarted = self.play("restart ECHO01", restored, ended)
        self.wait("restarted PCM advanced", self.pcm,
                  lambda p: not p.media and not p.shutdown
                  and restarted.frames < p.frames < p.total == TRACK_FRAMES, time.monotonic())

        stop = self.send("stop ECHO01", "back")
        self.wait("Stop shutdown", self.pcm,
                  lambda p: not p.media and p.shutdown == 1
                  and restarted.frames <= p.frames < p.total == TRACK_FRAMES, stop)
        final = self.mirror("Stop returned to ECHO01", selected, stop, restored.revision)
        after = self.live.diagnostics()
        expected_inputs = (before.inputs + self.inputs) & 0xffffffff
        uptime_delta = (after.uptime_ms - before.uptime_ms) & 0xffffffff
        require(after.inputs == expected_inputs and 0 < uptime_delta < 2**31,
                "Live input count or uptime changed unexpectedly")
        require((after.revision, after.flags) == (final.revision, final.flags),
                "Final diagnostics disagree with the Stop mirror")
        log("passed", inputs=self.inputs)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scope-only", action="store_true", required=True,
                        help="Confirm scope connected without headphones or speakers")
    parser.add_argument("--operator-timeout", type=float, default=20,
                        help="Seconds to wait for each card action (default 20, maximum 45)")
    args = parser.parse_args()
    if not 0 < args.operator_timeout <= 45:
        parser.error("operator timeout must be greater than 0 and at most 45 seconds")
    try:
        with HidTransport() as transport:
            RemovalCheck(Live(transport), args.operator_timeout).run()
    except (OSError, VerificationError) as error:
        raise SystemExit(f"{error}. Check Live before sending any further input.") from error


if __name__ == "__main__":
    main()
