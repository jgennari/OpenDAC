"""Exercise the guarded Player probe with offline Live wire reports."""

from collections import deque
from contextlib import redirect_stderr, redirect_stdout
import io
import json
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch

from phase5_test import BACK, PLAY, RIGHT, SELECT, Replay, library, library_rows, library_tile, pixels, track
from phase5_verify import Live, VerificationError
from player_probe import FRAME_LIMIT, PLAY_SECONDS, TRACK_FRAMES, load_saved_screen, main, run
from test_scope_removal import Clock


FILES_ROWS = (("OTHER FILE", "FILE"), ("TEST TRACK", "FILE"))
FLAC = library_rows(1, *FILES_ROWS)
NAVIGATION = [(SELECT, library_tile("FOLDERS", "NO CARD")), (RIGHT, library_tile("FILES")),
              (SELECT, FLAC)]
STEPS = NAVIGATION + [(PLAY, track("TEST TRACK", kind="FLAC")), (BACK, FLAC)]
IDLE = (0,) * 8


def pcm(frames, *, media=0, codec=0, fifo=0, shutdown=0):
    return (frames, TRACK_FRAMES, 12, media, 3210, codec, fifo, shutdown)


class PlayerReplay(Replay):
    def __init__(self, clock, samples=(), *, steps=STEPS, baseline=IDLE,
                 final=None, ambiguous_play=False, flags=2, dac=bytes.fromhex("431310")):
        super().__init__(steps)
        self.clock = clock
        self.samples = deque(samples)
        self.baseline = baseline
        self.last = baseline
        self.final = final
        self.ambiguous_play = ambiguous_play
        self.flags = flags
        self.dac = dac
        self.input_times = []
        self.recovery = bytes(11)
        self.pcm_reads = []
        self.index = (32, 3, 0, 1, 0)

    def set_report(self, data):
        version, opcode, sequence = struct.unpack_from("<BBH", data)
        if opcode == 19:
            self.reply = struct.pack("<BBH4s5I36x", version, 0x93, sequence, b"IDX1", *self.index)
            return
        if opcode == 18:
            self.pcm_reads.append(self.inputs)
            if self.inputs < 4:
                self.last = self.baseline
            elif self.inputs % 2 == 0 and self.samples:
                self.last = self.samples.popleft()
            elif self.inputs % 2 and self.final is not None:
                self.last = self.final
            if isinstance(self.last, Exception):
                raise self.last
            self.reply = struct.pack("<BBH4s8I11sxHHII", version, 0x92, sequence, b"PCM1",
                                     *self.last, self.recovery if self.inputs % 2 else bytes(range(11)),
                                     0 if self.inputs % 2 else 4072, 1031, 82000, 4200)
            return
        super().set_report(data)
        if opcode == 2:
            self.input_times.append(self.clock.monotonic())
        if opcode == 4:
            self.reply = self.reply[:16] + bytes((self.flags, 1)) + self.dac + self.reply[21:]

    def get_report(self):
        if self.ambiguous_play and self.inputs == 4 and self.reply[1] == 0x82:
            raise OSError("lost Play ACK")
        return super().get_report()


class PlayerProbeTest(unittest.TestCase):
    def setUp(self):
        self.clock = Clock()
        self.output = io.StringIO()
        for context in (patch("player_probe.time", self.clock),
                        patch("phase5_verify.time", self.clock), redirect_stdout(self.output)):
            self.enterContext(context)

    def probe(self, samples=(), **kwargs):
        replay = PlayerReplay(self.clock, samples, **kwargs)
        self.replay = replay
        return replay

    def check(self):
        run(Live(self.replay), FLAC)

    def events(self):
        return list(map(json.loads, self.output.getvalue().splitlines()))

    def test_explicit_opt_in_before_fixture_or_transport(self):
        with patch("player_probe.HidTransport") as hid, patch("player_probe.load_saved_screen") as load:
            with redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as error:
                main([])
            self.assertEqual(error.exception.code, 2)
            hid.assert_not_called()
            load.assert_not_called()

    def test_fixture_failure_precedes_transport(self):
        with patch("player_probe.HidTransport") as hid, patch(
                "player_probe.load_saved_screen", side_effect=FileNotFoundError("saved screen")):
            with redirect_stderr(io.StringIO()):
                self.assertEqual(main(["--allow-playback"]), 1)
            hid.assert_not_called()

    def test_exact_frame_and_healthy_player_are_required(self):
        legacy = pixels((2, 0, "OPENDAC"), (25, 13, "MUSIC"))
        wrong_pixel = FLAC[:-1] + bytes((FLAC[-1] ^ 128,))
        for home, steps, kwargs, count, error in (
            (legacy, [], {}, 0, "Player Home"),
            (None, [], {"flags": 0}, 0, "Live audio"),
            (None, [], {"dac": b"\0" * 3}, 0, "DAC"),
            (None, NAVIGATION[:2] + [(SELECT, wrong_pixel)], {}, 3, "exact saved FLAC"),
            (None, NAVIGATION[:2] + [(SELECT, library_rows(0, *FILES_ROWS))], {}, 3, "exact saved FLAC"),
            (None, NAVIGATION, {"baseline": pcm(0, codec=35)}, 3, "codec=35"),
        ):
            with self.subTest(home=home is not None, error=error):
                replay = self.probe(steps=steps, **kwargs)
                if home is not None:
                    replay.screen = home
                with self.assertRaisesRegex(VerificationError, error):
                    self.check()
                self.assertEqual(replay.inputs, count)

    def test_saved_screen_accepts_legacy_and_headerless_captures(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "screen.bin"
            for screen in (FLAC, library("TEST TRACK", "FLAC")):
                path.write_bytes(screen)
                self.assertEqual(load_saved_screen(path), screen)
                steps = NAVIGATION[:2] + [(SELECT, screen), STEPS[-2], (BACK, screen)]
                replay = self.probe([pcm(2000), pcm(FRAME_LIMIT)],
                                    final=pcm(FRAME_LIMIT), steps=steps)
                run(Live(replay), screen)
                self.assertEqual(replay.inputs, 5)
            for screen in (FLAC[:-1], library_rows(0, ("GROUP", "GROUP"))):
                path.write_bytes(screen)
                with self.assertRaisesRegex(VerificationError, "Invalid saved FLAC"):
                    load_saved_screen(path)

    def test_unfinished_index_cannot_start_playback(self):
        replay = self.probe()
        replay.index = (7, 1, 0, 0, 0)
        with self.assertRaisesRegex(VerificationError, "index did not settle"):
            self.check()
        self.assertEqual(replay.inputs, 3)

    def test_frame_limit_and_extended_wire_fields(self):
        replay = self.probe([IDLE, pcm(2000), pcm(FRAME_LIMIT), pcm(FRAME_LIMIT + 9000)],
                            final=pcm(FRAME_LIMIT + 9))
        replay.torn = True
        self.check()
        self.assertEqual(replay.inputs, 5)
        self.assertEqual(replay.pcm_reads, [3, 4, 4, 4, 5])
        self.assertEqual(self.events()[0]["index"]["tracks"], 32)
        self.assertTrue(self.events()[0]["index"]["full"])
        self.assertLess(replay.input_times[-1] - replay.input_times[-2], PLAY_SECONDS)
        first = self.events()[1]
        self.assertEqual([first[key] for key in (
            "reserve_frames", "min_reserve_frames", "max_flac_decode_us", "max_sd_read_us",
            "recovery")], [4072, 1031, 82000, 4200, "000102030405060708090a"])
        self.assertIn({"step": "stop requested", "limit": "frame limit"}, self.events())

    def test_deadline_sends_one_back_for_active_or_unconfirmed_playback(self):
        for samples, error in (([pcm(100), pcm(200)], None),
                               ([pcm(100)], "advancing PCM"),
                               ([IDLE], "advancing PCM")):
            with self.subTest(samples=samples):
                replay = self.probe(samples, final=pcm(200))
                if error is None:
                    self.check()
                else:
                    with self.assertRaisesRegex(VerificationError, error):
                        self.check()
                self.assertEqual(replay.inputs, 5)
                self.assertAlmostEqual(replay.input_times[-1] - replay.input_times[-2], PLAY_SECONDS)

    def test_fault_and_shutdown_end_polling_without_more_input(self):
        for field, code in (("media", 2), ("codec", 163), ("fifo", 41), ("shutdown", 1)):
            with self.subTest(field=field):
                replay = self.probe([pcm(100), pcm(200, **{field: code}), pcm(228, fifo=41, shutdown=1)],
                                    steps=STEPS[:-1])
                with self.assertRaisesRegex(VerificationError, "Playback fault|Unexpected shutdown"):
                    self.check()
                self.assertEqual(replay.inputs, 4)
                self.assertEqual(replay.pcm_reads, [3, 4, 4, 4])
                self.assertEqual(self.events()[-1]["fifo"], 41)

    def test_back_attempted_once_on_ambiguous_play_or_poll_error(self):
        for kwargs, samples in (({"ambiguous_play": True}, ()), ({}, [OSError("poll failed")])):
            with self.subTest(kwargs=kwargs):
                replay = self.probe(samples, **kwargs)
                with self.assertRaises(OSError):
                    self.check()
                self.assertEqual(replay.inputs, 5)
                self.assertEqual(replay.input_times[-1], replay.input_times[-2])

    def test_shutdown_after_back_is_reported_without_retry(self):
        replay = self.probe([pcm(2000), pcm(FRAME_LIMIT)], final=pcm(FRAME_LIMIT, shutdown=1))
        self.check()
        self.assertEqual(replay.inputs, 5)
        self.assertEqual(self.events()[-1]["step"], "digital Stop verified")
        self.assertEqual(self.events()[-1]["shutdown"], "timed")

    def test_strict_diagnostic_rejects_timed_stop(self):
        replay = self.probe([pcm(100), pcm(FRAME_LIMIT)], final=pcm(FRAME_LIMIT, shutdown=1))
        with self.assertRaisesRegex(VerificationError, "shutdown=1"):
            run(Live(replay), FLAC, strict=True, cycles=2)
        self.assertEqual(replay.inputs, 5)

    def test_two_timed_stops(self):
        replay = self.probe([pcm(2000), pcm(FRAME_LIMIT)] * 2,
                            final=pcm(FRAME_LIMIT, shutdown=1), steps=STEPS + STEPS[-2:])
        run(Live(replay), FLAC, cycles=2)
        self.assertEqual(replay.inputs, 7)

    def test_unknown_status_or_recovery_prevents_restart(self):
        replay = self.probe([pcm(100), pcm(FRAME_LIMIT)], final=pcm(FRAME_LIMIT, shutdown=2))
        with self.assertRaisesRegex(VerificationError, "Unknown shutdown"):
            run(Live(replay), FLAC, cycles=2)
        self.assertEqual(replay.inputs, 5)
        replay = self.probe()
        replay.recovery = bytes(range(11))
        with self.assertRaisesRegex(VerificationError, "recovery record"):
            run(Live(replay), FLAC)
        self.assertEqual(replay.inputs, 3)

    def test_selected_track_restarts_from_existing_timed_stop(self):
        replay = self.probe([pcm(100), pcm(FRAME_LIMIT)] * 100,
                            steps=STEPS[-2:] * 100, final=pcm(FRAME_LIMIT, shutdown=1))
        replay.inputs = 5
        replay.screen = FLAC
        run(Live(replay), FLAC, selected_track=True, cycles=100)
        self.assertEqual(replay.inputs, 205)
        self.assertEqual(sum(e["step"] == "digital Stop verified" for e in self.events()), 100)

    def test_unexpected_track_blocks_play(self):
        replay = self.probe(steps=[])
        with self.assertRaisesRegex(VerificationError, "exact saved FLAC"):
            run(Live(replay), FLAC, selected_track=True)
        self.assertEqual(replay.inputs, 0)

    def test_wrong_cursor_after_back_blocks_next_cycle(self):
        steps = STEPS[:-1] + [(BACK, library_rows(0, *FILES_ROWS))]
        replay = self.probe([pcm(100), pcm(FRAME_LIMIT)], final=pcm(FRAME_LIMIT), steps=steps)
        with self.assertRaisesRegex(VerificationError, "FLAC browser"):
            run(Live(replay), FLAC, cycles=2)
        self.assertEqual(replay.inputs, 5)

    def test_playback_error_after_back_blocks_next_cycle(self):
        steps = STEPS[:-1] + [(BACK, track("TEST TRACK", failed=True))]
        replay = self.probe([pcm(100), pcm(FRAME_LIMIT)], final=pcm(FRAME_LIMIT), steps=steps)
        with self.assertRaisesRegex(VerificationError, "AUDIO ERROR after Back"):
            run(Live(replay), FLAC, cycles=2)
        self.assertEqual(replay.inputs, 5)

    def test_late_underrun_records_cleanup_and_final_diagnostics(self):
        replay = self.probe([pcm(85431), pcm(117227)], final=pcm(123260, codec=163, fifo=35))
        with self.assertRaisesRegex(VerificationError, "codec=163, PCM=35"):
            self.check()
        self.assertEqual(replay.inputs, 5)
        final, diagnostics = self.events()[-2:]
        self.assertEqual((final["frames"], final["fifo"], final["codec"]), (123260, 35, 163))
        self.assertEqual(diagnostics["step"], "final diagnostics")


if __name__ == "__main__":
    unittest.main()
