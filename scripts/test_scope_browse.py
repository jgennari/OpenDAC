"""Exercise the cross-folder acceptance client with offline Live wire reports."""

from collections import deque
from contextlib import redirect_stderr, redirect_stdout
import io
import json
import struct
import unittest
from unittest.mock import patch

from phase5_test import BACK, LEFT, NEXT, PLAY, SELECT, Replay, library_rows, track
from phase5_verify import Live, VerificationError
from scope_browse import BrowseCheck, SECOND_FRAMES, TRACK_FRAMES, main
from test_scope_removal import Clock


ROOT_ROWS = (("MUSIC", "GROUP"), ("ECHO01", "FILE"), ("ECHO02", "FILE"))
ROOT, MUSIC = (library_rows(index, *ROOT_ROWS) for index in (1, 0))
ARTISTS = library_rows(0, ("GRACIE ABRAMS", "GROUP"))
FIRST = track("NOW PLAYING", "ECHO01")
SECOND = track("NOW PLAYING", "ECHO02")
STEPS = [(PLAY, FIRST), (SELECT, ROOT), (LEFT, MUSIC), (SELECT, ARTISTS),
         (PLAY, FIRST), (NEXT, SECOND), (b"\x06", FIRST), (BACK, ROOT)]


def pcm(frames, total=TRACK_FRAMES, media=0, codec=0, fifo=0, shutdown=0):
    return (frames, total, 12, media, 3210, codec, fifo, shutdown)


class BrowseReplay(Replay):
    def __init__(self, changes=None, ambiguous=None, screens=None):
        super().__init__(STEPS if screens is None else screens)
        self.screen = ROOT
        self.current = pcm(6200, shutdown=1)
        self.samples = {
            1: [self.current, pcm(1200), pcm(2400)],
            3: [pcm(4800)],
            4: [pcm(4800), pcm(7200)],
            5: [pcm(9600)],
            6: [pcm(9600), (0,) * 8, pcm(1200, SECOND_FRAMES), pcm(2400, SECOND_FRAMES)],
            7: [pcm(2400, SECOND_FRAMES), pcm(1200), pcm(2400)],
            8: [pcm(2600), pcm(2800, shutdown=1)],
        }
        self.samples.update(changes or {})
        self.pending = deque()
        self.ambiguous = ambiguous

    def set_report(self, data):
        if data[1] != 18:
            super().set_report(data)
            if data[1] == 2:
                self.pending = deque(self.samples.get(self.inputs, ()))
            return
        self.sets.append(data)
        if self.pending:
            self.current = self.pending.popleft()
        version, opcode, sequence = struct.unpack_from("<BBH", data)
        self.reply = struct.pack("<BBH4s8I", version, opcode | 0x80, sequence, b"PCM1",
                                 *self.current).ljust(64, b"\0")

    def get_report(self):
        if self.reply[1] == 0x82 and self.inputs == self.ambiguous:
            raise OSError("acknowledgment lost after input applied")
        return super().get_report()


class BrowseTest(unittest.TestCase):
    def run_check(self, replay):
        clock = Clock()
        output = io.StringIO()
        with patch("scope_browse.time", clock), patch("phase5_verify.time", clock), redirect_stdout(
                output):
            BrowseCheck(Live(replay)).run()
        return {event["step"]: event for event in map(json.loads, output.getvalue().splitlines())}

    def test_entire_cross_folder_scenario(self):
        replay = BrowseReplay()
        replay.torn = True
        events = self.run_check(replay)
        self.assertEqual([packet[4:4 + len(command)] for packet, (command, _) in
                          zip([p for p in replay.sets if p[1] == 2], STEPS)],
                         [command for command, _ in STEPS])
        self.assertFalse(replay.steps)
        for label, frames, total in [
            ("ECHO01 advancing PCM after start ECHO01", 2400, TRACK_FRAMES),
            ("ECHO01 advancing before folder entry", 4800, TRACK_FRAMES),
            ("ECHO01 advancing inside Music", 7200, TRACK_FRAMES),
            ("ECHO01 advancing after reopening", 9600, TRACK_FRAMES),
            ("ECHO02 advancing PCM after next", 2400, SECOND_FRAMES),
            ("ECHO01 advancing PCM after previous", 2400, TRACK_FRAMES),
            ("Stop timed shutdown", 2800, TRACK_FRAMES),
        ]:
            self.assertEqual((events[label]["frames"], events[label]["total"]), (frames, total))
        self.assertEqual(events["Stop timed shutdown"]["shutdown"], 1)
        self.assertEqual(events["passed"]["inputs"], 8)

    def test_every_ambiguous_ack_ends_the_run_without_more_inputs(self):
        for index in range(1, 9):
            with self.subTest(index=index):
                replay = BrowseReplay(ambiguous=index)
                with self.assertRaisesRegex(VerificationError, "input outcome uncertain"):
                    self.run_check(replay)
                self.assertEqual(sum(packet[1] == 2 for packet in replay.sets), index)

    def test_pcm_failures_block_the_next_input(self):
        for step, samples, error in [
            (1, [pcm(1200)], "waiting for ECHO01 advancing PCM"),
            (4, [pcm(4800)], "waiting for ECHO01 advancing inside Music"),
            (4, [pcm(1200)], "frame count regressed"),
            (4, [pcm(7200, SECOND_FRAMES)], "playback changed or ended"),
            (4, [pcm(7200, media=1)], "Playback fault"),
            (4, [pcm(7200, codec=1)], "Playback fault"),
            (4, [pcm(7200, fifo=1)], "Playback fault"),
            (5, [pcm(7200, shutdown=1)], "playback changed or ended"),
            (8, [pcm(2800)], "waiting for Stop timed shutdown"),
            (8, [pcm(TRACK_FRAMES, shutdown=1)], "did not stop early"),
        ]:
            with self.subTest(step=step, error=error):
                replay = BrowseReplay(changes={step: samples})
                with self.assertRaisesRegex(VerificationError, error):
                    self.run_check(replay)
                self.assertEqual(replay.inputs, step)

    def test_mirror_requires_music_then_an_artist_group_then_root_restore(self):
        for index, screen, error in [
            (2, library_rows(0, ("MUSIC", "FILE")), "highlight Music mirror"),
            (3, MUSIC, "open Music mirror"),
            (3, library_rows(0, ("OTHER", "GROUP")), "open Music mirror"),
            (3, library_rows(0, ("GRACIE ABRAMS", "FILE")), "open Music mirror"),
            (4, track("PAUSED", "ECHO01"), "reopen Now Playing mirror"),
            (7, ARTISTS, "Stop restored root ECHO01 highlight"),
        ]:
            with self.subTest(index=index, error=error):
                steps = STEPS.copy()
                steps[index] = (steps[index][0], screen)
                replay = BrowseReplay(screens=steps)
                with self.assertRaisesRegex(VerificationError, error):
                    self.run_check(replay)
                self.assertEqual(replay.inputs, index + 1)

    def test_wrong_start_and_active_pcm_prevent_play(self):
        replay = BrowseReplay()
        replay.screen = library_rows(2, *ROOT_ROWS)
        with self.assertRaisesRegex(VerificationError, "ECHO01 highlighted"):
            self.run_check(replay)
        self.assertEqual(replay.inputs, 0)
        replay = BrowseReplay()
        replay.current = pcm(6000)
        with self.assertRaisesRegex(VerificationError, "Expected idle PCM"):
            self.run_check(replay)
        self.assertEqual(replay.inputs, 0)

    def test_scope_only_required_before_opening_transport(self):
        with patch("sys.argv", ["scope_browse.py"]), patch("scope_browse.HidTransport") as hid:
            with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as error:
                main()
            self.assertEqual(error.exception.code, 2)
            hid.assert_not_called()


if __name__ == "__main__":
    unittest.main()
