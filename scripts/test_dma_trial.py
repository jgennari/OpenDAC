"""Offline wire-format and sequencing tests for the native TX host runner."""

import struct
import unittest

from dma_trial import RATES, VerificationError, capture, decode


def reply(rate, sequence=0, *, status=0, cleanup=1, cycles=None, fifo=0):
    cycles = 960 * 48_000_000 // rate if cycles is None else cycles
    return struct.pack(
        "<BBH4s14I", 1, 0x96, sequence, b"TXD1", status, cleanup, rate,
        480, cycles, 16, 24, 2, 0, 0, fifo, 0, 7, 0,
    )


class FakeLive:
    def __init__(self, failure=None):
        self.rates = []
        self.failure = failure

    def exchange(self, opcode, payload, end):
        assert (opcode, len(payload), end) == (0x16, 4, 64)
        rate, = struct.unpack("<I", payload)
        self.rates.append(rate)
        if rate == self.failure:
            return reply(rate, status=23, cleanup=2)
        return reply(rate, len(self.rates))


class DmaTrialTests(unittest.TestCase):
    def test_both_rates(self):
        live = FakeLive()
        decoded = [decode(report) for report in capture(live, RATES)]
        self.assertEqual(live.rates, list(RATES))
        self.assertEqual([row["tx_cycles"] for row in decoded], [522448, 480000])
        self.assertTrue(all(row["passed"] for row in decoded))

    def test_cleanup_failure_suppresses_next_start(self):
        live = FakeLive(failure=RATES[0])
        reports = capture(live, RATES)
        self.assertEqual(live.rates, [RATES[0]])
        self.assertEqual(decode(reports[0])["cleanup_name"], "halt_unconfirmed")
        self.assertFalse(decode(reports[0])["passed"])

    def test_timing_and_post_cleanup_fifos(self):
        self.assertFalse(decode(reply(96000, cycles=550000))["passed"])
        self.assertFalse(decode(reply(96000, fifo=8))["passed"])

    def test_bad_report(self):
        with self.assertRaises(VerificationError):
            decode(reply(96000)[:-1])
        with self.assertRaises(VerificationError):
            decode(reply(48000))


if __name__ == "__main__":
    unittest.main()
