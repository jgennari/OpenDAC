"""Host-side Phase 5 Music acceptance using Live v1."""

import argparse
from dataclasses import asdict, dataclass
import json
from pathlib import Path
import struct
import sys
import time
import zlib

from live_identity import LIVE_IDENTITIES

REPORT_SIZE = 64
PAGE_COUNT = 16
PAGE_SIZE = 32
ARTIST, ALBUM, FIRST, SECOND = "BENCH ARTIST", "BENCH ALBUM", "SILENCE1", "SILENCE2"
# The 5x7 glyph rows used by the firmware renderer in src/ui/display.rs.
FONT = {
    ":": (0, 0, 4, 0, 4, 0, 0),
    "0": (14, 17, 17, 17, 17, 17, 14),
    "1": (4, 12, 4, 4, 4, 4, 14),
    "2": (14, 17, 1, 2, 4, 8, 31),
    "3": (30, 1, 1, 14, 1, 1, 30),
    "4": (2, 6, 10, 18, 31, 2, 2),
    "5": (31, 16, 16, 30, 1, 1, 30),
    "6": (14, 16, 16, 30, 17, 17, 14),
    "7": (31, 1, 2, 4, 8, 8, 8),
    "8": (14, 17, 17, 14, 17, 17, 14),
    "9": (14, 17, 17, 15, 1, 1, 14),
    "A": (14, 17, 17, 31, 17, 17, 17),
    "B": (30, 17, 17, 30, 17, 17, 30),
    "C": (14, 17, 16, 16, 16, 17, 14),
    "D": (30, 17, 17, 17, 17, 17, 30),
    "E": (31, 16, 16, 30, 16, 16, 31),
    "F": (31, 16, 16, 30, 16, 16, 16),
    "G": (14, 17, 16, 23, 17, 17, 15),
    "H": (17, 17, 17, 31, 17, 17, 17),
    "I": (14, 4, 4, 4, 4, 4, 14),
    "J": (7, 2, 2, 2, 2, 18, 12),
    "K": (17, 18, 20, 24, 20, 18, 17),
    "L": (16, 16, 16, 16, 16, 16, 31),
    "M": (17, 27, 21, 21, 17, 17, 17),
    "N": (17, 25, 21, 19, 17, 17, 17),
    "O": (14, 17, 17, 17, 17, 17, 14),
    "P": (30, 17, 17, 30, 16, 16, 16),
    "Q": (14, 17, 17, 17, 21, 18, 13),
    "R": (30, 17, 17, 30, 20, 18, 17),
    "S": (15, 16, 16, 14, 1, 1, 30),
    "T": (31, 4, 4, 4, 4, 4, 4),
    "U": (17, 17, 17, 17, 17, 17, 14),
    "V": (17, 17, 17, 17, 17, 10, 4),
    "W": (17, 17, 17, 21, 21, 21, 10),
    "X": (17, 17, 10, 4, 10, 17, 17),
    "Y": (17, 17, 10, 4, 4, 4, 4),
    "Z": (31, 1, 2, 4, 8, 16, 31),
    "%": (25, 26, 2, 4, 8, 11, 19),
    ">": (16, 8, 4, 2, 4, 8, 16),
    "-": (0, 0, 0, 31, 0, 0, 0),
    ".": (0, 0, 0, 0, 0, 12, 12),
    "?": (14, 17, 1, 2, 4, 0, 4),
    "#": (10, 10, 31, 10, 31, 10, 10),
}

LIBRARY_FILE_KINDS = ("WAV", "FLAC", "MP3", "TRACK")


def glyph_columns(rows, width):
    return bytes(sum(((bits >> (width - 1 - x)) & 1) << y
                     for y, bits in enumerate(rows)) for x in range(width))


LIBRARY_CURSOR = glyph_columns(FONT[">"], 5)
LIBRARY_ICONS = {
    "GROUP": glyph_columns((0x38, 0x28, 0x7f, 0x41, 0x41, 0x41, 0x7f), 7),
    "FILE": glyph_columns((0x7c, 0x46, 0x5f, 0x51, 0x71, 0x41, 0x7f), 7),
}


class VerificationError(Exception):
    pass


@dataclass(frozen=True)
class Diagnostics:
    uptime_ms: int
    inputs: int
    revision: int
    flags: int
    dac_id: str | None


@dataclass(frozen=True)
class Frame:
    revision: int
    flags: int
    pixels: bytes

    def text(self, x, y, label):
        """Match the whole glyph region, including blank pixels and spacing."""
        for char in label:
            rows = FONT[char] if char != " " else (0,) * 7
            width = 6 if char != " " else 4
            if x + width > 128 or y + 7 > 32:
                return False
            for row, bits in enumerate(rows, y):
                for column in range(width):
                    byte = self.pixels[row // 8 * 128 + x + column]
                    expected = column < 5 and bool(bits & (16 >> column))
                    if bool(byte & (1 << (row % 8))) != expected:
                        return False
            x += width
        return True

    def home(self):
        return self.player_home() or self.legacy_home()

    def player_home(self):
        return self.text(2, 0, "OPENDAC") and self.text(25, 13, "PLAYER")

    def legacy_home(self):
        return self.text(25, 13, "MUSIC") and (
            self.text(2, 0, "OPENDAC") or self.text(2, 0, "ECHOLAB")
        )

    def library(self, label):
        return self.text(2, 0, "LIBRARY") and self.text(2, 12, label)

    def library_cursor(self):
        """Return the page row carrying the sole headerless list cursor."""
        rows = [self.pixels[start:start + 6] for start in range(0, 512, 128)]
        cursors = [i for i, pixels in enumerate(rows) if pixels == LIBRARY_CURSOR + b"\0"]
        if len(cursors) == 1 and all(not any(pixels) or i == cursors[0]
                                     for i, pixels in enumerate(rows)):
            return cursors[0]
        return None

    def selected_library_row(self, label=None, kind=None, *, legacy=True):
        """Match the selected row using the display title with any audio suffix stripped.

        Headerless lists use one file icon for all formats. The legacy footer
        distinguishes formats when a specific kind is supplied.
        """
        row = self.library_cursor()
        if row is None:
            if not legacy or not self.text(2, 0, "LIBRARY"):
                return False
            kinds = ("GROUP", "FOLDER", *LIBRARY_FILE_KINDS) if kind is None else (
                LIBRARY_FILE_KINDS if kind == "FILE" else (kind,)
            )
            return any(self.text(2, 25, footer + " ") for footer in kinds) and (
                label is None or self.text(2, 12, label.rstrip() + " ")
            )

        page = self.pixels[row * 128:(row + 1) * 128]
        icon = page[6:13]
        expected_icon = "GROUP" if kind in ("GROUP", "FOLDER") else "FILE"
        if icon not in LIBRARY_ICONS.values():
            return False
        if kind is not None and icon != LIBRARY_ICONS[expected_icon]:
            return False
        if any(page[13:15]):
            return False
        if label is None:
            return True

        x = 15
        for char in label:
            if "a" <= char <= "z":
                char = char.upper()
            if char == "_":
                char = " "
            if char == " ":
                columns = bytes(4)
            else:
                if char not in "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-.#":
                    char = "?"
                columns = glyph_columns(FONT[char], 5) + b"\0"
            # The final glyph may consume the last column without its spacer.
            if x + len(columns) > 129:
                break
            columns = columns[:128 - x]
            if page[x:x + len(columns)] != columns:
                return False
            x += len(columns)
        return not any(page[x:])

    def library_tile(self, label):
        return self.text(2, 0, "LIBRARY") and self.text(25, 13, label)

    def blank_footer(self):
        return not any(byte & 0xfe for byte in self.pixels[384:512])

    def _progress_rule(self):
        return all(byte & 0x20 for byte in self.pixels[258:382])

    def now_playing(self, name, metadata, *, paused=False, legacy=False):
        """Identify a short fixture title, source format and transport icon."""
        if not self._progress_rule():
            return False
        # SSD1306 page 1, columns 117 through 124. The bars end at bit 6.
        icon = self.pixels[245:253]
        if paused:
            icons = (bytes((0, 126, 126, 0, 0, 126, 126, 0)),)
        else:
            icons = (bytes((a, a, 0, b, b, 0, c, c))
                     for a, b, c in ((96, 120, 126), (120, 126, 96), (126, 96, 120)))
        title_end = sum(4 if char == " " else 6 for char in name)
        if (icon in icons and self.text(0, 0, name)
                and not any(self.pixels[title_end:128])
                and self.text(2, 8, metadata + " ")):
            return True
        if not legacy:
            return False
        return self._legacy_track("PAUSED" if paused else "NOW PLAYING", name)

    def _legacy_track(self, status, name):
        def lit(x, y):
            return bool(self.pixels[y // 8 * 128 + x] & (1 << (y % 8)))

        return (self.text(2, 0, status) and self.text(2, 12, name + " ")
                and any(lit(x, y) for x in range(117, 125) for y in range(1, 7)))

    def audio_error(self):
        return self.text(2, 0, "AUDIO ERROR") or (
            self._progress_rule() and self.text(2, 8, "AUDIO ERROR ")
        )

    def total_time(self, label):
        return self.text(127 - 6 * len(label), 25, label)


class Live:
    def __init__(self, transport):
        self.transport = transport
        self.sequence = 0

    def exchange(self, opcode, payload, end):
        header = struct.pack("<BBH", 1, opcode, self.sequence)
        self.sequence = (self.sequence + 1) & 0xffff
        self.transport.set_report((header + payload).ljust(REPORT_SIZE, b"\0"))
        # The firmware can still be preparing its reply. Retry only GET.
        for attempt in range(3):
            if attempt:
                time.sleep(0.002)
            reply = self.transport.get_report()
            if len(reply) != REPORT_SIZE:
                raise VerificationError(f"Unexpected Live report length {len(reply)}")
            if reply[0] != 1 or reply[2:4] != header[2:4]:
                continue
            if reply[1] != (opcode | 0x80) or any(reply[end:]):
                raise VerificationError(f"Rejected or malformed Live reply to opcode {opcode:#04x}")
            return reply
        raise VerificationError(f"No matching Live reply to opcode {opcode:#04x}")

    def status(self):
        return struct.unpack_from("<IB", self.exchange(1, b"", 9), 4)

    def diagnostics(self):
        uptime, inputs, revision, flags, has_dac, dac = struct.unpack_from(
            "<IIIBB3s", self.exchange(4, b"", 21), 4
        )
        if has_dac not in (0, 1) or (not has_dac and any(dac)):
            raise VerificationError("Invalid Live DAC identity")
        return Diagnostics(uptime, inputs, revision, flags, dac.hex() if has_dac else None)

    def input(self, event, detents=0):
        code = {"rotate": 1, "select": 2, "back": 3, "play": 4, "previous": 6, "next": 7}[event]
        payload = bytes((code,))
        if event == "rotate":
            payload += struct.pack("<i", detents)
        self.exchange(2, payload, 4)

    def frame(self, status):
        revision, flags = status
        pixels = bytearray()
        for index in range(PAGE_COUNT):
            reply = self.exchange(3, bytes((index,)), 9 + PAGE_SIZE)
            page_revision, page_index = struct.unpack_from("<IB", reply, 4)
            if page_index != index:
                raise VerificationError(f"Expected Live page {index}, received {page_index}")
            if page_revision != revision:
                return None
            pixels.extend(reply[9:9 + PAGE_SIZE])
        if self.status() != status:
            return None
        return Frame(revision, flags, bytes(pixels))


class HidTransport:
    """Python hidapi uses a leading zero for unnumbered feature report writes."""

    def __enter__(self):
        try:
            import hid
        except ImportError as error:
            raise VerificationError("Device mode requires the Python hidapi package") from error
        matches = [
            item for item in hid.enumerate(0x1209, 0x0001)
            if (item.get("manufacturer_string"), item.get("product_string")) in LIVE_IDENTITIES
            and item.get("usage_page") == 0xff31
            and item.get("usage") == 1
        ]
        if len(matches) != 1:
            raise VerificationError(f"Expected one Live HID interface, found {len(matches)}")
        self.device = hid.device()
        self.device.open_path(matches[0]["path"])
        return self

    def __exit__(self, *_):
        self.device.close()

    def set_report(self, report):
        if self.device.send_feature_report(b"\0" + report) != REPORT_SIZE + 1:
            raise VerificationError("Live SET_REPORT did not complete")

    def get_report(self):
        reply = bytes(self.device.get_feature_report(0, REPORT_SIZE + 1))
        if len(reply) == REPORT_SIZE + 1 and reply[0] == 0:
            return reply[1:]
        return reply


def elapsed_ms(start):
    return (time.monotonic() - start) * 1000


class Acceptance:
    def __init__(self, live, timeout, samples):
        self.live = live
        self.timeout = timeout
        self.samples = samples
        self.current = None

    def wait(self, name, matches, start, previous=None):
        cached = None
        while elapsed_ms(start) < self.timeout * 1000:
            status = self.live.status()
            if status[0] != previous and status != cached:
                frame = self.live.frame(status)
                if frame is not None:
                    cached = status
                    self.current = frame
                    if matches(frame) and elapsed_ms(start) < self.timeout * 1000:
                        return frame
            time.sleep(0.005)
        detail = ""
        if self.current is not None:
            detail = f" (last revision {self.current.revision}, CRC32 {zlib.crc32(self.current.pixels):08x})"
        raise VerificationError(f"Timed out waiting for {name}{detail}")

    def step(self, name, event, matches, detents=0, budget=None):
        revision = self.current.revision
        start = time.monotonic()
        self.live.input(event, detents)
        ack = elapsed_ms(start)
        frame = self.wait(name, matches, start, revision)
        visible = elapsed_ms(start)
        self.samples.append({
            "step": name, "ack_ms": round(ack, 3), "mirror_ms": round(visible, 3),
            "revision": frame.revision, "frame_crc32": f"{zlib.crc32(frame.pixels):08x}",
            "budget_ms": budget, "within_budget": None if budget is None else visible <= budget,
        })

    def run(self, scenario, rounds):
        live = self.live
        first = live.diagnostics()
        self.wait("Home with Player or Music selected", Frame.home, time.monotonic())
        has_card = scenario != "no-card"

        def folders(frame):
            return frame.library_tile("FOLDERS") and (
                frame.blank_footer() if has_card else frame.text(2, 25, "NO CARD")
            )

        def sd_card(frame):
            return frame.library_tile("SD CARD") and frame.blank_footer()

        if scenario == "playback" and (first.dac_id != "431310" or not first.flags & 2):
            raise VerificationError("Playback requires DAC 43 13 10 and the audio capability flag")

        for _ in range(rounds):
            self.step("open the library", "select", folders, budget=1000)
            self.step("highlight Files", "rotate", lambda f: f.library_tile("FILES"), 1, 100)
            self.step("highlight Folders", "rotate", folders, -1, 100)
            if has_card:
                self.step("show SD Card source", "select", sd_card, budget=100)
                self.step("first selectable WAV", "select",
                          lambda f: f.selected_library_row(FIRST, "WAV"), budget=1000)
                self.step("highlight second WAV", "rotate",
                          lambda f: f.selected_library_row(SECOND, "WAV"), 1, 100)
                self.step("highlight first WAV", "rotate",
                          lambda f: f.selected_library_row(FIRST, "WAV"), -1, 100)
                if scenario == "playback":
                    self.playback()
                    self.step("restore first WAV highlight", "rotate",
                              lambda f: f.selected_library_row(FIRST, "WAV"), -1, 100)
                self.step("return to SD Card source", "back", sd_card, budget=100)
                self.step("return to library views", "back", folders, budget=100)
                self.metadata(folders)
            self.step("return to Home", "back", Frame.home, budget=100)
        last = live.diagnostics()
        expected = (first.inputs + len(self.samples)) & 0xffffffff
        uptime_delta = (last.uptime_ms - first.uptime_ms) & 0xffffffff
        if last.inputs != expected or not 0 < uptime_delta < 2**31:
            raise VerificationError("Unexpected diagnostic input count or uptime on completion")
        if (last.revision, last.flags) != (self.current.revision, self.current.flags):
            raise VerificationError("Final diagnostics disagree with the Home snapshot")
        return {"before": asdict(first), "after": asdict(last)}

    def metadata(self, folders):
        def artists_view(frame):
            return frame.library_tile("ARTISTS") and frame.blank_footer()

        def artist_group(frame):
            return frame.selected_library_row(ARTIST, "GROUP")

        def album_group(frame):
            return frame.selected_library_row(ALBUM, "GROUP")

        self.step("highlight Artists for lookup", "rotate", artists_view, 2, 100)
        self.step("first artist", "select", artist_group, budget=1000)
        self.step("artist album", "select", album_group, budget=1000)
        self.step("album track", "select", lambda f: f.selected_library_row(FIRST, "FILE"), budget=1000)
        self.step("return to artist album", "back", album_group, budget=100)
        self.step("return to artists list", "back", artist_group, budget=100)
        self.step("return to Artists view", "back", artists_view, budget=100)
        self.step("restore Folders highlight", "rotate", folders, -2, 100)

    def playback(self):
        def playing(frame):
            return frame.now_playing(FIRST, "WAV", legacy=True) and frame.total_time("0:20")

        def paused(frame):
            return frame.now_playing(FIRST, "WAV", paused=True, legacy=True) and frame.total_time("0:20")

        def next_track(frame):
            return frame.now_playing(SECOND, "WAV", legacy=True) and frame.total_time("0:20")

        cleanup = True
        try:
            self.step("show Now Playing", "play", playing)
            self.step("show Paused", "play", paused, budget=100)
            self.step("show resumed playback", "play", playing, budget=100)
            self.step("show next track", "next", next_track)
            cleanup = False  # Do not replay Stop if its outcome is uncertain.
            self.step("show browser after Stop", "back",
                      lambda f: f.selected_library_row(SECOND, "WAV"), budget=100)
        finally:
            if cleanup:
                try:
                    self.live.input("back")
                except (OSError, VerificationError, ValueError) as error:
                    print(f"Library cleanup could not be confirmed: {error}", file=sys.stderr)


def riff_chunk(tag, data):
    return tag + struct.pack("<I", len(data)) + data + bytes(len(data) % 2)


def fixture(folder):
    folder.mkdir(parents=True, exist_ok=False)
    fmt = riff_chunk(b"fmt ", struct.pack("<HHIIHH", 1, 2, 48000, 192000, 4, 16))
    pcm = riff_chunk(b"data", bytes(20 * 192000))
    for index, title in enumerate((FIRST, SECOND), 1):
        fields = {b"INAM": title, b"IART": ARTIST, b"IPRD": ALBUM, b"ITRK": str(index)}
        tags = b"INFO" + b"".join(riff_chunk(tag, value.encode("ascii") + b"\0")
                                  for tag, value in fields.items())
        content = b"WAVE" + fmt + riff_chunk(b"LIST", tags) + pcm
        (folder / (title + ".WAV")).write_bytes(riff_chunk(b"RIFF", content))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command", required=True)
    make = subparsers.add_parser("fixture", help="generate two silent WAV files in a new directory")
    make.add_argument("directory", type=Path)
    device = subparsers.add_parser("device", help="explicitly access the Live HID device")
    device.add_argument("--scenario", choices=("no-card", "card", "playback"), default="no-card")
    device.add_argument("--confirm-silent-fixture-and-empty-jack", action="store_true")
    device.add_argument("--rounds", type=int, default=1)
    device.add_argument("--timeout", type=float, default=5, help="host deadline in seconds per step")
    device.add_argument("--enforce-budgets", action="store_true")
    args = parser.parse_args()
    if args.command == "fixture":
        try:
            fixture(args.directory)
        except OSError as error:
            parser.exit(1, f"{error}\n")
        return 0
    if not 1 <= args.rounds <= 100 or not 0 < args.timeout <= 60:
        device.error("rounds must be 1–100 and timeout must be greater than 0 and at most 60 seconds")
    if args.scenario == "playback" and not args.confirm_silent_fixture_and_empty_jack:
        device.error("playback requires the generated silent files and a disconnected output jack")

    samples = []
    result = {"scenario": args.scenario, "samples": samples}
    try:
        with HidTransport() as transport:
            result.update(Acceptance(Live(transport), args.timeout, samples).run(
                args.scenario, args.rounds
            ))
        result["over_budget"] = sum(sample["within_budget"] is False for sample in samples)
        if args.enforce_budgets and result["over_budget"]:
            raise VerificationError("One or more mirror latency budgets were exceeded")
        result["ok"] = True
    except (OSError, VerificationError, ValueError) as error:
        result.update(ok=False, error=str(error))
    print(json.dumps(result, indent=2))
    return int(not result["ok"])


if __name__ == "__main__":
    sys.exit(main())
