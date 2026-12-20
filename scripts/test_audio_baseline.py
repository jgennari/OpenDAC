import hashlib
import json
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import audio_baseline as baseline


class TimingTest(unittest.TestCase):
    def test_render_gap_exceeds_nominal_full_fifo(self):
        log = "NTM1 (1000, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 444, 900)\n"
        result = baseline.service_gap(log, 96000)
        self.assertEqual(result["playing_render_gap_us"], 444)
        self.assertAlmostEqual(result["full_fifo_us"], 166.666667, places=5)
        self.assertAlmostEqual(result["gap_over_full_fifo_us"], 277.333333, places=5)
        for bad_log in (log + log, log.replace("444", "-1"), log.replace("444", str(2**32))):
            with self.assertRaises(ValueError):
                baseline.service_gap(bad_log, 96000)

    def test_injected_rearm_gap_with_source_ready(self):
        for delay, fifo, missed in ((0, 16, 0), (166, 32, 0), (167, 32, 1),
                                    (444, 16, 35), (444, 32, 27), (500, 32, 32)):
            with self.subTest(delay=delay, fifo=fifo):
                result = baseline.handoff_window(96000, delay, fifo, 480)
                self.assertEqual(result["completion_to_rearm_us"], delay)
                self.assertEqual(result["serializer_underrun_frame_slots_before_service"], missed)

    def test_source_starvation_remains_distinct_from_service_delay(self):
        result = baseline.handoff_window(96000, 0, 32, 0)
        self.assertIsNone(result["completion_to_rearm_us"])
        self.assertEqual(result["serializer_underrun_frame_slots_before_service"], 0)
        with self.assertRaises(ValueError):
            baseline.handoff_window(96000, 444, 33, 480)


class ReleaseTest(unittest.TestCase):
    def test_archive_sidecar_and_payload(self):
        with tempfile.TemporaryDirectory() as work:
            archive = Path(work) / baseline.RELEASE_NAME
            self.assertEqual(baseline.release_archive(archive), {"status": "missing"})
            payload = b"test RX"
            manifest = {
                "version": "v0.1.1", "commit": baseline.RELEASE_COMMIT,
                "size": len(payload), "sha256": hashlib.sha256(payload).hexdigest(),
            }
            with zipfile.ZipFile(archive, "w") as package:
                package.writestr("latest.json", json.dumps(manifest))
                package.writestr("player.bin", payload)
            archive_sha = baseline.file_digest(archive)["sha256"]
            sidecar = archive.with_suffix(".zip.sha256")
            with patch.object(baseline, "RELEASE_SHA256", archive_sha):
                with self.assertRaises(FileNotFoundError):
                    baseline.release_archive(archive)
                sidecar.write_text(f"{archive_sha}  {archive.name}\n", encoding="ascii")
                self.assertEqual(baseline.release_archive(archive)["player_bin"]["sha256"], manifest["sha256"])
                sidecar.write_text(f"{'0' * 64}  {archive.name}\n", encoding="ascii")
                with self.assertRaisesRegex(ValueError, "published checksum"):
                    baseline.release_archive(archive)


@unittest.skipUnless(shutil.which("ffmpeg") and shutil.which("ffprobe"), "requires FFmpeg and FFprobe")
class ReferenceTest(unittest.TestCase):
    def test_counts_stereo_frames_and_preserves_24_bits(self):
        with tempfile.TemporaryDirectory() as work:
            fixture = Path(work) / "test.flac"
            pcm = struct.pack("<6i", 256, -256, -2**31, 2**31 - 256, 0, 0x12345600) * 32
            subprocess.run([
                "ffmpeg", "-v", "error", "-f", "s32le", "-ar", "96000", "-ac", "2",
                "-i", "pipe:0", "-c:a", "flac", "-bits_per_raw_sample", "24", str(fixture),
            ], input=pcm, check=True)
            result = baseline.pcm_reference(fixture, 96000, 96)
            self.assertEqual(result["frames"], 96)
            self.assertEqual(result["pcm_s32le"], {
                "bytes": len(pcm), "sha256": hashlib.sha256(pcm).hexdigest(),
            })
            with self.assertRaisesRegex(ValueError, "expected 97 whole stereo frames"):
                baseline.pcm_reference(fixture, 96000, 97)
            with self.assertRaisesRegex(ValueError, "88200 Hz"):
                baseline.pcm_reference(fixture, 88200, 96)


if __name__ == "__main__":
    unittest.main()
