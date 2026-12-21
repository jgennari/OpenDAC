import hashlib
import math
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch
import wave

import scope_wavs


def riff_chunks(data):
    offset = 0
    while offset < len(data):
        tag, size = struct.unpack_from("<4sI", data, offset)
        start = offset + 8
        yield tag, data[start:start + size]
        offset = start + size + size % 2


class ScopeWavsTest(unittest.TestCase):
    def setUp(self):
        self.folder = Path(self.enterContext(tempfile.TemporaryDirectory(
            dir=Path(__file__).resolve().parents[1]
        )))

    def test_default_fixtures_match_original_bytes(self):
        (self.folder / "Downloads").mkdir()
        with patch.object(Path, "home", return_value=self.folder), patch("sys.argv", ["scope_wavs.py"]):
            scope_wavs.main()
        output = self.folder / "Downloads" / "EchoLab-Scope"
        self.assertEqual({path.name for path in output.iterdir()}, {"ECHO01.WAV", "ECHO02.WAV"})
        for filename, digest in (
            ("ECHO01.WAV", "74bc3712d0319b889d7d981a824028f86475c81dd21532325433473573778b3f"),
            ("ECHO02.WAV", "c3bfc0f2d42d01a723cb5c603ed94beca889f65b6b51cf001f4df3e39434ae34"),
        ):
            self.assertEqual(hashlib.sha256((output / filename).read_bytes()).hexdigest(), digest)

    def test_full_scale_opt_in_and_no_overwrite(self):
        output = self.folder / "target" / "bench026" / "full"
        fake_script = self.folder / "scripts" / "scope_wavs.py"
        with patch.object(scope_wavs, "__file__", str(fake_script)), patch(
            "sys.argv", ["scope_wavs.py", "--full-scale"]
        ):
            scope_wavs.main()
            path = output / "FULL01.WAV"
            self.assertEqual(list(output.iterdir()), [path])
            original = path.read_bytes()
            with self.assertRaises(FileExistsError):
                scope_wavs.main()
            self.assertEqual(path.read_bytes(), original)
        self.verify_full_scale(path)

    def verify_full_scale(self, path):
        data = path.read_bytes()
        self.assertEqual(struct.unpack_from("<4sI4s", data), (b"RIFF", len(data) - 8, b"WAVE"))
        chunks = dict(riff_chunks(data[12:]))
        self.assertEqual(chunks[b"LIST"][:4], b"INFO")
        self.assertEqual(dict(riff_chunks(chunks[b"LIST"][4:])), {
            b"INAM": b"FULL01\0", b"IART": b"EchoLab\0", b"IPRD": b"Full Scale\0",
        })
        self.assertEqual(len(chunks[b"data"]), 3_600_000 * 4)

        with wave.open(str(path)) as src:
            self.assertEqual(src.getparams()[:5], (2, 2, 48_000, 3_600_000, "NONE"))
            first = src.readframes(48_000)
            steady = src.readframes(48_000)
            for _ in range(72):
                self.assertEqual(src.readframes(48_000), steady)
            last = src.readframes(48_000)
            self.assertEqual(src.readframes(1), b"")

        self.assertEqual(first[:4], bytes(4))
        self.assertEqual(last[-4:], bytes(4))
        fade_bytes = 4_800 * 4
        self.assertEqual(first[fade_bytes:], steady[fade_bytes:])
        self.assertEqual(last[:-fade_bytes], steady[:-fade_bytes])
        for samples in zip(*struct.iter_unpack("<hh", steady)):
            self.assertEqual((min(samples), max(samples)), (-32767, 32767))

        for index, (left, right) in enumerate(struct.iter_unpack("<hh", steady)):
            for sample, period in ((left, 48), (right, 96)):
                expected = round(32767 * math.sin(math.tau * (index % period) / period))
                self.assertLessEqual(abs(sample - expected), 1)
        for fade, reference, gains in (
            (first[:fade_bytes], steady[:fade_bytes], range(4_800)),
            (last[-fade_bytes:], steady[-fade_bytes:], reversed(range(4_800))),
        ):
            for gain, frame, full in zip(gains, struct.iter_unpack("<hh", fade),
                                         struct.iter_unpack("<hh", reference)):
                for sample, peak_sample in zip(frame, full):
                    self.assertLessEqual(abs(sample - round(peak_sample * gain / 4_799)), 1)


if __name__ == "__main__":
    unittest.main()
