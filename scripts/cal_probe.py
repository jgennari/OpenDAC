"""Trigger one silent Core B handshake or replay its captured Live reports."""

import argparse
import json
from pathlib import Path
import struct

from cal_handoff import RESULTS, decode as decode_cal
from phase5_verify import HidTransport, Live, VerificationError

OPCODE = 0x15
TOKEN = b"CALB"
OUTCOMES = (
    "ready",
    *RESULTS[1:],
    "clock_gate_readback",
    "reset_readback",
    "sram_readback",
    "unexpected_marker",
    "core_fault",
    "timeout",
    "guard_or_restore_readback",
    "dma_owner",
    "already_attempted",
    "transport_trial_used",
)
CLEANUPS = ("not_attempted", "restored", "reset_unconfirmed", "gate_unconfirmed")


def capture(live):
    def snapshots():
        return [live.exchange(opcode, bytes((page,)), 64)
                for opcode, pages in ((0x10, 3), (0x14, 2)) for page in range(pages)]

    before = snapshots()
    probe = live.exchange(OPCODE, TOKEN, 52)
    return [*before, probe, *snapshots()]


def decode(reports):
    if len(reports) != 11 or any(len(report) != 64 for report in reports):
        raise VerificationError("Expected eleven 64-byte Live reports")
    for offset, report in enumerate(reports):
        sequence, = struct.unpack_from("<H", report, 2)
        first, = struct.unpack_from("<H", reports[0], 2)
        if sequence != (first + offset) & 0xffff:
            raise VerificationError("Nonconsecutive Live sequences")
    for start in (0, 6):
        for page, report in enumerate(reports[start:start + 3]):
            if report[:2] != b"\x01\x90" or report[4:12] != struct.pack("<4sI", b"DMA1", page):
                raise VerificationError(f"Invalid DMA1 page {page}")
            if page == 2 and any(report[24:]):
                raise VerificationError("Nonzero DMA1 page 2 padding")
    cal = decode_cal(reports[3:5])
    decode_cal(reports[9:11])
    snapshots_match = all(a[4:] == b[4:] for a, b in zip(reports[:5], reports[6:]))
    probe = reports[5]
    if probe[:2] != b"\x01\x95" or probe[4:8] != b"CBP1":
        raise VerificationError("Invalid CBP1 header")
    outcome, cleanup, d0, d1, cleanup_detail, guards, g0, r0, g1, r1, marker, *reserved = (
        struct.unpack_from("<14I", probe, 8)
    )
    if outcome >= len(OUTCOMES) or cleanup >= len(CLEANUPS) or guards & ~7 or any(reserved):
        raise VerificationError("Invalid CBP1 outcome, flags or padding")
    passed = (snapshots_match and (outcome, cleanup, guards) == (0, 1, 7)
              and (g0, r0) == (g1, r1) and r1 & 4 != 0
              and marker == int.from_bytes(TOKEN, "little"))
    return {
        "passed": passed,
        "outcome": OUTCOMES[outcome],
        "cleanup": CLEANUPS[cleanup],
        "detail": [d0, d1],
        "cleanup_detail": cleanup_detail,
        "guard_flags": guards,
        "gate0_before": g0,
        "reset3_before": r0,
        "gate0_after": g1,
        "reset3_after": r1,
        "marker": marker,
        "snapshots_match": snapshots_match,
        "cal_handoff": cal,
        "reports": [report.hex() for report in reports],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--device", action="store_true", help="send the one-shot CALB HID command")
    source.add_argument("--replay", type=Path, help="decode a previously saved capture offline")
    args = parser.parse_args()
    try:
        if args.device:
            with HidTransport() as transport:
                reports = capture(Live(transport))
        else:
            reports = [bytes.fromhex(report) for report in json.loads(args.replay.read_text())["reports"]]
        result = decode(reports)
        print(json.dumps(result, indent=2))
        return 0 if result["passed"] else 1
    except (VerificationError, OSError, KeyError, TypeError, ValueError) as error:
        parser.exit(1, f"CAL probe failed: {error}\n")


if __name__ == "__main__":
    raise SystemExit(main())
