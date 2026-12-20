import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import prepare_nano_flac as nano


class Conversion(unittest.TestCase):
    @unittest.skipUnless(shutil.which("ffmpeg"), "needs FFmpeg")
    def test_stage_only_high_rate_and_protect_originals(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "original"
            output = Path(tmp) / "portable"
            album = source / "Artist/Album"
            album.mkdir(parents=True)
            for rate in (44100, 88200, 96000):
                subprocess.run([
                    "ffmpeg", "-v", "error", "-f", "lavfi", "-i",
                    f"sine=frequency=440:sample_rate={rate}:duration=0.1",
                    "-ac", "2", "-sample_fmt", "s32", "-metadata", "title=Demo",
                    str(album / f"{rate}.FLAC"),
                ], check=True)
            originals = {p: p.read_bytes() for p in album.iterdir()}
            (album / "._junk.FLAC").write_bytes(b"appledouble")
            with patch("sys.argv", ["prepare", str(source), str(output)]):
                nano.main()
                with self.assertRaises(FileExistsError):
                    nano.main()
            self.assertEqual(len(list(output.rglob("*.FLAC"))), 2)
            for p, contents in originals.items():
                self.assertEqual(p.read_bytes(), contents)
                copy = output / p.relative_to(source)
                if p.stem == "44100":
                    self.assertFalse(copy.exists())
                else:
                    self.assertEqual(nano.info(copy), (48000, 2, 16, 4800, 4096))
                    self.assertIn(b"title=demo", copy.read_bytes().lower())
