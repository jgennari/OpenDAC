"""Offline checks for bench stimuli and raw capture inspection."""

import hashlib
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
import wave

from measure_tone import estimate_frequency


SCRIPTS = Path(__file__).resolve().parent


def run_script(name, *args):
    return subprocess.run(
        [sys.executable, '-B', str(SCRIPTS / name), *map(str, args)],
        capture_output=True, text=True,
    )


class BenchToneTest(unittest.TestCase):
    def test_stimulus_pcm_and_reproducibility(self):
        with tempfile.TemporaryDirectory() as directory:
            folder = Path(directory)
            result = run_script('bench_tone.py', folder)
            self.assertEqual(result.returncode, 0, result.stderr)
            expected = {
                'calibration-stereo.wav': ((1000, 4096), (2000, 2048)),
                'measurement-stereo.wav': ((1000, 4096), (1000, 4096)),
            }
            for filename, channels in expected.items():
                with self.subTest(filename=filename):
                    path = folder / filename
                    with wave.open(str(path), 'rb') as handle:
                        self.assertEqual(handle.getparams()[:5], (2, 2, 48000, 480000, 'NONE'))
                        pcm = handle.readframes(480000)
                    frames = list(struct.iter_unpack('<hh', pcm))
                    self.assertEqual(len(frames), 480000)
                    self.assertEqual(frames[0], (0, 0))
                    self.assertEqual(frames[-1], (0, 0))
                    if filename == 'measurement-stereo.wav':
                        self.assertTrue(all(left == right for left, right in frames))
                    samples = [(index / 48000, *frame)
                               for index, frame in enumerate(frames[480:960])]
                    for index, (frequency, peak) in enumerate(channels):
                        self.assertEqual(max(frame[index] for frame in frames), peak)
                        self.assertEqual(min(frame[index] for frame in frames), -peak)
                        self.assertAlmostEqual(
                            estimate_frequency(samples, index + 1, 0, peak / 10), frequency,
                        )

            copies = folder / 'second'
            result = run_script('bench_tone.py', copies)
            self.assertEqual(result.returncode, 0, result.stderr)
            for filename in expected:
                self.assertEqual((folder / filename).read_bytes(), (copies / filename).read_bytes())


class CaptureInspectionTest(unittest.TestCase):
    def test_inventory_reports_original_bytes_without_interpretation(self):
        with tempfile.TemporaryDirectory() as directory:
            waveform = Path(directory) / 'capture.wav'
            screenshot = Path(directory) / 'capture.bmp'
            contents = bytes(range(256)) * 300
            waveform.write_bytes(contents)
            screenshot.write_bytes(b'synthetic screenshot fixture')

            result = run_script('fnirsi_capture.py', waveform, screenshot, '--offset', '0x80')
            self.assertEqual(result.returncode, 0, result.stderr)
            report = json.loads(result.stdout)
            capture = report['waveform']
            self.assertEqual(capture['size_bytes'], len(contents))
            self.assertEqual(capture['sha256'], hashlib.sha256(contents).hexdigest())
            self.assertEqual(report['screenshot']['sha256'],
                             hashlib.sha256(screenshot.read_bytes()).hexdigest())
            self.assertEqual(capture['previews'], [
                {'offset_bytes': offset, 'hex': contents[offset:offset + 64].hex(' ')}
                for offset in (0, 128, len(contents) - 64)
            ])
            self.assertEqual(waveform.read_bytes(), contents)

    def test_rejects_missing_or_reused_evidence_and_invalid_offset(self):
        with tempfile.TemporaryDirectory() as directory:
            waveform = Path(directory) / 'capture.wav'
            screenshot = Path(directory) / 'capture.bmp'
            waveform.write_bytes(b'raw')
            result = run_script('fnirsi_capture.py', waveform, screenshot)
            self.assertEqual(result.returncode, 2)
            self.assertEqual(result.stdout, '')
            result = run_script('fnirsi_capture.py', waveform, waveform)
            self.assertEqual(result.returncode, 2)
            self.assertIn('separate files', result.stderr)
            screenshot.write_bytes(b'image')
            result = run_script('fnirsi_capture.py', waveform, screenshot, '--offset', '3')
            self.assertEqual(result.returncode, 2)
            self.assertIn('outside the file', result.stderr)
