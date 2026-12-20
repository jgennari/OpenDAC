"""Run bounded, explicitly authorized playback cycles of the saved FLAC fixture."""

import argparse
from dataclasses import asdict, dataclass
from pathlib import Path
import struct
import sys
import time

from phase5_verify import Frame, HidTransport, Live, VerificationError
from scope_removal import Pcm, log, require


SAVED_SCREEN = (Path(__file__).resolve().parents[1]
                / "target/deploy/slots-xl_jxn11/flac-screen.bin")
DAC_ID = "431310"
AUDIO_AVAILABLE = 2
TRACK_FRAMES = 11_149_440
FRAME_LIMIT = 144_000
PLAY_SECONDS = 3.0
POLL_SECONDS = 0.05
SCREEN_SECONDS = 5.0


@dataclass(frozen=True)
class PlayerPcm(Pcm):
    reserve_frames: int
    min_reserve_frames: int
    max_flac_decode_us: int
    max_sd_read_us: int
    recovery: str

    @classmethod
    def read(cls, live):
        reply = live.exchange(18, b"", 64)
        require(len(reply) == 64 and reply[4:8] == b"PCM1", "Missing or malformed PCM1")
        return cls(*struct.unpack_from("<8I", reply, 8),
                   *struct.unpack_from("<HHII", reply, 52), reply[40:51].hex())

    def check_stream(self):
        require(not (self.media or self.codec or self.fifo),
                f"Playback fault (media={self.media}, codec={self.codec}, "
                f"PCM={self.fifo}, shutdown={self.shutdown})")
        require(self.frames <= self.total, "PCM output frame count exceeds track length")

    def check_idle(self):
        self.check_stream()
        require(self.shutdown in (0, 1), f"Unknown shutdown={self.shutdown}")
        require(self.reserve_frames == 0, "Audio still queued at idle")
        require(self.recovery == "00" * 11, f"Unexpected recovery record {self.recovery}")

    def check(self):
        self.check_stream()
        require(not self.shutdown, f"Unexpected shutdown={self.shutdown} before Stop")


def load_saved_screen(path=SAVED_SCREEN):
    pixels = path.read_bytes()
    require(len(pixels) == 512 and Frame(0, 0, pixels).selected_library_row(kind="FLAC"),
            f"Invalid saved FLAC screen at {path}")
    return pixels


def wait_screen(live, label, matches, previous=None):
    deadline = time.monotonic() + SCREEN_SECONDS
    while time.monotonic() < deadline:
        status = live.status()
        if status[0] != previous:
            frame = live.frame(status)
            if frame is not None and matches(frame) and time.monotonic() < deadline:
                return frame
        time.sleep(POLL_SECONDS)
    raise VerificationError(f"Timed out waiting for {label}")


def check_audio(flags, diagnostics):
    require(flags & AUDIO_AVAILABLE and diagnostics.flags & AUDIO_AVAILABLE
            and diagnostics.dac_id == DAC_ID,
            "Playback requires Live audio available and DAC 43 13 10")


def wait_index(live):
    """Measure the Files view that Stop will restore, before sending Play."""
    deadline = time.monotonic() + SCREEN_SECONDS
    while time.monotonic() < deadline:
        report = live.exchange(19, b"", 28)
        require(report[4:8] == b"IDX1", "Missing index diagnostics")
        tracks, folders, complete, full, skipped = struct.unpack_from("<5I", report, 8)
        if complete or full:
            require(tracks > 0, "No indexed tracks")
            return dict(tracks=tracks, folders=folders, complete=bool(complete),
                        full=bool(full), skipped=skipped)
        time.sleep(POLL_SECONDS)
    raise VerificationError("Files index did not settle before Play")


def play_short(live, baseline):
    samples = []
    stop_needed = True
    fresh = False
    first_frames = None
    last_frames = 0
    limit = "time limit"
    start = time.monotonic()
    deadline = start + PLAY_SECONDS
    try:
        # A lost ACK can still mean Play was delivered.
        live.input("play")
        while time.monotonic() < deadline:
            pcm = PlayerPcm.read(live)
            now = time.monotonic()
            samples.append((now - start, pcm))
            # A restart may briefly expose the previous completed Stop.
            if not fresh and pcm == baseline:
                time.sleep(POLL_SECONDS)
                continue
            if pcm.media or pcm.codec or pcm.fifo or pcm.shutdown:
                # Firmware handles drain/recovery on these paths.
                stop_needed = False
            pcm.check()
            fresh |= (pcm.frames, pcm.total) != (baseline.frames, baseline.total)
            if fresh:
                require(pcm.total == TRACK_FRAMES or (pcm.total == 0 and last_frames == 0),
                        f"Unexpected track length {pcm.total}")
                require(pcm.frames >= last_frames, "PCM output frame count regressed")
                last_frames = pcm.frames
                if pcm.frames and first_frames is None:
                    first_frames = pcm.frames
                if pcm.total and pcm.frames == pcm.total:
                    stop_needed = False
                    raise VerificationError("Playback ended before the host could stop it")
                if pcm.frames >= FRAME_LIMIT:
                    limit = "frame limit"
                    break
            remaining = deadline - time.monotonic()
            if remaining > 0:
                time.sleep(min(POLL_SECONDS, remaining))
    finally:
        pending_error = sys.exc_info()[1]
        try:
            if stop_needed:
                try:
                    live.input("back")
                except (OSError, VerificationError, ValueError) as error:
                    detail = f"Back outcome uncertain: {error}"
                    if pending_error is None:
                        raise VerificationError(detail) from error
                    print(detail, file=sys.stderr)
        finally:
            # Flush output only after the stop attempt so a slow reader cannot delay it.
            for elapsed, pcm in samples:
                log("playback", elapsed_ms=round(elapsed * 1000, 1), **asdict(pcm))

    log("stop requested", limit=limit)
    return first_frames is not None and last_frames > first_frames


def navigate(live):
    home = wait_screen(live, "OpenDAC Player Home", Frame.player_home)
    before = live.diagnostics()
    check_audio(home.flags, before)

    live.input("select")
    # This tile can still show NO CARD before the first lazy mount. Verify
    # the actual card selection on the Files screen before allowing Play.
    folders = wait_screen(live, "Folders tile",
                          lambda frame: frame.library_tile("FOLDERS"),
                          home.revision)
    live.input("rotate", 1)
    files = wait_screen(live, "Files tile", lambda frame: frame.library_tile("FILES"),
                        folders.revision)
    live.input("select")

    return (before.inputs + 3) & 0xffffffff, files.revision


def run(live, saved_screen, *, cycles=1, selected_track=False, strict=False):
    require(1 <= cycles <= 100, "Expected 1 to 100 cycles")
    if selected_track:
        inputs, previous = live.diagnostics().inputs, None
    else:
        inputs, previous = navigate(live)
    for cycle in range(1, cycles + 1):
        if cycles > 1:
            log("cycle", number=cycle, total=cycles)
        play_selected(live, saved_screen, inputs, previous, strict)
        inputs, previous = (inputs + 2) & 0xffffffff, None


def play_selected(live, saved_screen, inputs, previous, strict):
    def saved_flac(frame):
        return frame.pixels == saved_screen and frame.selected_library_row(kind="FLAC")

    index = wait_index(live)
    selected = wait_screen(live, "exact saved FLAC screen", saved_flac, previous)
    baseline = PlayerPcm.read(live)
    diagnostics = live.diagnostics()
    require((diagnostics.revision, diagnostics.flags) == (selected.revision, selected.flags)
            and diagnostics.inputs == inputs,
            "Live state changed during FLAC preflight")
    check_audio(selected.flags, diagnostics)
    log("before Play", **asdict(baseline), diagnostics=asdict(diagnostics), index=index)
    baseline.check_idle()

    try:
        healthy_start = play_short(live, baseline)
    except VerificationError as fault:
        # Media status can precede the final PCM and shutdown codes. Take
        # one read-only snapshot after teardown without issuing more input.
        time.sleep(.75)
        try:
            settled = PlayerPcm.read(live)
            log("after fault", **asdict(settled), diagnostics=asdict(live.diagnostics()))
        except (OSError, VerificationError, ValueError) as error:
            fault.add_note(f"Post-fault snapshot unavailable: {error}")
        raise
    # The Back ACK can precede codec teardown and the restored browser mirror.
    screen_error = None
    try:
        restored = wait_screen(live, "FLAC browser or audio error after Back",
                               lambda frame: saved_flac(frame) or frame.text(2, 0, "AUDIO ERROR"),
                               selected.revision)
    except VerificationError as error:
        screen_error = error
    else:
        if not saved_flac(restored):
            screen_error = VerificationError("Player reported AUDIO ERROR after Back")
    final = PlayerPcm.read(live)
    log("after Back", **asdict(final))
    diagnostics = live.diagnostics()
    log("final diagnostics", **asdict(diagnostics))
    final.check_idle()
    if screen_error is not None:
        raise screen_error
    require(healthy_start, "Healthy start unconfirmed: expected advancing PCM for the saved FLAC")
    check_audio(diagnostics.flags, diagnostics)
    require(diagnostics.inputs == ((inputs + 2) & 0xffffffff),
            "Live input count changed unexpectedly")
    require(0 < final.frames < final.total == TRACK_FRAMES,
            "Expected the saved FLAC to stop before EOF")
    log("digital Stop verified", frames=final.frames, min_reserve_frames=final.min_reserve_frames,
        shutdown="timed" if final.shutdown else "confirmed")
    require(not strict or not final.shutdown,
            "Digital Stop passed with shutdown=1. Strict mode requires PDN_DONE.")


def main(argv=None):
    parser = argparse.ArgumentParser(
        description=__doc__, allow_abbrev=False,
        epilog="Start on OpenDAC Player Home with the saved FLAC fixture card inserted."
    )
    parser.add_argument("--allow-playback", action="store_true",
                        help="Authorize Live HID navigation and audible FLAC playback")
    parser.add_argument("--cycles", type=int, default=1, help="1–100 short Play/Back cycles")
    parser.add_argument("--selected-track", action="store_true",
                        help="Start on the exact saved Files row instead of Home")
    parser.add_argument("--saved-screen", type=Path, default=SAVED_SCREEN,
                        help="Raw 512-byte Files mirror for the known FLAC fixture with its cursor "
                             "selected. Supply a capture from the current firmware for headerless lists.")
    parser.add_argument("--require-pdn-done", action="store_true",
                        help="Strict diagnostic: fail even a clean timed Stop")
    args = parser.parse_args(argv)
    if not 1 <= args.cycles <= 100:
        parser.error("--cycles must be between 1 and 100")
    if not args.allow_playback:
        parser.error("Live playback requires --allow-playback")

    try:
        saved_screen = load_saved_screen(args.saved_screen)
        with HidTransport() as transport:
            run(Live(transport), saved_screen, cycles=args.cycles,
                selected_track=args.selected_track, strict=args.require_pdn_done)
    except (OSError, VerificationError, ValueError) as error:
        print(f"Player probe failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
