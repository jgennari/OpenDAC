import io
import json
import struct
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

import bench_gain as gain


class Replay:
    def __init__(self):
        self.frames = 48_000
        self.rate = gain.RATE
        self.total = gain.FRAMES
        self.phase = 2
        self.fault = 0
        self.mode = 2
        self.volume = 100
        self.target = self.applied = gain.BASELINE
        self.writes = []
        self.title = "ECHO01"
        self.duration = "1:00"
        self.advance = True
        self.ambiguous = False
        self.fault_on_write = False
        self.settle = True

    def status(self):
        return (1, 2)

    def frame(self, _):
        return SimpleNamespace(flags=2, now_playing=lambda title, fmt: title == self.title and fmt == "WAV",
                               total_time=self.duration.endswith,
                               text=lambda x, y, text: (x, y, text) == (99, 25, " ") and len(self.duration) == 4)

    def exchange(self, opcode, payload, end):
        if (opcode, payload, end) == (0x14, b"", 64):
            if self.advance:
                self.frames += 480
            return struct.pack("<4x4s14I", b"NTV1", self.phase, self.rate, self.frames,
                               self.total, self.fault, *([0] * 9))
        assert (opcode, end) == (0x19, 13)
        code, = payload
        if code != gain.QUERY:
            self.writes.append(code)
            self.target = code
            if self.fault_on_write:
                self.fault = 72
            if self.ambiguous:
                self.ambiguous = False
                raise OSError("ambiguous SET_REPORT")
        if self.settle and code == gain.QUERY:
            self.applied = self.target
        return b"\0" * 4 + b"NTG2" + bytes((self.target, self.applied, self.volume, 0, self.mode)) + bytes(51)


class BenchGain(unittest.TestCase):
    def setUp(self):
        self.replay = Replay()
        self.now = 0
        self.log = io.StringIO()
        self.sweep = gain.Sweep(self.replay, self.log)
        self.enterContext(patch.object(gain.time, "sleep", side_effect=self.sleep))
        self.enterContext(patch.object(gain.time, "monotonic", side_effect=lambda: self.now))
        self.stdout = self.enterContext(patch("sys.stdout", new_callable=io.StringIO))

    def sleep(self, period):
        self.now += period

    def events(self):
        return [json.loads(line) for line in self.log.getvalue().splitlines()]

    def test_series_steps_and_restores_baseline(self):
        levels = [gain.attenuation(level) for level in (
            "-30.5", "-28.5", "-26.5", "-24.5", "-22.5",
            "-20.5", "-18.5", "-16.5", "-14.5", "-12.5",
        )]
        self.sweep.run(levels, hold=2.0)
        expected = [61, 57, 53, 49, 45, 41, 37, 33, 29, 25, 61]
        self.assertEqual(self.replay.writes, expected)
        self.assertEqual([event["applied"] for event in self.events() if event["event"] == "applied"],
                         expected)
        self.assertEqual(self.events()[-1]["event"], "baseline_verified")
        self.assertTrue(all(event["timestamp"].endswith("+00:00") for event in self.events()))
        self.assertEqual(self.log.getvalue(), self.stdout.getvalue())

    def test_single_set_leaves_verified_requested_gain(self):
        self.sweep.run([59])
        self.assertEqual(self.replay.writes, [59])
        self.assertEqual(self.replay.applied, 59)

    def test_full_fixture_series_reaches_zero_and_restores_baseline(self):
        self.replay.title = "FULL01"
        self.replay.duration = "1:15"
        self.replay.total = 3_600_000
        levels = [*range(61, 0, -4), 0]
        gain.Sweep(self.replay, self.log, fixture="FULL01").run(levels, hold=2.0)
        self.assertEqual(self.replay.writes, [*levels, 61])
        self.assertEqual(self.events()[-1]["event"], "baseline_verified")

    def test_cli_selects_fixture_for_gain_writes(self):
        for options, fixture in (([], "ECHO01"), (["--fixture", "FULL01"], "FULL01")):
            with self.subTest(fixture=fixture), patch("sys.argv", ["bench_gain.py", *options, "set", "-28.5"]):
                with patch.object(gain, "HidTransport"), patch.object(gain, "Sweep") as sweep:
                    self.assertEqual(gain.main(), 0)
                self.assertEqual(sweep.call_args.kwargs, {"fixture": fixture})
                sweep.return_value.run.assert_called_once_with([57])

    def test_full_fixture_checks_and_normal_guards_block_writes(self):
        for field, value in (("title", "ECHO01"), ("title", "FULL010"),
                             ("duration", "1:00"), ("duration", "11:15"), ("total", 2_880_000),
                             ("rate", 44_100), ("fault", 72), ("advance", False),
                             ("frames", 3_600_000 - 48_000), ("volume", 99), ("mode", 1)):
            with self.subTest(field=field, value=value):
                replay = Replay()
                replay.title, replay.duration, replay.total = "FULL01", "1:15", 3_600_000
                setattr(replay, field, value)
                with self.assertRaises(gain.VerificationError):
                    gain.Sweep(replay, self.log, fixture="FULL01").run([59], hold=0.5)
                self.assertEqual(replay.writes, [])

        self.replay.title, self.replay.duration, self.replay.total = "FULL01", "1:15", 3_600_000
        with self.assertRaisesRegex(gain.VerificationError, "ECHO01"):
            self.sweep.run([59])
        with self.assertRaisesRegex(gain.VerificationError, "2 dB"):
            gain.Sweep(self.replay, self.log, fixture="FULL01").run([0])
        self.assertEqual(self.replay.writes, [])

    def test_guards_reject_before_writing(self):
        for field, value in (("title", "ECHO02"), ("phase", 3), ("rate", 44100),
                             ("total", 720000), ("volume", 99), ("mode", 1), ("fault", 72),
                             ("advance", False), ("frames", gain.FRAMES - gain.RATE)):
            with self.subTest(field=field):
                replay = Replay()
                setattr(replay, field, value)
                with self.assertRaises(gain.VerificationError):
                    gain.Sweep(replay, self.log).run([59], hold=0.5)
                self.assertEqual(replay.writes, [])
        with self.assertRaisesRegex(gain.VerificationError, "2 dB"):
            self.sweep.run([56])
        self.assertEqual(self.replay.writes, [])

    def test_ambiguous_set_is_never_replayed_and_recovery_is_verified(self):
        self.replay.ambiguous = True
        with self.assertRaisesRegex(OSError, "ambiguous"):
            self.sweep.run([59])
        self.assertEqual(self.replay.writes, [59, 61])
        self.assertEqual(self.events()[-1]["event"], "baseline_verified")

    def test_fault_blocks_restore_and_further_steps(self):
        self.replay.fault_on_write = True
        with self.assertRaisesRegex(gain.VerificationError, "healthy"):
            self.sweep.run([59, 55], hold=0.5)
        self.assertEqual(self.replay.writes, [59])
        self.assertEqual(self.events()[-1]["event"], "restore_failed")

    def test_unsettled_readback_prevents_later_writes(self):
        self.replay.settle = False
        with self.assertRaisesRegex(gain.VerificationError, "Timed out"):
            self.sweep.run([59, 55], hold=0.5)
        self.assertEqual(self.replay.writes, [59])

    def test_level_parsing_and_read_only_query(self):
        for value, code in (("-30.5", 61), ("-30", 60), ("-12.5", 25), ("0", 0)):
            self.assertEqual(gain.attenuation(value), code)
        for value in ("0.5", "-31", "-30.1", "NaN", "Infinity"):
            with self.assertRaises(gain.argparse.ArgumentTypeError):
                gain.attenuation(value)
        self.assertEqual(gain.gain_request(self.replay).applied, 61)
        self.assertEqual(self.replay.writes, [])

    def test_live_query_requires_new_opcode_and_signature(self):
        transport = Mock()
        transport.get_report.return_value = struct.pack(
            "<BBH4s5B51x", 1, 0x99, 0, b"NTG2", 133, 145, 15, 0, 2
        )
        self.assertEqual(gain.gain_request(gain.Live(transport)), gain.Gain(133, 145, 15, 0, 2))
        transport.set_report.assert_called_once_with(b"\x01\x19\0\0\xff" + bytes(59))

    def test_old_firmware_blocks_sweep_before_gain_write(self):
        for response, message in ((0xff, "Rejected or malformed"), (0x98, "Rejected or malformed"),
                                  (0x99, "Invalid NTG2")):
            with self.subTest(response=response):
                transport = Mock()
                live = gain.Live(transport)
                live.status = self.replay.status
                live.frame = self.replay.frame
                status = bytearray(self.replay.exchange(0x14, b"", 64))
                status[:4] = b"\x01\x94\0\0"
                old_reply = struct.pack("<BBH60x", 1, response, 1)
                if response != 0xff:
                    old_reply = struct.pack("<BBH4s5B51x", 1, response, 1, b"NTG1", 36, 36, 100, 0, 2)
                transport.get_report.side_effect = [status, old_reply]

                with self.assertRaisesRegex(gain.VerificationError, message):
                    gain.Sweep(live, self.log).run([59])

                self.assertEqual([call.args[0] for call in transport.set_report.call_args_list],
                                 [b"\x01\x14\0\0" + bytes(60),
                                  b"\x01\x19\x01\0\xff" + bytes(59)])

    def test_query_accepts_normal_attenuation_and_ramp(self):
        for target, applied in ((133, 133), (133, 145), (145, 133), (255, 255)):
            with self.subTest(target=target, applied=applied):
                reply = b"\0" * 4 + b"NTG2" + bytes((target, applied, 15, 0, 2)) + bytes(51)
                live = SimpleNamespace(exchange=lambda *_: reply)
                self.assertEqual(gain.gain_request(live), gain.Gain(target, applied, 15, 0, 2))

    def test_query_rejects_codes_between_normal_ramp_and_unavailable(self):
        for target, applied in ((146, 133), (133, 254)):
            with self.subTest(target=target, applied=applied):
                reply = b"\0" * 4 + b"NTG2" + bytes((target, applied, 15, 0, 2)) + bytes(51)
                live = SimpleNamespace(exchange=lambda *_: reply)
                with self.assertRaisesRegex(gain.VerificationError, "Invalid NTG2"):
                    gain.gain_request(live)

    def test_write_and_restore_keep_the_bench_range(self):
        for code in (-1, 62, 133, 145, 254):
            with self.subTest(code=code):
                with self.assertRaisesRegex(gain.VerificationError, "Gain write"):
                    gain.gain_request(self.replay, code)
        self.replay.target = self.replay.applied = 145
        with self.assertRaises(gain.VerificationError):
            self.sweep.restore()
        self.assertEqual(self.replay.writes, [])


if __name__ == "__main__":
    unittest.main()
