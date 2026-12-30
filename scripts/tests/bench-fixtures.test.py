"""Check a generated bench fixture package against its intended playback matrix."""

import argparse
from array import array
import json
from pathlib import Path
import subprocess
import sys
import unittest


def expected_tones():
    tones = {}
    for index, rate in enumerate((8000, 11025, 12000, 16000, 22050, 24000, 32000), 1):
        tones[f"BENCH/{index:02}A.MP3"] = (rate, 1, 6)
        tones[f"BENCH/{index:02}B.MP3"] = (rate, 2, 6)
    tones.update({
        "BENCH/08.MP3": (44100, 2, 45),
        "BENCH/09.WAV": (48000, 2, 45),
        "BENCH/10.FLA": (96000, 2, 45),
        "ALBUM/01.WAV": (48000, 2, 2),
        "ALBUM/02.MP3": (24000, 1, 2),
        "ALBUM/03.FLA": (48000, 2, 2),
        "ALBUM/04.MP3": (44100, 2, 2),
    })
    return tones


class Fixtures(unittest.TestCase):
    def test_layout_and_manifest(self):
        self.assertEqual({path.name for path in destination.iterdir()}, {"media", "manifest.json"})
        self.assertEqual({path.name for path in media.iterdir()}, {"BENCH", "ALBUM"})
        files = {path.relative_to(media).as_posix() for path in media.glob("*/*")}
        self.assertEqual(files, tones.keys() | bad_headers.keys())
        self.assertEqual(len(manifest["tracks"]), len(files))
        self.assertEqual(tracks.keys(), files)
        for folder in ("BENCH", "ALBUM"):
            order = [row["path"] for row in manifest["tracks"] if row["path"].startswith(folder + "/")]
            self.assertEqual(order, sorted(order))
        self.assertEqual(manifest["media_root"], "media")

    def test_decode_and_frame_counts(self):
        for relative, (rate, channels, seconds) in tones.items():
            with self.subTest(track=relative):
                path = media / relative
                row = tracks[relative]
                probe = subprocess.check_output([
                    "ffprobe", "-v", "error", "-select_streams", "a:0",
                    "-show_entries", "stream=codec_name,sample_rate,channels",
                    "-of", "json", str(path),
                ])
                codec = {".MP3": "mp3", ".WAV": "pcm_s16le", ".FLA": "flac"}[path.suffix]
                self.assertEqual(json.loads(probe)["streams"], [
                    {"codec_name": codec, "sample_rate": str(rate), "channels": channels},
                ])
                self.assertEqual(row["expected_result"], "play")
                self.assertEqual((row["source_hz"], row["source_channels"], row["tone_seconds"]),
                                 (rate, channels, seconds))
                self.assertEqual(row["source_frames"], rate * seconds)
                if codec == "mp3":
                    self.assertEqual(row["start_trim_frames"], 1105)
                    self.assertGreaterEqual(row["end_trim_frames"], 0)
                    self.assertEqual(row["encoded_audio_frames"] % (1152 if rate >= 32000 else 576), 0)
                    self.assertEqual(row["encoded_audio_frames"] - row["start_trim_frames"]
                                     - row["end_trim_frames"], row["source_frames"])
                output_rate = 48000 if codec == "mp3" and rate < 44100 else rate
                self.assertEqual((row["output_hz"], row["output_frames"]),
                                 (output_rate, output_rate * seconds))

                raw = subprocess.check_output([
                    "ffmpeg", "-nostdin", "-v", "error", "-xerror", "-i", str(path),
                    "-f", "s16le", "-",
                ])
                pcm = array("h", raw)
                if sys.byteorder == "big":
                    pcm.byteswap()
                self.assertEqual(len(pcm), row["source_frames"] * channels)
                # Keep the generated material audible and well below full scale.
                for channel in range(channels):
                    self.assertIn(max(pcm[channel::channels]), range(150, 500))
                    self.assertIn(-min(pcm[channel::channels]), range(150, 500))

    def test_bad_headers(self):
        for relative, header in bad_headers.items():
            with self.subTest(track=relative):
                path = media / relative
                self.assertEqual(path.read_bytes(), header)
                self.assertEqual(tracks[relative], {
                    "path": relative, "expected_result": "reject",
                    "source_frames": 0, "output_frames": 0,
                })
                result = subprocess.run([
                    "ffmpeg", "-nostdin", "-v", "error", "-xerror", "-i", str(path),
                    "-f", "s16le", "-",
                ], capture_output=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(result.stdout, b"")

    def test_existing_destination_is_refused(self):
        before = (destination / "manifest.json").read_bytes()
        generator = Path(__file__).resolve().parents[1] / "bench-fixtures.py"
        result = subprocess.run(
            [sys.executable, str(generator), str(destination)], capture_output=True,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual((destination / "manifest.json").read_bytes(), before)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    destination = args.destination.absolute()
    media = destination / "media"
    manifest = json.loads((destination / "manifest.json").read_text(encoding="utf-8"))
    tracks = {row["path"]: row for row in manifest["tracks"]}
    tones = expected_tones()
    bad_headers = {"BENCH/11.MP3": b"ID3\xff", "BENCH/12.WAV": b"RIFF", "BENCH/13.FLA": b"fLaC\xff"}
    unittest.main(argv=[sys.argv[0]], verbosity=2)
