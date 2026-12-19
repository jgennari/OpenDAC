"""Measure Phase 5 Home and read-only Music navigation through Live.

Start the client at Home immediately after a separate cold start, with Player
or Music selected and the fixture card inserted. In Folders, the first three rows must
be the Music group, ECHO01.WAV and ECHO02.WAV. Leave the device controls idle.

Host times include Live transactions and mirror sampling. Power-on is outside
the observation window. The first health uptime is firmware-reported.
Catalog timing is the first terminal observation since opening the library.
A capacity limit is terminal and leaves completion time unset. The repeat
visit follows the catalog observation and uses the same inserted card.
"""

import argparse
from dataclasses import asdict, dataclass
import json
import struct
import sys
import time

from phase5_verify import Acceptance, Frame, HidTransport, Live, VerificationError, elapsed_ms


@dataclass(frozen=True)
class Catalog:
    tracks: int
    folders: int
    complete: bool
    full: bool
    skipped: int

    @classmethod
    def read(cls, live):
        report = live.exchange(19, b"", 28)
        if report[4:8] != b"IDX1":
            raise VerificationError("Missing IDX1 catalog signature")
        tracks, folders, complete, full, skipped = struct.unpack_from("<5I", report, 8)
        if complete not in (0, 1) or full not in (0, 1):
            raise VerificationError("Invalid IDX1 catalog flags")
        return cls(tracks, folders, bool(complete), bool(full), skipped)


def measure(live, session_start, timeout, catalog_timeout, result):
    samples = result["samples"]
    browser = Acceptance(live, timeout, samples)
    first_health = live.diagnostics()
    result["first_health"] = asdict(first_health)
    browser.wait("Home with Player or Music selected", Frame.home, time.monotonic())
    times = {"home_from_host_start_ms": round(elapsed_ms(session_start), 3)}
    result["timings"] = times
    if Catalog.read(live) != Catalog(0, 0, False, False, 0):
        raise VerificationError("Expected an empty catalog at cold Home")

    def folders(frame):
        return frame.library_tile("FOLDERS") and frame.blank_footer()

    def sd_card(frame):
        return frame.library_tile("SD CARD") and frame.blank_footer()

    def directory(frame):
        return frame.library("MUSIC") and frame.text(2, 25, "GROUP")

    def step(name, event, match, detents=0):
        browser.step(name, event, match, detents)
        return samples[-1]["mirror_ms"]

    mount_start = time.monotonic()
    times["mount_to_card_ready_ms"] = step("mount from Home", "select", folders)

    latest = None

    def poll_catalog():
        nonlocal latest
        current = Catalog.read(live)
        observed_ms = round(elapsed_ms(mount_start), 3)
        if latest is not None and (
            current.tracks < latest.tracks or current.folders < latest.folders
            or current.skipped < latest.skipped
            or ((latest.complete or latest.full) and current != latest)
        ):
            raise VerificationError("IDX1 catalog changed unexpectedly during the same mount")
        latest = current
        result["catalog"] = {**asdict(current), "observed_from_mount_select_ms": observed_ms}
        if not (current.complete or current.full):
            result["last_pending_catalog"] = result["catalog"]
        return current.complete or current.full

    terminal = poll_catalog()
    step("show SD Card source", "select", sd_card)
    directory_start = time.monotonic()
    times["first_directory_ms"] = step("open Folders to Music group", "select", directory)
    times["first_wav_highlight_ms"] = step(
        "highlight ECHO01.WAV", "rotate",
        lambda f: f.library("ECHO01") and f.text(2, 25, "WAV"), 1,
    )
    times["first_wav_from_open_folders_ms"] = round(elapsed_ms(directory_start), 3)
    if not terminal:
        terminal = poll_catalog()
    step("highlight ECHO02.WAV", "rotate",
         lambda f: f.library("ECHO02") and f.text(2, 25, "WAV"), 1)

    while not terminal and elapsed_ms(mount_start) < catalog_timeout * 1000:
        terminal = poll_catalog()
        if not terminal:
            time.sleep(0.1)
    if terminal:
        times["catalog_terminal_observed_ms"] = result["catalog"]["observed_from_mount_select_ms"]
        times["catalog_complete_observed_ms"] = (
            times["catalog_terminal_observed_ms"] if latest.complete else None
        )

    step("restore Music group highlight", "rotate", directory, -2)
    step("return to SD Card source", "back", sd_card)
    step("return to library views", "back", folders)
    step("return to Home", "back", Frame.home)
    repeat_start = time.monotonic()
    times["repeat_music_entry_ms"] = step("reopen the library", "select", folders)
    step("show repeat SD Card source", "select", sd_card)
    times["repeat_directory_ms"] = step("reopen Folders to Music group", "select", directory)
    times["repeat_visit_from_home_ms"] = round(elapsed_ms(repeat_start), 3)
    step("return to repeat SD Card source", "back", sd_card)
    step("return from repeat Folders", "back", folders)
    step("return from the repeat library visit", "back", Frame.home)
    final_health = live.diagnostics()
    result["final_health"] = asdict(final_health)
    if final_health.inputs != (first_health.inputs + len(samples)) & 0xffffffff:
        raise VerificationError("Unexpected diagnostic input count")
    uptime_delta = (final_health.uptime_ms - first_health.uptime_ms) & 0xffffffff
    if not 0 < uptime_delta < 2**31:
        raise VerificationError("Unexpected diagnostic uptime progression")
    if not terminal or times["catalog_terminal_observed_ms"] > catalog_timeout * 1000:
        raise VerificationError("Timed out waiting for IDX1 catalog completion or capacity limit")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--device", action="store_true", required=True,
                        help="explicitly access an OpenDAC Live or EchoLab Live HID device")
    parser.add_argument("--timeout", type=float, default=5, help="seconds per navigation step")
    parser.add_argument("--catalog-timeout", type=float, default=120,
                        help="catalog deadline in seconds from opening the library")
    args = parser.parse_args()
    if not 0 < args.timeout <= 60 or not 0 < args.catalog_timeout <= 3600:
        parser.error("timeouts must be positive and at most 60 s per step and 3600 s for catalog")

    result = {"source": "Live HID", "boot_ms": None, "samples": []}
    session_start = time.monotonic()
    try:
        with HidTransport() as transport:
            measure(Live(transport), session_start, args.timeout, args.catalog_timeout, result)
        result["ok"] = True
    except (OSError, VerificationError, ValueError) as error:
        result.update(ok=False, error=str(error))
    print(json.dumps(result, indent=2))
    return int(not result["ok"])


if __name__ == "__main__":
    sys.exit(main())
