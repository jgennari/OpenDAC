"""Offline Live wire replay for the scope removal acceptance client."""

from collections import deque
from contextlib import redirect_stderr, redirect_stdout
import io
import json
import struct
import unittest
from unittest.mock import patch

from phase5_test import BACK, PLAY, RIGHT, SELECT, Replay, library_rows, library_tile, track
from phase5_verify import Live, VerificationError
from scope_removal import CARD_DETECT, TRACK_FRAMES, RemovalCheck


ROOT_ROWS = (("MUSIC", "GROUP"), ("ECHO01", "FILE"), ("ECHO02", "FILE"))
SELECTED = library_rows(1, *ROOT_ROWS)
PLAYING = track("NOW PLAYING", "ECHO01")
ABSENT = library_tile("FOLDERS", "NO CARD")
READY = library_tile("FOLDERS")
SOURCE = library_tile("SD CARD")
FOLDER = library_rows(0, *ROOT_ROWS)


def pcm(frames, media=0, shutdown=0, codec=0, fifo=0):
    return (frames, TRACK_FRAMES, 12, media, 3210, codec, fifo, shutdown)


class Clock:
    now = 0

    def monotonic(self):
        return self.now

    def sleep(self, seconds):
        self.now += seconds


class RemovalReplay(Replay):
    def __init__(self, removal=None, stop=None, ambiguous=None, new_card=False,
                 reinsert=True, read_timeout=False):
        super().__init__([(PLAY, PLAYING), (PLAY, READY), (SELECT, SOURCE),
                          (SELECT, FOLDER), (RIGHT, SELECTED),
                          (PLAY, PLAYING), (BACK, SELECTED)])
        self.screen = SELECTED
        self.samples = deque()
        self.current = (0,) * 8
        self.ended = pcm(7000, media=1, shutdown=1)
        self.removal = [pcm(6500, media=1), self.ended] if removal is None else removal
        self.stop = pcm(7000, shutdown=1) if stop is None else stop
        self.ambiguous = ambiguous
        self.new_card = new_card
        self.reinsert = reinsert
        self.read_timeout = read_timeout
        self.card_reads = 0
        self.removal_prompt = False
        self.reinsertion_prompt = False

    def set_report(self, data):
        version, opcode, sequence = struct.unpack_from("<BBH", data)
        if opcode not in (17, 18):
            super().set_report(data)
            if opcode == 2:
                if self.inputs == 1:
                    self.samples.extend([pcm(5000), *self.removal])
                elif self.inputs == 6:
                    self.samples.extend([self.ended, pcm(1200), pcm(2400)])
                elif self.inputs == 7:
                    self.samples.append(self.stop)
            return
        self.sets.append(data)
        if opcode == 17:
            assert self.inputs in (0, 1, 2)
            assert self.inputs != 1 or self.current == self.ended
            self.card_reads += 1
            absent = self.inputs == 1 and (not self.reinsertion_prompt or not self.reinsert)
            sector_hash = 0xdeadbeef if self.inputs == 2 and self.new_card else 0x24a3177f
            payload = b"SD01" + struct.pack("<14I", CARD_DETECT if absent else 0, *([0] * 8),
                                             4, 249737216, 3150, sector_hash, 3184)
        else:
            if self.read_timeout and self.inputs == 1 and self.removal_prompt:
                self.read_timeout = False
                raise OSError("read-only sample interrupted")
            if self.samples:
                self.current = self.samples.popleft()
            if self.current == self.ended and self.inputs == 1:
                assert self.removal_prompt
                if self.screen != ABSENT:
                    self.screen = ABSENT
                    self.revision += 1
            payload = b"PCM1" + struct.pack("<8I", *self.current)
        self.reply = (struct.pack("<BBH", version, opcode | 0x80, sequence) + payload).ljust(64, b"\0")

    def get_report(self):
        if self.reply[1] == 0x82 and self.inputs == self.ambiguous:
            raise OSError("acknowledgment lost after input applied")
        return super().get_report()


class Operator(io.StringIO):
    def __init__(self, replay):
        super().__init__()
        self.replay = replay

    def write(self, message):
        if message.startswith("Remove the microSD"):
            self.replay.removal_prompt = True
        if message.startswith("Reinsert"):
            self.replay.reinsertion_prompt = True
        return super().write(message)


class ScopeRemovalTest(unittest.TestCase):
    def run_check(self, replay):
        output = io.StringIO()
        with patch("scope_removal.time", Clock()), redirect_stdout(output), redirect_stderr(
                Operator(replay)):
            RemovalCheck(Live(replay), 0.3).run()
        return [json.loads(line) for line in output.getvalue().splitlines()]

    def test_full_replay_with_read_interruption_and_matching_remount(self):
        replay = RemovalReplay(read_timeout=True)
        result = self.run_check(replay)
        self.assertEqual([packet[4] for packet in replay.sets if packet[1] == 2],
                         [4, 4, 2, 2, 1, 4, 3])
        events = {event["step"]: event for event in result}
        self.assertEqual(events["removal shutdown"]["frames"], 7000)
        self.assertEqual(events["removal shutdown"]["shutdown"], 1)
        self.assertEqual(events["verified remount"]["lba0_fnv"], 0x24a3177f)
        self.assertEqual(events["restarted PCM advanced"]["frames"], 2400)
        self.assertEqual(events["Stop shutdown"]["media"], 0)
        self.assertEqual(result[-1], {"step": "passed", "inputs": 7})

    def test_lost_ack_never_repeats_or_sends_cleanup_input(self):
        for index in range(1, 8):
            with self.subTest(input_index=index):
                replay = RemovalReplay(ambiguous=index)
                with self.assertRaisesRegex(VerificationError, "input outcome uncertain"):
                    self.run_check(replay)
                self.assertEqual(sum(packet[1] == 2 for packet in replay.sets), index)

    def test_removal_requires_fault_and_timed_shutdown(self):
        for samples, failure in [
            ([], "waiting for removal media fault"),
            ([pcm(7000, media=1)], "waiting for removal shutdown"),
            ([pcm(7000, shutdown=1)], "stopped without a media fault"),
            ([pcm(7000, media=2, fifo=1)], "Codec or FIFO fault"),
            ([pcm(TRACK_FRAMES, media=1)], "did not end early"),
        ]:
            with self.subTest(failure=failure):
                replay = RemovalReplay(removal=samples)
                with self.assertRaisesRegex(VerificationError, failure):
                    self.run_check(replay)
                self.assertEqual(replay.inputs, 1)
                self.assertFalse(replay.reinsertion_prompt)

    def test_reinsertion_must_be_seen_before_retry(self):
        replay = RemovalReplay(reinsert=False)
        with self.assertRaisesRegex(VerificationError, "waiting for card reinserted"):
            self.run_check(replay)
        self.assertEqual(replay.inputs, 1)

    def test_remount_must_match_inserted_card(self):
        replay = RemovalReplay(new_card=True)
        with self.assertRaisesRegex(VerificationError, "does not match initial SD01"):
            self.run_check(replay)
        self.assertEqual(replay.inputs, 2)

    def test_stop_requires_clean_shutdown(self):
        replay = RemovalReplay(stop=pcm(7000, media=1, shutdown=1))
        with self.assertRaisesRegex(VerificationError, "waiting for Stop shutdown"):
            self.run_check(replay)
        self.assertEqual(replay.inputs, 7)

    def test_requires_fixture_before_input(self):
        replay = RemovalReplay()
        replay.screen = library_rows(2, *ROOT_ROWS)
        with self.assertRaisesRegex(VerificationError, "waiting for ECHO01 highlighted"):
            self.run_check(replay)
        self.assertEqual(replay.inputs, 0)

    def test_remount_waits_for_cursor_to_move_after_redraw(self):
        replay = RemovalReplay()
        same_cursor = library_rows(0, ("USIC", "GROUP"), *ROOT_ROWS[1:])
        replay.steps[4] = (RIGHT, same_cursor)
        with self.assertRaisesRegex(VerificationError, "next Folders row"):
            self.run_check(replay)
        self.assertEqual(replay.inputs, 5)


if __name__ == "__main__":
    unittest.main()
