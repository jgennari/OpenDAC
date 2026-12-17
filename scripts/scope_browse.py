"""Check cross-folder browsing during scope playback over Live.

Start in Folders at the card root with ECHO01.WAV highlighted, Music one
detent before it, and ECHO02.WAV one detent after it. Use the files from
scope_wavs.py and the Music folder with artist subfolders from Phase 5.
This check emits tones.
"""

import argparse
from dataclasses import asdict
import struct
import time
import zlib

from phase5_verify import HidTransport, Live, VerificationError, elapsed_ms
from scope_removal import Pcm, STEP_TIMEOUT, TRACK, TRACK_FRAMES, log, require


SECOND = "ECHO02"
SECOND_FRAMES = 720_000
ARTIST_FOLDERS = ("GRACIE ABRAMS", "GREGORY ALAN ISAKOV", "HOZIER", "TAYLOR SWIFT")


def row(frame, name, kind):
    return frame.library(name + " ") and frame.text(2, 25, kind + " ")


def echo01(frame):
    return row(frame, TRACK, "WAV")


class BrowseCheck:
    def __init__(self, live):
        self.live = live

    def wait(self, label, observe, matches, start):
        last_error = None
        while elapsed_ms(start) < STEP_TIMEOUT * 1000:
            try:
                sample = observe()
            except OSError as error:
                last_error = error
            else:
                if sample is not None and matches(sample) and elapsed_ms(start) < STEP_TIMEOUT * 1000:
                    return sample
            time.sleep(0.05)
        detail = f" (last transport error: {last_error})" if last_error else ""
        raise VerificationError(f"Timed out waiting for {label}{detail}")

    def mirror(self, label, matches, start, previous=None):
        def observe():
            status = self.live.status()
            if status[0] != previous:
                return self.live.frame(status)
            return None

        frame = self.wait(label, observe, matches, start)
        log(label, observed_ms=round(elapsed_ms(start), 1), revision=frame.revision,
            frame_crc32=f"{zlib.crc32(frame.pixels):08x}")
        return frame

    def pcm(self):
        reply = self.live.exchange(18, b"", 64)
        require(reply[4:8] == b"PCM1", "Missing PCM1")
        pcm = Pcm(*struct.unpack_from("<8I", reply, 8))
        require(not (pcm.media or pcm.codec or pcm.fifo), f"Playback fault: {pcm}")
        require(pcm.shutdown in (0, 1) and pcm.frames <= pcm.total, f"Invalid PCM state: {pcm}")
        return pcm

    def sample(self, label, matches, start):
        pcm = self.wait(label, self.pcm, matches, start)
        log(label, observed_ms=round(elapsed_ms(start), 1), **asdict(pcm))
        return pcm

    def active(self, label, total, start, previous):
        def advancing(pcm):
            require(pcm.total == total and not pcm.shutdown and pcm.frames < total,
                    f"{label}: playback changed or ended: {pcm}")
            require(pcm.frames >= previous.frames, f"{label}: PCM frame count regressed: {pcm}")
            return pcm.frames > previous.frames

        return self.sample(label, advancing, start)

    def send(self, label, event, detents=0):
        start = time.monotonic()
        try:
            self.live.input(event, detents)
        except (OSError, VerificationError) as error:
            raise VerificationError(f"{label} input outcome uncertain: {error}") from error
        log(label, ack_ms=round(elapsed_ms(start), 1))
        return start

    def step(self, label, event, matches, previous, detents=0):
        start = self.send(label, event, detents)
        return self.mirror(label + " mirror", matches, start, previous.revision), start

    def play(self, label, event, title, total, previous, old_pcm):
        frame, start = self.step(label, event,
                                 lambda f: f.track("NOW PLAYING", title + " "), previous)

        def started(pcm):
            # Stream replacement can expose the previous report or cleared counters.
            if (not pcm.total or pcm == old_pcm
                    or (old_pcm.total != total and pcm.total == old_pcm.total)):
                return False
            require(pcm.total == total and not pcm.shutdown and pcm.frames < total,
                    f"{label}: unexpected PCM state: {pcm}")
            return pcm.frames > 0

        first = self.sample(title + " first PCM after " + label, started, start)
        advanced = self.active(title + " advancing PCM after " + label, total, start, first)
        return frame, advanced

    def run(self):
        before = self.live.diagnostics()
        require(before.dac_id == "431310" and before.flags & 2, "Live audio capability unavailable")
        root = self.mirror("ECHO01 highlighted", echo01, time.monotonic())
        idle = self.pcm()
        require(idle.shutdown or (idle.frames == idle.total == 0), "Expected idle PCM before Play")

        playing, active = self.play("start ECHO01", "play", TRACK, TRACK_FRAMES, root, idle)
        browser, _ = self.step("click to browse", "select", echo01, playing)
        music, start = self.step("highlight Music", "rotate",
                                 lambda f: row(f, "MUSIC", "GROUP"), browser, -1)
        active = self.active("ECHO01 advancing before folder entry", TRACK_FRAMES, start, active)
        artists, start = self.step("open Music", "select",
                                   lambda f: any(row(f, name, "GROUP") for name in ARTIST_FOLDERS),
                                   music)
        active = self.active("ECHO01 advancing inside Music", TRACK_FRAMES, start, active)
        playing, start = self.step("reopen Now Playing", "play",
                                   lambda f: f.track("NOW PLAYING", TRACK + " "), artists)
        active = self.active("ECHO01 advancing after reopening", TRACK_FRAMES, start, active)

        playing, active = self.play("next", "next", SECOND, SECOND_FRAMES, playing, active)
        playing, active = self.play("previous", "previous", TRACK, TRACK_FRAMES, playing,
                                    active)
        start = self.send("Stop", "back")

        def stopped(pcm):
            require(active.frames <= pcm.frames < pcm.total == TRACK_FRAMES,
                    f"Stop: ECHO01 did not stop early: {pcm}")
            return pcm.shutdown == 1

        self.sample("Stop timed shutdown", stopped, start)
        self.mirror("Stop restored root ECHO01 highlight", echo01, start, playing.revision)
        after = self.live.diagnostics()
        inputs = (after.inputs - before.inputs) & 0xffffffff
        uptime = (after.uptime_ms - before.uptime_ms) & 0xffffffff
        require(inputs == 8 and 0 < uptime < 2**31,
                "Live input count or uptime changed unexpectedly")
        log("passed", inputs=inputs)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scope-only", action="store_true", required=True,
                        help="Confirm scope connected without headphones or speakers")
    parser.parse_args()
    try:
        with HidTransport() as transport:
            BrowseCheck(Live(transport)).run()
    except (OSError, VerificationError) as error:
        raise SystemExit(
            f"{error}. Check Live before further inputs. Playback may still be active."
        ) from error


if __name__ == "__main__":
    main()
