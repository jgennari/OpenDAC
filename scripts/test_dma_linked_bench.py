"""Offline tests for TXL2 acceptance and snapshot capture."""

import contextlib
import io
import json
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch

from dma_linked_bench import capture, capture_snapshots, decode, decode_snapshot, main
from phase5_verify import Live, VerificationError


def snapshot_reply(magic=b"TXLD", sequence=0, words=(), version=1, opcode=0x96):
    return struct.pack("<BBH4s14I", version, opcode, sequence, magic,
                       *words, *([0] * (14 - len(words))))


class ScriptedTransport:
    def __init__(self, replies):
        self.requests = []
        self.replies = iter(replies)

    def set_report(self, request):
        self.requests.append(request)

    def get_report(self):
        return next(self.replies)


class DmaLinkedBenchTests(unittest.TestCase):
    def test_memory_faults_prevent_a_pass(self):
        for rate, cycles in ((88200, 992653), (96000, 912000)):
            for fault_bits, faults in (
                (0, []),
                (1 << 31, ["guard"]),
                (1 << 30, ["payload"]),
                (1 << 29, ["descriptor"]),
                (7 << 29, ["guard", "payload", "descriptor"]),
            ):
                with self.subTest(rate=rate, faults=faults):
                    detail = 576_000 | fault_bits
                    report = struct.pack(
                        "<BBH4s14I", 1, 0x96, 1, b"TXL2", 0, 1, rate,
                        1344, cycles, 16, 24, 1, 0, 0, 0, 0, 7, detail,
                    )
                    result = decode(report)
                    self.assertEqual(result["detail"], detail)
                    self.assertEqual(result["memory_faults"], faults)
                    self.assertEqual(result["passed"], not faults)

    def test_rolling_report_and_timing_cache(self):
        report = snapshot_reply(b"TXR2", words=(
            0, 1, 96000, 1344, 912000, 16, 24, 2, 0, 0, 0, 0, 7, 28_800,
        ))
        transport = ScriptedTransport([report])
        self.assertEqual(capture(Live(transport), 96000, rolling=True), report)
        self.assertEqual(transport.requests, [
            struct.pack("<BBHIB55x", 1, 0x16, 0, 96000, 0x52),
        ])
        self.assertTrue(decode(report)["passed"])
        words = (96000, 1, 28801, 30000, 58800, 3, 4, 30002, 30003, 30004, 0xffff00, 28800)
        trace = decode_snapshot(snapshot_reply(b"TXRW", words=words), "rolling")
        self.assertEqual((trace["handoff_irq"], trace["stop"], trace["systick_origin"]),
                         (3, 30004, 0xffff00))

    def test_snapshot_reads_are_rate_zero_and_decode_raw_registers(self):
        words = (88200, 0x20, 0x22, 0, 0x100, 0xFFFFFFFF, 0x301DC20,
                 0x301A020, 0x1000, 1, 0x118, 24)
        deadline = snapshot_reply(words=words)
        halt = snapshot_reply(b"TXLH", sequence=1)
        transport = ScriptedTransport([deadline, halt])
        snapshots = capture_snapshots(Live(transport))
        self.assertEqual(transport.requests, [
            struct.pack("<BBHIB55x", 1, 0x16, 0, 0, 0x44),
            struct.pack("<BBHIB55x", 1, 0x16, 1, 0, 0x48),
        ])
        self.assertEqual(snapshots["deadline"], (deadline, {
            "present": True, "rate": 88200, "raw_tfr": 0x20, "raw_block": 0x22,
            "raw_err": 0, "ch_en": 0x100, "cfg": 0xFFFFFFFF, "llp": 0x301DC20,
            "sar": 0x301A020, "ctl_h": 0x1000, "xfer": 1, "dmacr": 0x118, "fifo": 24,
        }))
        self.assertEqual(snapshots["halt"][0], halt)
        self.assertFalse(snapshots["halt"][1]["present"])
        self.assertTrue(decode_snapshot(snapshot_reply(b"TXLH", words=(96000,)), "halt")["present"])

    def test_snapshots_refuse_older_firmware_and_live_versions(self):
        cases = (
            [snapshot_reply(opcode=0xFF)],
            [snapshot_reply(b"TXL2")],
            [snapshot_reply(b"TXD1")],
            [snapshot_reply(version=0)] * 3,
            [snapshot_reply(sequence=10)] * 3,
        )
        for replies in cases:
            with self.subTest(reply=replies[0][:8]), patch("phase5_verify.time.sleep"):
                transport = ScriptedTransport(replies)
                with self.assertRaisesRegex(VerificationError, "Unable to read TXLD cache"):
                    capture_snapshots(Live(transport))
                self.assertEqual(transport.requests, [
                    struct.pack("<BBHIB55x", 1, 0x16, 0, 0, 0x44),
                ])

    def test_snapshot_decoder_rejects_invalid_header_and_fields(self):
        for report in (
            snapshot_reply(b"TXLH"),
            snapshot_reply(version=0),
            snapshot_reply()[:-1],
            snapshot_reply(words=(48000,)),
            snapshot_reply(words=(0, 1)),
            snapshot_reply(words=(96000,) + (0,) * 11 + (1,)),
            snapshot_reply(words=(96000,) + (0,) * 12 + (1,)),
        ):
            with self.subTest(report=report):
                with self.assertRaises(VerificationError):
                    decode_snapshot(report, "deadline")

    def test_uncertain_start_sends_one_set(self):
        transport = ScriptedTransport([snapshot_reply(sequence=10)] * 3)
        with patch("phase5_verify.time.sleep"), self.assertRaises(VerificationError):
            capture(Live(transport), 96000)
        self.assertEqual(transport.requests, [
            struct.pack("<BBHIB55x", 1, 0x16, 0, 96000, 0x4C),
        ])

    def test_snapshot_cli_capture_and_replay(self):
        deadline = snapshot_reply(words=(96000, 0x20))
        halt = snapshot_reply(b"TXLH", sequence=1, words=(96000,))
        transport = ScriptedTransport([deadline, halt])
        captured = io.StringIO()
        with (patch("sys.argv", ["dma_linked_bench", "--snapshots"]),
              patch("dma_linked_bench.HidTransport",
                    return_value=contextlib.nullcontext(transport)),
              contextlib.redirect_stdout(captured)):
            self.assertEqual(main(), 0)
        saved = json.loads(captured.getvalue())
        self.assertEqual(saved["snapshot_reports"], {"deadline": deadline.hex(), "halt": halt.hex()})
        self.assertTrue(saved["snapshots"]["halt"]["present"])
        saved["snapshots"] = "ignored during replay"
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "snapshots.json"
            path.write_text(json.dumps(saved))
            replayed = io.StringIO()
            with (patch("sys.argv", ["dma_linked_bench", "--replay", str(path)]),
                  patch("dma_linked_bench.HidTransport", side_effect=AssertionError("opened HID")),
                  contextlib.redirect_stdout(replayed)):
                self.assertEqual(main(), 0)
        self.assertEqual(replayed.getvalue(), captured.getvalue())


if __name__ == "__main__":
    unittest.main()
