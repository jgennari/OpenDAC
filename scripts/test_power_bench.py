"""Tests for the offline paired comparison."""

import contextlib
import csv
import io
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import power_bench


ROWS = [
    ["mock", "1", "1", "stock", "build-a", "nano", "cell", "loop", "bench",
     "battery", "complete", "100"],
    ["mock", "1", "2", "echolab", "build-b", "nano", "cell", "loop", "bench",
     "battery", "complete", "110"],
    ["mock", "2", "2", "stock", "build-a", "nano", "cell", "loop", "bench",
     "battery", "complete", "100"],
    ["mock", "2", "1", "echolab", "build-b", "nano", "cell", "loop", "bench",
     "battery", "complete", "87"],
]


def csv_stream(rows, header=power_bench.COLUMNS):
    handle = io.StringIO(newline="")
    writer = csv.writer(handle)
    writer.writerow(header)
    writer.writerows(rows)
    handle.seek(0)
    return handle


class PowerBenchTests(unittest.TestCase):
    def change(self, field, value, *, at=1):
        rows = [row.copy() for row in ROWS]
        rows[at][power_bench.COLUMNS.index(field)] = value
        return rows

    def check_rejected(self, rows, message, expected_pairs=2):
        with self.assertRaisesRegex(ValueError, message):
            power_bench.read_trials(csv_stream(rows), expected_pairs, 200)

    def test_mock_summary_sorts_pairs_and_uses_signed_paired_deltas(self):
        source, runtimes = power_bench.read_trials(csv_stream(reversed(ROWS)), 2, 200)
        self.assertEqual(runtimes, [(100, 110), (100, 87)])
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            power_bench.print_summary(source, runtimes)
        self.assertIn("MOCK DATA", output.getvalue())
        self.assertIn("2 pairs. Paired delta median -1.5 s, range -13 to +10 s.",
                      output.getvalue())

    def test_requires_all_declared_pairs(self):
        self.check_rejected(ROWS[:-1], "incomplete")
        self.check_rejected(ROWS, "incomplete", expected_pairs=4)
        self.check_rejected([], "incomplete")

    def test_rejects_duplicate_and_unbalanced_orders(self):
        self.check_rejected([*ROWS, ROWS[0]], "duplicate stock")
        self.check_rejected(self.change("position", "1"), "duplicate trial position")
        rows = self.change("position", "1", at=2)
        rows[3][2] = "2"
        self.check_rejected(rows, "opposite run orders")

    def test_requires_matched_conditions_and_single_source(self):
        for field in power_bench.CONDITIONS:
            with self.subTest(field=field):
                self.check_rejected(self.change(field, "different"), "unmatched")
        self.check_rejected(self.change("source", "recorded"), "mixed sources")
        self.check_rejected(self.change("source", "unknown"), "mock or recorded")

    def test_requires_one_distinct_build_per_arm(self):
        self.check_rejected(self.change("build_id", "other"), "build changed")
        rows = self.change("build_id", "build-a")
        rows[3][4] = "build-a"
        self.check_rejected(rows, "distinct build IDs")

    def test_rejects_invalid_status_supply_and_numeric_fields(self):
        self.check_rejected(self.change("status", "aborted"), "complete and battery-only")
        self.check_rejected(self.change("supply", "usb"), "complete and battery-only")
        self.check_rejected(self.change("firmware", "other"), "stock or echolab")
        for value in ("0", "-1", "1.5", "NaN", "Inf", "1e2"):
            with self.subTest(value=value):
                self.check_rejected(self.change("seconds", value), "invalid pair")
        self.check_rejected(self.change("seconds", "200"), "timeout")
        self.check_rejected(self.change("pair", "3"), "outside the declared schedule")
        self.check_rejected(self.change("position", "3"), "outside the declared schedule")

    def test_rejects_invalid_csv(self):
        for header in ((), (*power_bench.COLUMNS[:-1], "pair")):
            with self.subTest(header=header):
                with self.assertRaisesRegex(ValueError, "CSV header"):
                    power_bench.read_trials(csv_stream(ROWS, header), 2, 200)
        self.check_rejected([ROWS[0][:-1]], "missing, blank, or extra")
        self.check_rejected([ROWS[0] + ["extra"]], "missing, blank, or extra")
        self.check_rejected(self.change("conditions_id", " "), "missing, blank, or extra")

    def test_cli_labels_recorded_data_and_emits_no_partial_summary(self):
        recorded = [["recorded", *row[1:]] for row in ROWS]
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "bench.csv"
            cmd = [sys.executable, "-B", power_bench.__file__, str(path),
                   "--timeout-s", "200", "--pairs", "2"]
            path.write_text(csv_stream(recorded).getvalue(), encoding="utf-8")
            good = subprocess.run(cmd, capture_output=True, text=True, check=True)
            self.assertIn("RECORDED DATA", good.stdout)
            path.write_text(csv_stream(recorded[:-1]).getvalue(), encoding="utf-8")
            bad = subprocess.run(cmd, capture_output=True, text=True, check=False)
            self.assertEqual(bad.returncode, 2)
            self.assertIn("incomplete campaign", bad.stderr)
            self.assertEqual(bad.stdout, "")
            path.write_text(",".join(power_bench.COLUMNS) + '\n"unclosed\n',
                            encoding="utf-8")
            malformed = subprocess.run(cmd, capture_output=True, text=True, check=False)
            self.assertEqual(malformed.returncode, 2)
            self.assertEqual(malformed.stdout, "")


if __name__ == "__main__":
    unittest.main()
