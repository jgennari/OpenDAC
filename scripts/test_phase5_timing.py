"""Offline Live wire replay for the Phase 5 timing client."""

import argparse
import json
from pathlib import Path
import struct
import sys
import time
import unittest
from unittest.mock import patch

from phase5_test import BACK, HOME, RIGHT, SELECT, Replay, library, library_rows, library_tile
from phase5_timing import Catalog, measure
from phase5_verify import Live, VerificationError

ARM_MENU = None
READY = library_tile("FOLDERS")
SOURCE = library_tile("SD CARD")
ROWS = (("MUSIC", "GROUP"), ("ECHO01", "FILE"), ("ECHO02", "FILE"))
MUSIC, FIRST, SECOND = (library_rows(index, *ROWS) for index in range(3))
RESTORE = struct.pack("<Bi", 1, -2)
STEPS = [
    (SELECT, READY), (SELECT, SOURCE), (SELECT, MUSIC), (RIGHT, FIRST), (RIGHT, SECOND),
    (RESTORE, MUSIC), (BACK, SOURCE), (BACK, READY), (BACK, HOME),
    (SELECT, READY), (SELECT, SOURCE), (SELECT, MUSIC), (BACK, SOURCE), (BACK, READY), (BACK, HOME),
]


class TimingReplay(Replay):
    def __init__(self, steps=STEPS, terminal=(2, 4, 1, 0, 3)):
        super().__init__(steps)
        self.terminal = terminal
        self.now = 0
        self.catalog_requests = 0

    def set_report(self, data):
        if data[1] != 19:
            return super().set_report(data)
        self.sets.append(data)
        if data[0] != 1 or len(data) != 64 or any(data[4:]):
            raise AssertionError("IDX1 requires a v1 request with a zero payload")
        self.catalog_requests += 1
        fields = (0, 0, 0, 0, 0)
        if self.inputs:
            fields = self.terminal if self.catalog_requests >= 5 else (1, 2, 0, 0, 1)
        self.reply = (b"\x01\x93" + data[2:4] + b"IDX1" + struct.pack("<5I", *fields)).ljust(64, b"\0")

    def get_report(self):
        self.now += 0.001
        return super().get_report()

    def sleep(self, delay):
        self.now += delay

    def run(self, result, timeout=1, catalog_timeout=5):
        with patch("time.monotonic", lambda: self.now), patch("time.sleep", self.sleep):
            measure(Live(self), self.now, timeout, catalog_timeout, result)


class Phase5TimingTest(unittest.TestCase):
    def test_cold_and_repeat_visits_and_catalog_completion(self):
        replay = TimingReplay()
        replay.stale = True
        result = {"samples": []}
        replay.run(result)
        self.assertFalse(replay.steps)
        self.assertEqual(replay.inputs, len(STEPS))
        self.assertEqual([req[4:].rstrip(b"\0") for req in replay.sets if req[1] == 2],
                         [event.rstrip(b"\0") for event, _ in STEPS])
        self.assertEqual(result["first_health"]["uptime_ms"], 101)
        self.assertEqual(result["final_health"]["inputs"], len(STEPS))
        self.assertEqual(result["catalog"], {
            "tracks": 2, "folders": 4, "complete": True, "full": False, "skipped": 3,
            "observed_from_mount_select_ms": 199.0,
        })
        self.assertEqual(result["timings"], {
            "home_from_host_start_ms": 22.0,
            "mount_to_card_ready_ms": 19.0,
            "first_directory_ms": 19.0,
            "first_wav_highlight_ms": 19.0,
            "first_wav_from_open_folders_ms": 38.0,
            "catalog_terminal_observed_ms": 199.0,
            "catalog_complete_observed_ms": 199.0,
            "repeat_music_entry_ms": 19.0,
            "repeat_directory_ms": 19.0,
            "repeat_visit_from_home_ms": 57.0,
        })
        self.assertLess(result["last_pending_catalog"]["observed_from_mount_select_ms"],
                        result["timings"]["catalog_complete_observed_ms"])

    def test_capacity_limit_is_terminal_without_completion(self):
        replay = TimingReplay(terminal=(32, 65, 0, 1, 8))
        result = {"samples": []}
        replay.run(result)
        self.assertTrue(result["catalog"]["full"])
        self.assertIsNone(result["timings"]["catalog_complete_observed_ms"])
        self.assertFalse(replay.steps)

    def test_timeout_keeps_latest_progress(self):
        replay = TimingReplay(terminal=(1, 2, 0, 0, 1))
        result = {"samples": []}
        with self.assertRaisesRegex(VerificationError, "Timed out waiting for IDX1"):
            replay.run(result, catalog_timeout=0.25)
        self.assertFalse(result["catalog"]["complete"])
        self.assertEqual(result["catalog"]["tracks"], 1)
        self.assertFalse(replay.steps)

    def test_requires_selected_group_and_card_ready(self):
        for steps, message in (
            ([(SELECT, library_tile("FOLDERS", "NO CARD"))], "mount from Home"),
            ([(SELECT, READY), (SELECT, SOURCE), (SELECT, library("MUSIC", "WAV"))], "Music group"),
            ([(SELECT, READY), (SELECT, SOURCE), (SELECT, FIRST)], "Music group"),
        ):
            with self.subTest(message=message):
                replay = TimingReplay(steps)
                with self.assertRaisesRegex(VerificationError, message):
                    replay.run({"samples": []}, timeout=0.05)
                self.assertEqual(replay.inputs, len(steps))

    def test_catalog_rejects_malformed_reply(self):
        for offset, message in ((1, "malformed"), (4, "signature"), (16, "flags"),
                                (20, "flags"), (28, "malformed")):
            with self.subTest(offset=offset):
                replay = TimingReplay()
                get_report = replay.get_report

                def malformed():
                    reply = bytearray(get_report())
                    reply[offset] = 2
                    return bytes(reply)

                replay.get_report = malformed
                with self.assertRaisesRegex(VerificationError, message):
                    Catalog.read(Live(replay))

    def test_thumb_catalog_and_navigation(self):
        if ARM_MENU is None:
            self.skipTest("pass --arm-menu with a linked RX64 menu that supports IDX1")
        emulator = Path(__file__).resolve().parents[1] / "board" / "hello"
        sys.path.insert(0, str(emulator))
        try:
            from live_sd_verify import FAT_LBA, ROOT_LBA, WAV_LBA, SdBoard, load_image
        finally:
            sys.path.remove(str(emulator))

        board = SdBoard(load_image(ARM_MENU, profile="menu64"))
        disk = board.sd.disk
        wav_size = struct.unpack_from("<I", disk[ROOT_LBA], 28)[0]
        root = bytearray(512)
        for offset, cluster, name, attrs, size in (
            (0, 3, b"MUSIC      ", 0x10, 0),
            (32, 4, b"ECHO01  WAV", 0x20, wav_size),
            (64, 5, b"ECHO02  WAV", 0x20, wav_size),
        ):
            root[offset:offset + 12] = name + bytes([attrs])
            struct.pack_into("<HI", root, offset + 26, cluster, size)
        disk[ROOT_LBA] = bytes(root)
        disk[WAV_LBA + 1] = disk[WAV_LBA + 2] = disk[WAV_LBA]
        disk[WAV_LBA] = bytes(512)
        fat = bytearray(disk[FAT_LBA])
        struct.pack_into("<2I", fat, 16, 0x0FFFFFFF, 0x0FFFFFFF)
        disk[FAT_LBA] = bytes(fat)
        board.wait(lambda: board.menu_started, "muted boot", steps=1, instructions=16_000_000)
        board.enumerate()

        inputs = []

        class Transport:
            def set_report(self, report):
                if report[1] == 2:
                    inputs.append(report[4:])
                board.control(0x21, 9, 0x0300, length=64, payload=report)

            def get_report(self):
                return board.control(0xA1, 1, 0x0300, length=64)

        result = {"samples": []}
        measure(Live(Transport()), time.monotonic(), 30, 120, result)
        self.assertTrue(result["catalog"]["complete"])
        self.assertEqual(result["catalog"]["tracks"], 2)
        self.assertFalse(board.reset_writes)
        self.assertEqual(inputs, [event.ljust(60, b"\0") for event, _ in STEPS])
        print(json.dumps({
            "thumb_timings_ms": result["timings"],
            "first_health_uptime_ms": result["first_health"]["uptime_ms"],
            "catalog": result["catalog"],
        }))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--arm-menu", type=Path)
    args, rest = parser.parse_known_args()
    ARM_MENU = args.arm_menu
    unittest.main(argv=[sys.argv[0], *rest])
