"""Synthetic capture tests for the offline scope analyzer."""

import csv
import io
import json
import math
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import measure_tone


BASELINE = (-0.003, -0.002)
STEADY = (0, 0.00799)
SHUTDOWN = (0.008, 0.012)
THRESHOLD = 0.002
HOLD = 0.001


def capture(*, right_amplitude=0.15, late_spike=False, jitter=False):
    for index in range(-300, 1201):
        time = index / 100_000
        if jitter and 0 < index < 799:
            time += 0.000002 * math.sin(index)
        left, right = 0.02, -0.01
        if index == -100:
            left -= 0.35
            right += 0.22
        if 0 <= index < 800:
            phase = math.tau * 1000 * time
            left += 0.005 + 0.3 * math.sin(phase)
            right += right_amplitude * math.cos(phase)
        if index == 810:
            left += 0.45
        if index == 840:
            right -= 0.18
        if late_spike and index == 1150:
            right += 0.01
        yield time, left, right


def report(**kwargs):
    return measure_tone.analyze(list(capture(**kwargs)), BASELINE, STEADY, SHUTDOWN,
                                THRESHOLD, HOLD)


def write_capture(handle, rows):
    writer = csv.writer(handle)
    writer.writerow(measure_tone.COLUMNS)
    writer.writerows(rows)


class MeasureToneTests(unittest.TestCase):
    def test_stereo_dc_frequency_amplitude_transients_and_settling(self):
        result = report()
        left = result['channels']['left']
        right = result['channels']['right']
        self.assertEqual(result['windows']['steady']['samples'], 800)
        self.assertAlmostEqual(left['baseline']['dc_v'], 0.02)
        self.assertAlmostEqual(left['steady']['dc_v'], 0.025)
        self.assertAlmostEqual(right['steady']['dc_v'], -0.01)
        self.assertAlmostEqual(left['steady']['frequency_hz'], 1000, places=4)
        self.assertAlmostEqual(right['steady']['frequency_hz'], 1000, places=4)
        self.assertAlmostEqual(left['steady']['peak_to_peak_v'], 0.6)
        self.assertAlmostEqual(right['steady']['ac_rms_v'], 0.15 / math.sqrt(2))
        self.assertAlmostEqual(result['right_minus_left_db'], 20 * math.log10(0.5))
        self.assertAlmostEqual(left['startup']['min_from_baseline_v'], -0.35)
        self.assertEqual(left['startup']['peak_time_s'], -0.001)
        self.assertAlmostEqual(right['startup']['max_from_baseline_v'], 0.22)
        self.assertAlmostEqual(left['shutdown']['peak_abs_from_baseline_v'], 0.45)
        self.assertEqual(left['silence']['settled_at_s'], 0.00811)
        self.assertEqual(right['silence']['settled_at_s'], 0.00841)
        self.assertTrue(result['stereo_silence']['returned'])
        self.assertAlmostEqual(result['stereo_silence']['settle_delay_s'], 0.00041)

    def test_jittered_timestamps_use_actual_time_for_frequency(self):
        result = report(jitter=True)
        for channel in result['channels'].values():
            self.assertAlmostEqual(channel['steady']['frequency_hz'], 1000, places=1)
        self.assertGreater(result['windows']['steady']['max_sample_gap_s'], 1e-5)

    def test_late_excursion_restarts_hold(self):
        result = report(late_spike=True)
        self.assertTrue(result['channels']['left']['silence']['returned'])
        self.assertFalse(result['channels']['right']['silence']['returned'])
        self.assertFalse(result['stereo_silence']['returned'])
        self.assertIsNone(result['stereo_silence']['settle_delay_s'])
        self.assertAlmostEqual(result['stereo_silence']['quiet_tail_s'], 0.00049)

    def test_persistent_dc_after_shutdown_and_flat_steady_channel(self):
        rows = [(time, left, right + (0.006 if time >= 0.008 else 0))
                for time, left, right in capture(right_amplitude=0)]
        result = measure_tone.analyze(rows, BASELINE, STEADY, SHUTDOWN, THRESHOLD, HOLD)
        self.assertIsNone(result['channels']['right']['steady']['frequency_hz'])
        self.assertIsNone(result['right_minus_left_db'])
        self.assertFalse(result['stereo_silence']['returned'])
        self.assertEqual(result['stereo_silence']['quiet_tail_s'], 0)

    def test_invalid_csv(self):
        for body, message in (
            ('time_s,left_v,left_v\n', 'header'),
            ('time_s,left_v,right_v\n0,1\n', 'three finite numbers'),
            ('time_s,left_v,right_v\n0,1,nan\n', 'three finite numbers'),
            ('time_s,left_v,right_v\n0,1,2\n0,1,2\n', 'strictly increasing'),
            ('time_s,left_v,right_v\n0,1,2\n-1,1,2\n', 'strictly increasing'),
            ('time_s,left_v,right_v\n0,1,2\n', 'at least two'),
        ):
            with self.subTest(body=body), self.assertRaisesRegex(ValueError, message):
                measure_tone.read_capture(io.StringIO(body))

    def test_invalid_windows_and_thresholds(self):
        rows = list(capture())
        for baseline, steady, shutdown, threshold, hold, message in (
            ((-1, -0.002), STEADY, SHUTDOWN, THRESHOLD, HOLD, 'within the capture'),
            (BASELINE, STEADY, (0.007, 0.012), THRESHOLD, HOLD, 'disjoint'),
            (BASELINE, (0, 0.000001), SHUTDOWN, THRESHOLD, HOLD, 'steady window'),
            ((-0.003, -0.00001), STEADY, SHUTDOWN, THRESHOLD, HOLD, 'startup window'),
            (BASELINE, STEADY, SHUTDOWN, float('inf'), HOLD, 'silence threshold'),
            (BASELINE, STEADY, SHUTDOWN, THRESHOLD, 0, 'silence hold'),
        ):
            with self.subTest(message=message), self.assertRaisesRegex(ValueError, message):
                measure_tone.analyze(rows, baseline, steady, shutdown, threshold, hold)

    def test_cli(self):
        script = Path(measure_tone.__file__).resolve()
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / 'synthetic.csv'
            with path.open('w', encoding='utf-8-sig', newline='') as handle:
                write_capture(handle, capture())
            command = [sys.executable, str(script), str(path), '--baseline', '-0.003', '-0.002',
                       '--steady', '0', '0.00799', '--shutdown', '0.008', '0.012',
                       '--silence-v', '0.002', '--silence-hold-s', '0.001']
            completed = subprocess.run(command, capture_output=True, text=True, check=True)
            self.assertTrue(json.loads(completed.stdout)['stereo_silence']['returned'])
            command[-1] = '0'
            rejected = subprocess.run(command, capture_output=True, text=True)
            self.assertEqual(rejected.returncode, 2)
            self.assertEqual(rejected.stdout, '')
            self.assertIn('silence hold time', rejected.stderr)


if __name__ == '__main__':
    unittest.main()
