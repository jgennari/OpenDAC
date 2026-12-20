"""Collect or replay the read-only Core B handoff from the live-dma64 monitor."""

import argparse
import json
from pathlib import Path
import struct

from phase5_verify import HidTransport, Live, VerificationError

OPCODE = 0x14
GATES = (0, 3, 4, 5, 6, 7, 8, 9)
RESULTS = (
    "eligible",
    "pmu_or_grf_inaccessible",
    "wrong_core",
    "core_already_released",
    "high_domain_off",
    "memory_path_gated_or_reset",
    "clock_profile",
    "invalid_image",
)
HANDOFFS = ("usb-loader-reset", "battery-cold-boot")


def decode(reports):
    if len(reports) != 2:
        raise VerificationError("CAL1 requires two reports")
    pages = []
    sequences = []
    for page, report in enumerate(reports):
        if len(report) != 64:
            raise VerificationError("CAL1 requires 64-byte reports")
        version, opcode, sequence, magic, index, *words = struct.unpack("<BBH4s14I", report)
        if (version, opcode, magic, index) != (1, OPCODE | 0x80, b"CAL1", page):
            raise VerificationError(f"Invalid CAL1 page {page} header")
        pages.append(words)
        sequences.append(sequence)
    if sequences[1] != ((sequences[0] + 1) & 0xffff):
        raise VerificationError("CAL1 reports have nonconsecutive Live sequences")

    clock, state = pages
    presence, result = state[3:5]
    if presence & ~3 or result >= len(RESULTS) or any(state[9:]):
        raise VerificationError("Invalid CAL1 flags, result or reserved words")
    power = state[5:7] if presence & 1 else None
    core = state[7:9] if presence & 2 else None
    if ((power is None and any(state[5:7])) or (core is None and any(state[7:9]))
            or (presence != 3) != (result == 1)):
        raise VerificationError("Inconsistent CAL1 availability")

    return {
        "validation": RESULTS[result],
        "apll": clock[:3],
        "mode": clock[3],
        "clock_select": clock[4],
        "gates": {str(index): word for index, word in zip(GATES, clock[5:])},
        "resets": {str(index): word for index, word in enumerate(state[:3], 1)},
        "power": None if power is None else dict(request=power[0], status=power[1]),
        "core": None if core is None else dict(cpu_id=core[0], cal_status=core[1]),
    }


def capture(live):
    return [live.exchange(OPCODE, bytes((page,)), 64) for page in range(2)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--device", choices=HANDOFFS, metavar="HANDOFF",
                        help="read an existing monitor after usb-loader-reset or battery-cold-boot")
    source.add_argument("--replay", type=Path, help="decode reports from a saved JSON capture offline")
    args = parser.parse_args()
    try:
        if args.device:
            handoff = args.device
            with HidTransport() as transport:
                reports = capture(Live(transport))
        else:
            saved = json.loads(args.replay.read_text())
            handoff = saved["handoff"]
            if handoff not in HANDOFFS:
                raise VerificationError("Unknown handoff label")
            reports = [bytes.fromhex(report) for report in saved["reports"]]
        print(json.dumps({
            "handoff": handoff,
            "reports": [report.hex() for report in reports],
            **decode(reports),
        }, indent=2))
    except (VerificationError, OSError, KeyError, TypeError, ValueError) as error:
        parser.exit(1, f"CAL handoff failed: {error}\n")


if __name__ == "__main__":
    main()
