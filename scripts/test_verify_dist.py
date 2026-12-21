"""Check the local verification scheduler without compiling or replaying firmware."""

import io
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest

VERIFY = runpy.run_path(str(Path(__file__).with_name("verify-dist.py")))
Check = VERIFY["Check"]
run_checks = VERIFY["run_checks"]


class VerifyDistTest(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.directory = Path(self.temporary.name)
        self.records = io.StringIO()

    def command(self, name, source, *, after=""):
        return Check(name, (sys.executable, "-c", source), after=after)

    def test_independent_checks_overlap_and_dependency_waits(self):
        started = self.directory / "started"
        released = self.directory / "released"
        pair = self.command("independent", f"""
from pathlib import Path
Path({str(released)!r}).touch()
""")
        prerequisite = self.command("prerequisite", f"""
from pathlib import Path
from time import monotonic, sleep
marker = Path({str(released)!r})
deadline = monotonic() + 5
while not marker.exists() and monotonic() < deadline:
    sleep(0.01)
assert marker.exists(), 'independent check did not overlap'
Path({str(started)!r}).touch()
""")
        dependent = self.command("dependent", f"""
from pathlib import Path
assert Path({str(started)!r}).exists()
""", after="prerequisite")
        run_checks([dependent, prerequisite, pair], self.records, limit=2)
        lines = [line.split("\t")[:2] for line in self.records.getvalue().splitlines()]
        self.assertEqual(lines[-1], ["dependent", "passed"])
        self.assertCountEqual(lines[:-1], [["independent", "passed"], ["prerequisite", "passed"]])

    def test_failure_stops_peers_and_does_not_start_queued_checks(self):
        started = self.directory / "started"
        peer = self.command("peer", "from time import sleep; sleep(30)")
        failing = self.command("failing", "raise SystemExit(7)")
        queued = self.command("queued", f"from pathlib import Path; Path({str(started)!r}).touch()")
        with self.assertRaises(subprocess.CalledProcessError) as error:
            run_checks([peer, failing, queued], self.records, limit=2)
        self.assertEqual(error.exception.returncode, 7)
        self.assertFalse(started.exists())
        self.assertIn("failing\tfailed\t", self.records.getvalue())


if __name__ == "__main__":
    unittest.main()
