"""Offline regression tests for the Phase 5 acceptance client."""

import argparse
import struct
import subprocess
import sys
import tempfile
import unittest
import wave
from pathlib import Path
from unittest.mock import MagicMock, patch

from phase5_verify import (
    ALBUM, ARTIST, FIRST, FONT, SECOND, Acceptance, Frame, HidTransport, Live, VerificationError, fixture,
)

NATIVE_MENU = None
ARM_MENU = None


def pixels(*labels):
    oled = bytearray(512)
    for x, y, label in labels:
        for char in label:
            if char != " ":
                for row, bits in enumerate(FONT[char], y):
                    for column in range(5):
                        if bits & (16 >> column):
                            oled[row // 8 * 128 + x + column] |= 1 << (row % 8)
            x += 4 if char == " " else 6
    return bytes(oled)


HOME = pixels((2, 0, "OPENDAC"), (25, 13, "PLAYER"))


def library(label, footer=""):
    return pixels((2, 0, "LIBRARY"), (2, 12, label), (2, 25, footer))


def library_rows(selected, *rows):
    icons = {
        "GROUP": (0x38, 0x28, 0x7f, 0x41, 0x41, 0x41, 0x7f),
        "FILE": (0x7c, 0x46, 0x5f, 0x51, 0x71, 0x41, 0x7f),
    }
    labels = [(15, row * 8, name) for row, (name, _) in enumerate(rows)]
    oled = bytearray(pixels((0, selected * 8, ">"), *labels))
    for row, (_, kind) in enumerate(rows):
        for y, mask in enumerate(icons[kind]):
            for x in range(7):
                if mask & (0x40 >> x):
                    oled[row * 128 + 6 + x] |= 1 << y
    return bytes(oled)


def library_tile(label, footer=""):
    return pixels((2, 0, "LIBRARY"), (25, 13, label), (2, 25, footer))


def track(name, *, kind="WAV", paused=False, phase=0, legacy=False, failed=False):
    if legacy:
        status = "PAUSED" if paused else "NOW PLAYING"
        header = ((2, 0, status), (2, 12, name))
    else:
        header = ((0, 0, name), (2, 8, "AUDIO ERROR" if failed else kind))
    oled = bytearray(pixels(*header, (2, 25, "0:00"), (103, 25, "0:20")))
    for x in range(2, 126):
        oled[256 + x] |= 1 << 5
    heights = ((2, 4, 6), (4, 6, 2), (6, 2, 4))[phase]
    bars = ((118, 6), (122, 6)) if paused else zip((117, 120, 123), heights)
    start = 0 if legacy else 128
    for x, height in bars:
        if not failed:
            oled[start + x:start + x + 2] = bytes([(0x7f << (7 - height)) & 0x7f]) * 2
    return bytes(oled)


class Replay:
    def __init__(self, steps=()):
        self.screen = HOME
        self.steps = list(steps)
        self.sets = []
        self.inputs = 0
        self.revision = 1
        self.stale = False
        self.torn = False
        self.uptime = 100

    def set_report(self, data):
        self.sets.append(data)
        version, opcode, seq = struct.unpack_from("<BBH", data)
        if version != 1 or len(data) != 64:
            raise AssertionError(data)
        payload = b""
        if opcode == 1:
            payload = struct.pack("<IB", self.revision, 2)
        elif opcode == 2:
            expected, self.screen = self.steps.pop(0)
            if data[4:] != expected.ljust(60, b"\0"):
                raise AssertionError(data)
            self.inputs += 1
            self.revision += 1
        elif opcode == 3:
            index = data[4]
            if self.torn and index == 3:
                self.torn = False
                self.revision += 1
            payload = struct.pack("<IB", self.revision, index) + self.screen[index * 32:][:32]
        elif opcode == 4:
            self.uptime += 1
            payload = struct.pack("<IIIBB3s", self.uptime, self.inputs, self.revision,
                                  2, 1, bytes.fromhex("431310"))
        else:
            raise AssertionError(f"Unexpected opcode {opcode}")
        self.reply = (struct.pack("<BBH", 1, opcode | 0x80, seq) + payload).ljust(64, b"\0")

    def get_report(self):
        if self.stale:
            self.stale = False
            return bytes(64)
        return self.reply


SELECT, BACK, PLAY, NEXT = b"\x02", b"\x03", b"\x04", b"\x07"
RIGHT, LEFT = struct.pack("<Bi", 1, 1), struct.pack("<Bi", 1, -1)
RIGHT_TWO, LEFT_TWO = struct.pack("<Bi", 1, 2), struct.pack("<Bi", 1, -2)


class Phase5Test(unittest.TestCase):
    def test_library_match_follows_cursor_and_distinguishes_folder_from_file(self):
        rows = (("MUSIC", "GROUP"), ("ECHO01", "FILE"), ("ECHO02", "FILE"),
                ("GRACIE ABRAMS", "GROUP"))
        for selected, (title, kind) in enumerate(rows):
            with self.subTest(selected=selected):
                frame = Frame(1, 2, library_rows(selected, *rows))
                self.assertEqual(frame.library_cursor(), selected)
                self.assertTrue(frame.selected_library_row(title, kind, legacy=False))
                self.assertFalse(frame.selected_library_row(title[:-1], kind))
                for neighbor, _ in rows:
                    self.assertEqual(frame.selected_library_row(neighbor), neighbor == title)
                self.assertFalse(frame.selected_library_row(title, "FILE" if kind == "GROUP" else "GROUP"))

        multiple = bytearray(library_rows(0, *rows))
        multiple[128:133] = multiple[:5]
        self.assertFalse(Frame(1, 2, multiple).selected_library_row("MUSIC", "GROUP"))

    def test_library_matches_a_full_final_glyph_and_legacy_footer(self):
        visible = "ABCDEFGHIJKLMNOPQRS"
        frame = Frame(1, 2, library_rows(0, (visible, "FILE")))
        self.assertTrue(frame.selected_library_row(visible.lower() + "U", "WAV"))
        self.assertFalse(frame.selected_library_row(visible.lower()[:-1] + "U", "WAV"))

        frame = Frame(1, 2, library("ECHO01", "WAV"))
        self.assertTrue(frame.selected_library_row("ECHO01", "WAV"))
        self.assertFalse(frame.selected_library_row("ECHO01", "FLAC"))
        self.assertFalse(frame.selected_library_row("ECHO01", "WAV", legacy=False))
        self.assertTrue(Frame(1, 2, library("ECHO01", "TRACK")).selected_library_row("ECHO01", "FILE"))
        for screen in (library_tile("FOLDERS", "NO CARD"), library("EMPTY LIST", "CLICK RETRY"),
                       track("ECHO01")):
            self.assertFalse(Frame(1, 2, screen).selected_library_row())

    def test_now_playing_requires_full_title_format_progress_and_transport(self):
        for phase in range(3):
            frame = Frame(1, 2, track("ECHO01", kind="WAV 1536 KBPS", phase=phase))
            self.assertTrue(frame.now_playing("ECHO01", "WAV"))
            self.assertTrue(frame.now_playing("ECHO01", "WAV 1536 KBPS"))
            self.assertTrue(frame.total_time("0:20"))
            self.assertFalse(frame.now_playing("ECHO0", "WAV"))
            self.assertFalse(frame.now_playing("ECHO01", "FLAC"))
            self.assertFalse(frame.now_playing("ECHO01", "WAV", paused=True))
            broken = bytearray(frame.pixels)
            broken[256 + 63] = 0
            self.assertFalse(Frame(1, 2, bytes(broken)).now_playing("ECHO01", "WAV"))

        paused = Frame(1, 2, track("ECHO01", paused=True))
        self.assertTrue(paused.now_playing("ECHO01", "WAV", paused=True))
        self.assertFalse(paused.now_playing("ECHO01", "WAV"))

        legacy = Frame(1, 2, track("ECHO01", legacy=True))
        self.assertFalse(legacy.now_playing("ECHO01", "WAV"))
        self.assertTrue(legacy.now_playing("ECHO01", "WAV", legacy=True))

        failed = Frame(1, 2, track("ECHO01", failed=True))
        self.assertTrue(failed.audio_error())
        self.assertFalse(failed.now_playing("ECHO01", "WAV"))
        self.assertFalse(Frame(1, 2, pixels((2, 8, "AUDIO ERROR"))).audio_error())

    def test_hid_transport_accepts_exact_pairs_and_usage(self):
        hid = MagicMock()
        with patch.dict(sys.modules, {"hid": hid}):
            for vendor, product in (("OpenDAC", "OpenDAC Live"), ("EchoLab", "EchoLab Live")):
                item = dict(manufacturer_string=vendor, product_string=product,
                            usage_page=0xff31, usage=1, path=b"valid")
                other_brand = "EchoLab" if vendor == "OpenDAC" else "OpenDAC"
                hid.enumerate.return_value = [
                    {**item, "manufacturer_string": other_brand, "path": b"mixed"},
                    {**item, "usage": 2, "path": b"other"},
                    item,
                ]
                with HidTransport():
                    hid.device.return_value.open_path.assert_called_with(b"valid")
                hid.enumerate.assert_called_with(0x1209, 1)
                hid.device.reset_mock()
                hid.enumerate.return_value.pop()
                with self.assertRaises(VerificationError):
                    with HidTransport():
                        self.fail("opened an interface with an unexpected identity")
                hid.device.assert_not_called()

    def test_home_requires_the_library_entry_and_brand(self):
        for brand, title, expected in (
            ("OPENDAC", "PLAYER", True),
            ("OPENDAC", "MUSIC", True),
            ("ECHOLAB", "MUSIC", True),
            ("OPENDAC", "TOOLS", False),
            ("LIBRARY", "PLAYER", False),
        ):
            with self.subTest(brand=brand, title=title):
                frame = Frame(1, 0, pixels((2, 0, brand), (25, 13, title)))
                self.assertEqual(frame.home(), expected)

    def test_scope_check_requires_fixture_and_never_replays_uncertain_play(self):
        import contextlib
        import io
        from scope_check import check

        wrong = Replay()
        with self.assertRaises(VerificationError):
            check(Live(wrong), False)
        self.assertEqual(wrong.inputs, 0)

        class Interrupted(Replay):
            def set_report(self, data):
                if data[1] == 18:
                    raise VerificationError("PCM1 unavailable")
                super().set_report(data)

        session = Interrupted([(b"\x04", track("ECHO01"))])
        session.screen = library_rows(0, ("ECHO01", "FILE"))
        with contextlib.redirect_stdout(io.StringIO()), self.assertRaisesRegex(
                VerificationError, "PCM1 unavailable"):
            check(Live(session), True)
        self.assertEqual(session.inputs, 1)


    def run_scenario(self, scenario, steps, rounds=1):
        samples = []
        replay = Replay(steps * rounds)
        diag = Acceptance(Live(replay), 0.5, samples).run(scenario, rounds)
        self.assertFalse(replay.steps)
        self.assertEqual(diag["after"]["inputs"], len(steps) * rounds)
        self.assertEqual(len(samples), len(steps) * rounds)
        self.assertTrue(all(row["ack_ms"] <= row["mirror_ms"] for row in samples))

    def test_no_card_stays_silent_through_repeated_entry(self):
        folders = library_tile("FOLDERS", "NO CARD")
        steps = [(SELECT, folders), (RIGHT, library_tile("FILES")), (LEFT, folders), (BACK, HOME)]
        self.run_scenario("no-card", steps, rounds=2)

    def test_music_navigation_and_opt_in_playback(self):
        folders, source = library_tile("FOLDERS"), library_tile("SD CARD")
        files, artists = library_tile("FILES"), library_tile("ARTISTS")
        rows = ((FIRST, "FILE"), (SECOND, "FILE"))
        first, second = (library_rows(index, *rows) for index in range(2))
        entry = [(SELECT, folders), (RIGHT, files), (LEFT, folders),
                 (SELECT, source), (SELECT, first), (RIGHT, second), (LEFT, first)]
        play = [(PLAY, track(FIRST)), (PLAY, track(FIRST, paused=True)),
                (PLAY, track(FIRST)), (NEXT, track(SECOND)),
                (BACK, second), (LEFT, first)]
        artist_group = library_rows(0, (ARTIST, "GROUP"))
        album_group = library_rows(0, (ALBUM, "GROUP"))
        exit_steps = [(BACK, source), (BACK, folders), (RIGHT_TWO, artists), (SELECT, artist_group),
                      (SELECT, album_group), (SELECT, first), (BACK, album_group),
                      (BACK, artist_group), (BACK, artists), (LEFT_TWO, folders), (BACK, HOME)]
        self.run_scenario("card", entry + exit_steps)
        self.run_scenario("playback", entry + play + exit_steps, rounds=2)

    def test_card_does_not_select_a_track_disguised_as_a_group(self):
        folders, source = library_tile("FOLDERS"), library_tile("SD CARD")
        files, artists = library_tile("FILES"), library_tile("ARTISTS")
        first, second = library(FIRST, "WAV"), library(SECOND, "WAV")
        steps = [(SELECT, folders), (RIGHT, files), (LEFT, folders),
                 (SELECT, source), (SELECT, first), (RIGHT, second), (LEFT, first),
                 (BACK, source), (BACK, folders), (RIGHT_TWO, artists), (SELECT, library(ARTIST, "WAV"))]
        replay = Replay(steps)
        with self.assertRaisesRegex(VerificationError, "first artist"):
            Acceptance(Live(replay), 0.5, []).run("card", 1)
        self.assertEqual(replay.inputs, len(steps))

    def test_native_no_card_frames(self):
        if NATIVE_MENU is None:
            self.skipTest("pass --native-menu to check the host Rust renderer")
        commands = [
            ((), Frame.home),
            (("select",), lambda f: f.library_tile("FOLDERS") and f.text(2, 25, "NO CARD")),
            (("select", "right"), lambda f: f.library_tile("FILES")),
            (("select", "right", "left"), lambda f: f.library_tile("FOLDERS")),
            (("select", "select"), lambda f: f.library_tile("SD CARD")),
            (("select", "back"), Frame.home),
        ]
        for events, matches in commands:
            with self.subTest(events=events):
                rendered = subprocess.check_output([NATIVE_MENU, *events], text=True, timeout=5)
                frame = Frame(1, 0, bytes.fromhex(rendered))
                self.assertEqual(len(frame.pixels), 512)
                self.assertTrue(matches(frame))

    def test_thumb_no_card_live_reports(self):
        if ARM_MENU is None:
            self.skipTest("pass --arm-menu to replay the linked Thumb image")
        emulator_path = Path(__file__).resolve().parents[1] / "board" / "hello"
        sys.path.insert(0, str(emulator_path))
        try:
            from live_rail_verify import RailBoard, quiet
            from live_size_verify import map_scratch
            from live_verify import PLAYER_PROFILE, load_image
            from rx_cases import cases
        finally:
            sys.path.remove(str(emulator_path))

        image = load_image(ARM_MENU, profile=PLAYER_PROFILE)
        status, tx, _, error = next(case[1:] for case in cases() if case[0] == "no flags")
        board = RailBoard(image, status, tx, error)
        map_scratch(board)
        board.wait(lambda: board.menu_started, "muted boot", steps=1, instructions=16_000_000)
        board.enumerate()

        class EmulatedTransport:
            def set_report(self, report):
                board.control(0x21, 9, 0x0300, length=64, payload=report)

            def get_report(self):
                return board.control(0xA1, 1, 0x0300, length=64)

        samples = []
        Acceptance(Live(EmulatedTransport()), 20, samples).run("no-card", 1)
        self.assertEqual(len(samples), 4)
        quiet(board, "Music navigation stayed silent")

    def test_stale_reads_do_not_replay_input_and_sequence_wraps(self):
        replay = Replay([(SELECT, HOME)])
        live = Live(replay)
        live.sequence = 65535
        replay.stale = True
        live.input("select")
        live.status()
        self.assertEqual(replay.inputs, 1)
        self.assertEqual([packet[:4] for packet in replay.sets],
                         [bytes.fromhex("0102ffff"), bytes.fromhex("01010000")])

    def test_torn_frame_retries_and_checks_fresh_revision(self):
        replay = Replay()
        live = Live(replay)
        replay.torn = True
        self.assertIsNone(live.frame(live.status()))
        self.assertEqual(live.frame(live.status()), Frame(2, 2, HOME))

    def test_rejects_bad_padding_and_wrong_starting_screen(self):
        replay = Replay()
        read = replay.get_report
        replay.get_report = lambda: read()[:-1] + b"\x01"
        with self.assertRaisesRegex(VerificationError, "malformed"):
            Live(replay).status()

        replay = Replay()
        replay.screen = bytes(512)
        with self.assertRaisesRegex(VerificationError, "Home"):
            Acceptance(Live(replay), 0.02, []).run("card", 1)
        self.assertEqual(replay.inputs, 0)

    def test_playback_requires_ready_audio_before_input(self):
        replay = Replay()
        read = replay.get_report

        def unavailable():
            reply = read()
            if reply[1] == 0x84:
                return reply[:16] + b"\0" + reply[17:]
            return reply

        replay.get_report = unavailable
        with self.assertRaisesRegex(VerificationError, "audio capability"):
            Acceptance(Live(replay), 0.5, []).run("playback", 1)
        self.assertEqual(replay.inputs, 0)

    def test_fixture_is_pcm16_stereo_silence(self):
        with tempfile.TemporaryDirectory() as scratch:
            path = Path(scratch) / "fixture"
            fixture(path)
            for title in (FIRST, SECOND):
                with wave.open(str(path / (title + ".WAV"))) as pcm:
                    self.assertEqual(pcm.getparams()[:4], (2, 2, 48000, 960000))
                    self.assertEqual(pcm.readframes(960000), bytes(3840000))
            with self.assertRaises(FileExistsError):
                fixture(path)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--native-menu", type=Path)
    parser.add_argument("--arm-menu", type=Path)
    args, rest = parser.parse_known_args()
    NATIVE_MENU = args.native_menu.resolve() if args.native_menu else None
    ARM_MENU = args.arm_menu.resolve() if args.arm_menu else None
    unittest.main(argv=[sys.argv[0], *rest])
