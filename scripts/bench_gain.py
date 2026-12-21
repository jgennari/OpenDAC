"""Read or adjust the opt-in Live gain override on an active scope fixture."""

import argparse
from dataclasses import asdict, dataclass
from datetime import datetime, timezone
from decimal import Decimal, InvalidOperation
import json
import math
from pathlib import Path
import struct
import sys
import time

from phase5_verify import HidTransport, Live, VerificationError

RATE = 48_000
FRAMES = 2_880_000
FULL_FRAMES = 3_600_000
FIXTURES = {
    "ECHO01": ("1:00", FRAMES),
    "FULL01": ("1:15", FULL_FRAMES),
}
BASELINE = 61
BASELINE_DB = -BASELINE / 2
MAX_TELEMETRY_CODE = 145
QUERY = 255
POLL = 0.25
SETTLE = 2.0
END_MARGIN = 3.0


@dataclass(frozen=True)
class Gain:
    target: int
    applied: int
    percent: int
    result: int
    mode: int

    @property
    def settled(self):
        return self.applied != QUERY and self.target == self.applied


def gain_request(live, code=QUERY):
    if code != QUERY and not 0 <= code <= BASELINE:
        raise VerificationError(f"Gain write must use an attenuation code from 0 to {BASELINE}")
    reply = live.exchange(0x19, bytes((code,)), 13)
    gain = Gain(*reply[8:13])
    if (reply[4:8] != b"NTG2"
            or any(code > MAX_TELEMETRY_CODE and code != QUERY
                   for code in (gain.target, gain.applied))
            or gain.percent > 100 or gain.result not in (0, 1) or gain.mode not in (0, 1, 2)):
        raise VerificationError("Invalid NTG2 gain reply")
    return gain


def emit(log, event, **fields):
    record = dict(timestamp=datetime.now(timezone.utc).isoformat(), event=event, **fields)
    line = json.dumps(record)
    if log is not None:
        print(line, file=log, flush=True)
    print(line, flush=True)


class Sweep:
    def __init__(self, live, log, fixture="ECHO01"):
        if fixture not in FIXTURES:
            raise VerificationError(f"Unknown gain fixture {fixture!r}")
        self.live = live
        self.log = log
        self.fixture = fixture
        self.duration, self.total_frames = FIXTURES[fixture]
        self.frames = None

    def observe(self, *, remaining=0, screen=False, restoring=False):
        if screen:
            for _ in range(4):
                frame = self.live.frame(self.live.status())
                if frame is not None:
                    break
            # A longer right-aligned clock can end in the same four characters.
            if (frame is None or not frame.flags & 2
                    or not frame.now_playing(self.fixture, "WAV") or not frame.total_time(self.duration)
                    or (self.fixture == "FULL01" and not frame.text(99, 25, " "))):
                raise VerificationError(
                    f"Expected active {self.fixture} WAV on the {self.duration} Now Playing screen"
                )
        reply = self.live.exchange(0x14, b"", 64)
        if reply[4:8] != b"NTV1":
            raise VerificationError("Invalid NTV1 transport status")
        words = struct.unpack_from("<14I", reply, 8)
        phase, rate, frames, total, fault, _, underflows = words[:7]
        if (phase != 2 or rate != RATE or total != self.total_frames or fault or underflows or words[9]
                or not 0 < frames < total or (self.frames is not None and frames < self.frames)):
            raise VerificationError(f"Expected healthy, active 48 kHz {self.fixture} playback: {words}")
        if not restoring and (total - frames) / RATE < remaining + END_MARGIN:
            raise VerificationError(f"Insufficient {self.fixture} playback time for the requested hold and restore")
        self.frames = frames
        gain = gain_request(self.live)
        if (gain.mode != 2 or gain.percent != 100 or gain.result
                or max(gain.target, gain.applied) > BASELINE):
            raise VerificationError(f"Expected mode 2, effective 100% UI volume and verified gain: {gain}")
        return gain

    def wait_applied(self, code, *, restoring=False, remaining=0):
        deadline = time.monotonic() + SETTLE
        while True:
            gain = self.observe(screen=True, restoring=restoring, remaining=remaining)
            if gain.target != code:
                raise VerificationError(f"Unexpected gain target {gain.target}, expected {code}")
            if gain.settled:
                emit(self.log, "applied", frames=self.frames, **asdict(gain))
                return
            if time.monotonic() >= deadline:
                raise VerificationError("Timed out waiting for verified gain")
            time.sleep(POLL)

    def write(self, code, *, restoring=False, remaining=0):
        emit(self.log, "request", target=code, frames=self.frames)
        gain = gain_request(self.live, code)
        emit(self.log, "reply", **asdict(gain))
        if gain.result or gain.target != code or gain.mode != 2 or gain.percent != 100:
            raise VerificationError(f"Gain request denied or unexpected reply: {gain}")
        self.wait_applied(code, restoring=restoring, remaining=remaining)

    def restore(self):
        gain = self.observe(screen=True, restoring=True)
        if not gain.settled:
            self.wait_applied(gain.target, restoring=True)
            gain = self.observe(screen=True, restoring=True)
        if not gain.settled:
            raise VerificationError("Gain changed while restoring")
        if gain.target != BASELINE:
            self.write(BASELINE, restoring=True)
        emit(self.log, "baseline_verified", frames=self.frames, applied=BASELINE)

    def run(self, levels, hold=None):
        if hold is not None:
            check_steps(BASELINE, levels)
        remaining = 0 if hold is None else len(levels) * (hold + SETTLE) + SETTLE
        first = self.observe(screen=True, remaining=remaining)
        start = self.frames
        time.sleep(POLL)
        initial = self.observe(screen=True, remaining=remaining)
        if (not initial.settled or first != initial or self.frames <= start
                or (hold is not None and initial.applied != BASELINE)):
            raise VerificationError("Expected advancing playback and stable verified gain (baseline for a series)")
        check_steps(initial.applied, levels)

        expected = initial.applied
        attempted = False
        try:
            for code in levels:
                before = self.observe(screen=True, remaining=remaining)
                if not before.settled or before.applied != expected:
                    raise VerificationError("Gain changed between checks")
                attempted = True
                self.write(code, remaining=max(0, remaining - SETTLE))
                if hold is not None:
                    deadline = time.monotonic() + hold
                    frames = self.frames
                    while time.monotonic() < deadline:
                        time.sleep(min(POLL, max(0, deadline - time.monotonic())))
                        gain = self.observe(screen=True)
                        if not gain.settled or gain.applied != code or self.frames <= frames:
                            raise VerificationError("Playback or verified gain changed during the hold")
                        frames = self.frames
                    remaining -= hold + SETTLE
                    expected = code
        except (Exception, KeyboardInterrupt):
            if attempted:
                try:
                    self.restore()
                except (Exception, KeyboardInterrupt) as error:
                    emit(self.log, "restore_failed", error=str(error))
            raise
        if hold is not None:
            try:
                self.restore()
            except (Exception, KeyboardInterrupt) as error:
                emit(self.log, "restore_failed", error=str(error))
                raise


def check_steps(prior, levels):
    for code in levels:
        if prior - code > 4:
            raise VerificationError("Louder steps are limited to 2 dB per request")
        prior = code


def attenuation(value):
    try:
        db = Decimal(value)
        if db.is_finite() and BASELINE_DB <= db <= 0 and db * 2 == int(db * 2):
            return int(-db * 2)
    except InvalidOperation:
        pass
    raise argparse.ArgumentTypeError(f"Use a dB level from {BASELINE_DB:g} to 0 in 0.5 dB increments")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--log", type=Path, help="append timestamped JSONL (required for a series)")
    parser.add_argument("--fixture", choices=FIXTURES, default="ECHO01",
                        help="required playback fixture for gain writes (default ECHO01)")
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("read", help="query NTG2 without requiring active playback")
    set_cmd = commands.add_parser("set", help="set a single explicit dB level and verify it")
    set_cmd.add_argument("level", type=attenuation)
    series = commands.add_parser("series", help=f"hold each explicit dB level, then verify {BASELINE_DB:g} dB")
    series.add_argument("levels", type=attenuation, nargs="+")
    series.add_argument("--hold", type=float, default=2.0, help="seconds per level (default 2)")
    args = parser.parse_args()
    if args.command == "series" and (args.log is None or not math.isfinite(args.hold) or args.hold < POLL):
        parser.error("series needs --log and a finite --hold of at least 0.25 seconds")
    log = None
    try:
        if args.log is not None:
            log = args.log.open("a", encoding="utf-8")
        with HidTransport() as transport:
            live = Live(transport)
            if args.command == "read":
                emit(log, "query", **asdict(gain_request(live)))
            elif args.command == "set":
                Sweep(live, log, fixture=args.fixture).run([args.level])
            else:
                Sweep(live, log, fixture=args.fixture).run(args.levels, args.hold)
    except (VerificationError, OSError, KeyboardInterrupt) as error:
        emit(log, "error", error=str(error) or "interrupted")
        return 1
    finally:
        if log is not None:
            log.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
