"""Summarize host LCOV line hits for the three source trees, excluding tests."""

from collections import Counter
from pathlib import Path
import re
import sys


def test_lines(source):
    # Match the repository's rustfmt layout, including nested test modules.
    skip = set()
    lines = source.read_text().splitlines()
    for start, line in enumerate(lines, 1):
        if match := re.fullmatch(r"( *)mod tests \{", line):
            end = lines.index(match[1] + "}", start)
            skip.update(range(start, end + 2))
    return skip


def summarize(report):
    totals = Counter()
    hits = Counter()
    files = {}
    group = None
    for record in report.read_text().splitlines():
        if record.startswith("SF:"):
            path = Path(record[3:]).resolve().relative_to(Path.cwd())
            group = next((root for root in ("src", "board/src", "sim/src")
                          if path.is_relative_to(root)), None)
            if not group or path.is_relative_to("board/src/bin") or path.name == "tests.rs":
                group = None
                continue
            skip = test_lines(path)
            files[path] = 0
        elif group and record.startswith("DA:"):
            line, count, *_ = record[3:].split(",")
            if int(line) not in skip:
                totals[group] += 1
                hits[group] += int(count) > 0
                files[path] += int(count) == 0
    print("Host Rust lines (excluding tests and board binaries)")
    for group in ("src", "board/src", "sim/src"):
        if not totals[group]:
            sys.exit(f"Missing coverage for {group}")
        print(f"{group:12} {hits[group]:5}/{totals[group]:<5} {hits[group]/totals[group]:6.1%}")
    print("Most uncovered lines")
    for path in sorted(files, key=files.get, reverse=True)[:6]:
        print(f"{files[path]:5}  {path}")


if __name__ == "__main__":
    summarize(Path(sys.argv[1]))
