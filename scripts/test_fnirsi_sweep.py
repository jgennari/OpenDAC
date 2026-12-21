"""Synthetic display-layout and relative gain sweep regression tests."""

import math
import struct
import unittest

from fnirsi_sweep import WORDS, analyze, display_channels


def capture():
    span = 2
    channels = []
    for frequency, dc in ((1000, 20000), (500, 10000)):
        values = []
        for i in range(WORDS):
            time = span * i / WORDS
            gain = 0 if time < 0.15 else 10 ** ((0 if time < 0.65 else 1 if time < 1.17 else 3) / 20)
            values.append(round(dc + 2000 * gain * math.sin(math.tau * time * frequency + 0.3)))
        channels.append(values)
    offset = 56947
    payload = struct.pack(f'>{2 * WORDS}H', *channels[0], *channels[1])
    header = struct.pack('>8I', 50, 865, 915, 56032, offset, len(payload),
                         offset + len(payload), 18682)
    return header.ljust(offset, b'\0') + payload


class SweepTest(unittest.TestCase):
    def test_gain_plateaus_and_unreliable_bins(self):
        channels = display_channels(capture())
        report = analyze(channels, 2, (1000, 500))
        self.assertEqual(len(report['bins']), 40)
        self.assertEqual(len(report['plateaus']), 3)
        for plateau, expected in zip(report['plateaus'], (0, 1, 3)):
            for value in plateau['relative_db']:
                self.assertAlmostEqual(value, expected, places=2)
        self.assertEqual(report['bins'][0]['relative_db'], [None, None])
        self.assertTrue(report['bins'][23]['flags'])

    def test_wrong_timebase_or_tone(self):
        channels = display_channels(capture())
        with self.assertRaisesRegex(ValueError, 'unsupported tone sampling'):
            analyze(channels, 2, (8000, 500))
        report = analyze(channels, 2, (1300, 700))
        self.assertEqual(report['plateaus'], [])

    def test_unrecognized_layout(self):
        data = capture()
        for malformed in (b'RIFF', data[:-1], bytes(4) + data[4:]):
            with self.subTest(size=len(malformed)), self.assertRaises(ValueError):
                display_channels(malformed)
