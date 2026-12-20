"""Offline coverage for the analyzer CSV checker."""

from pathlib import Path
import os
import struct
import subprocess
import sys
import tempfile
import unittest

from check_i2s_capture import CaptureError, bench_frames, reference_frames, verify


def capture_rows(frames, rate=96000, *, initial_left=False, delay=1, gap_at=None):
    """Emit analyzer snapshots with falling-edge drive and rising-edge sampling."""
    channel_bits = [f"{word:032b}" for pair in frames for word in pair]
    serial = ("0" + "".join(channel_bits)) if delay else ("".join(channel_bits) + "0")
    period = 1 / (rate * 64)
    offset = period
    yield f"0,1,{int(not initial_left)},0\n"
    for cycle, data in enumerate(serial):
        if cycle == gap_at:
            offset += period
        ws = (cycle // 32) % 2
        # Quantize to integer nanoseconds like a digital analyzer export.
        falling = round((offset + cycle * period) * 1e9) / 1e9
        rising = round((offset + (cycle + 0.5) * period) * 1e9) / 1e9
        yield f"{falling:.9f},0,{ws},{data}\n"
        yield f"{rising:.9f},1,{ws},{data}\n"


class CaptureTests(unittest.TestCase):
    def setUp(self):
        scratch = os.environ.get("I2S_TEST_TMPDIR")
        directory = tempfile.TemporaryDirectory(dir=scratch)
        self.addCleanup(directory.cleanup)
        self.csv = Path(directory.name) / "edges.csv"
        self.source = [(0x81702345, 0xFE086511), (0x10D9E001, 0xE000223B)]
        self.frames = [*self.source, (0, 0), (0, 0)]

    def write_capture(self, frames, **options):
        with self.csv.open("w", encoding="utf-8") as file:
            file.write("time_s,bclk,lrck,data\n")
            file.writelines(capture_rows(frames, **options))

    def test_firmware_markers_both_rates(self):
        source = bench_frames()
        self.assertEqual(len(source), 1344)
        for frame, tag in ((0, 0x00100100), (479, 0x0011E000), (480, 0x00200100),
                           (880, 0x00219100), (881, 0x00300100), (1343, 0x0031CF00)):
            self.assertEqual(source[frame], (tag, tag + 0x80000000))
        for rate in (88200, 96000):
            with self.subTest(rate=rate):
                self.write_capture(source + [(0, 0)] * 480, rate=rate)
                bclk, lrck, trailing = verify(self.csv, rate, source, 480)
                self.assertAlmostEqual(bclk, rate * 64, delta=2)
                self.assertAlmostEqual(lrck, rate, delta=0.03)
                self.assertEqual(trailing, 0)

    def test_initial_lrck_already_left_and_last_lsb(self):
        self.write_capture(self.source, initial_left=True)
        verify(self.csv, 96000, self.source, 0)
        lines = self.csv.read_text().splitlines(keepends=True)
        self.csv.write_text("".join(lines[:-1]))
        with self.assertRaisesRegex(CaptureError, "incomplete stereo frame"):
            verify(self.csv, 96000, self.source, 0)
        self.csv.write_text("".join([*lines[:2], *lines[4:]]))
        verify(self.csv, 96000, self.source, 0)

    def test_sequence_channels_and_silent_tail(self):
        for frames, message in (
            ([self.source[0][::-1], *self.frames[1:]], "source frame 1"),
            ([self.source[0], self.source[0], *self.frames[2:]], "source frame 2"),
            (self.frames[1:], "source frame 1"),
            ([*self.frames[:-1], (0, 1)], "silent tail frame 4"),
            (self.frames[:-1], "decoded 3 stereo frames"),
            ([*self.frames, (0, 0)], "decoded 5 stereo frames"),
        ):
            with self.subTest(message=message):
                self.write_capture(frames)
                with self.assertRaisesRegex(CaptureError, message):
                    verify(self.csv, 96000, self.source, 2)

    def test_left_justified_is_rejected(self):
        self.write_capture(self.frames, delay=0)
        with self.assertRaisesRegex(CaptureError, "source frame 1"):
            verify(self.csv, 96000, self.source, 2)

    def test_gap_and_wrong_rate(self):
        self.write_capture(self.frames, gap_at=128)
        with self.assertRaisesRegex(CaptureError, "BCLK gap"):
            verify(self.csv, 96000, self.source, 2)
        self.write_capture(self.frames, rate=88200)
        with self.assertRaisesRegex(CaptureError, "BCLK rate"):
            verify(self.csv, 96000, self.source, 2)

    def test_missing_capture_clock_and_ambiguous_sample(self):
        self.write_capture(self.frames)
        lines = self.csv.read_text().splitlines(keepends=True)
        self.csv.write_text("".join([*lines[:20], *lines[22:]]))
        with self.assertRaisesRegex(CaptureError, "LRCK slot has 31"):
            verify(self.csv, 96000, self.source, 2)
        lines[4] = lines[4].rsplit(",", 1)[0] + ",0\n"
        self.csv.write_text("".join(lines))
        with self.assertRaisesRegex(CaptureError, "changes at BCLK sample edge"):
            verify(self.csv, 96000, self.source, 2)

    def test_malformed_csv(self):
        for rows, message in (
            ("1,0,0,0\n1,1,0,0\n", "timestamps must increase"),
            ("NaN,0,0,0\n", "invalid time"),
            ("1,0,X,0\n", "invalid time or logic levels"),
        ):
            with self.subTest(rows=rows):
                self.csv.write_text("time_s,bclk,lrck,data\n" + rows)
                with self.assertRaisesRegex(CaptureError, message):
                    verify(self.csv, 96000, self.source, 2)

    def test_cli_raw_pcm(self):
        pcm = self.csv.with_suffix(".pcm")
        pcm.write_bytes(b"".join(struct.pack("<II", *pair) for pair in self.source))
        self.write_capture(self.frames)
        result = subprocess.run(
            [sys.executable, "-B", str(Path(__file__).with_name("check_i2s_capture.py")),
             str(self.csv), "--rate", "96000", "--pcm", str(pcm), "--silent-frames", "2"],
            capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("PASS: 2 source + 2 silent", result.stdout)
        pcm.write_bytes(b"abc")
        with self.assertRaisesRegex(CaptureError, "whole 8-byte"):
            reference_frames(pcm)


if __name__ == "__main__":
    unittest.main()
