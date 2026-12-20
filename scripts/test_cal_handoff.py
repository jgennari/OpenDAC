import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest

from cal_handoff import capture, decode
from phase5_verify import Live, VerificationError


CLOCK = [0x4020, 0x9501, 1, 1, 0x330, 4, 0, 0, 0, 0, 0, 0, 0]
STATE = [0, 0, 4, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0]
SCRIPT = Path(__file__).with_name("cal_handoff.py")


def report(page, words, seq=None):
    return struct.pack("<BBH4s14I", 1, 0x94, page if seq is None else seq, b"CAL1", page, *words)


class Replay:
    def __init__(self):
        self.requests = []

    def set_report(self, request):
        self.requests.append(request)

    def get_report(self):
        return (report(0, CLOCK), report(1, STATE))[len(self.requests) - 1]


class CalHandoffTest(unittest.TestCase):
    def test_nano_usb_loader_snapshot(self):
        path = SCRIPT.parents[1] / "board/tests/fixtures/cal-usb-loader.json"
        snapshot = json.loads(path.read_text())
        self.assertEqual(snapshot.pop("handoff"), "usb-loader-reset")
        reports = [bytes.fromhex(row) for row in snapshot.pop("reports")]
        self.assertEqual(decode(reports), snapshot)
        self.assertEqual(snapshot["validation"], "eligible")
        self.assertEqual(snapshot["gates"]["0"], 0)
        self.assertEqual(snapshot["resets"]["3"], 4)

    def test_capture_only_queries_two_pages(self):
        replay = Replay()
        reports = capture(Live(replay))
        self.assertEqual(replay.requests, [
            bytes((1, 0x14, 0, 0, 0)).ljust(64, b"\0"),
            bytes((1, 0x14, 1, 0, 1)).ljust(64, b"\0"),
        ])
        snapshot = decode(reports)
        self.assertEqual(snapshot["validation"], "eligible")
        self.assertEqual(snapshot["apll"], CLOCK[:3])
        self.assertEqual(snapshot["clock_select"], 0x330)
        self.assertEqual(snapshot["gates"]["0"], 4)
        self.assertEqual(snapshot["resets"]["3"], 4)
        self.assertEqual(snapshot["power"], {"request": 0, "status": 0})
        self.assertEqual(snapshot["core"], {"cpu_id": 0, "cal_status": 0})

    def test_availability_is_independent_and_zero_can_be_a_real_read(self):
        for flags in (0, 1, 2):
            state = STATE.copy()
            state[3:5] = [flags, 1]
            snapshot = decode([report(0, CLOCK, 0xffff), report(1, state, 0)])
            self.assertEqual(snapshot["validation"], "pmu_or_grf_inaccessible")
            self.assertEqual(snapshot["power"] is not None, bool(flags & 1))
            self.assertEqual(snapshot["core"] is not None, bool(flags & 2))

    def test_refusal_has_raw_evidence(self):
        state = STATE.copy()
        state[4:7] = [4, 0, 0xffffffff]
        snapshot = decode([report(0, CLOCK), report(1, state)])
        self.assertEqual(snapshot["validation"], "high_domain_off")
        self.assertEqual(snapshot["power"]["status"], 0xffffffff)

    def test_rejects_malformed_pages(self):
        clock = report(0, CLOCK)
        state = report(1, STATE)
        for pages in ([clock], [state, clock], [clock, state[:-1]], [clock, report(1, STATE, 2)]):
            with self.subTest(pages=pages), self.assertRaises(VerificationError):
                decode(pages)
        for offset in (0, 1, 4, 8, 24, 28, 48):
            bad = bytearray(state)
            bad[offset] ^= 0x80
            with self.subTest(offset=offset), self.assertRaises(VerificationError):
                decode([clock, bad])
        for index, value in ((3, 0), (4, 1)):
            bad = STATE.copy()
            bad[index] = value
            with self.subTest(index=index), self.assertRaises(VerificationError):
                decode([clock, report(1, bad)])
        bad = STATE.copy()
        bad[3:6] = [0, 1, 42]
        with self.assertRaises(VerificationError):
            decode([clock, report(1, bad)])

    def test_replay_uses_reports_as_source_of_truth(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "capture.json"
            reports = [report(0, CLOCK).hex(), report(1, STATE).hex()]
            path.write_text(json.dumps(dict(
                handoff="usb-loader-reset", reports=reports, validation="tampered",
            )))
            result = subprocess.check_output([sys.executable, SCRIPT, "--replay", path], text=True)
            self.assertEqual(json.loads(result)["validation"], "eligible")
            self.assertEqual(json.loads(result)["reports"], reports)


if __name__ == "__main__":
    unittest.main()
