"""Capture or replay a TXL2 report from the isolated finite-LLP monitor."""

import argparse
import json
from pathlib import Path
import struct

from dma_trial import CLEANUPS, OPCODE, RATES, STATUSES
from phase5_verify import HidTransport, Live, VerificationError

SUBCOMMAND = 0x4C
GAP_CYCLES = 576_000
SOURCE_FRAMES = 1344
WIRE_FRAMES = SOURCE_FRAMES + 480
FIELDS = (
    "status", "cleanup", "rate", "source_frames", "tx_cycles", "prefill_words",
    "peak_fifo_words", "terminal_events", "raw_dma_error", "tx_status",
    "final_fifo", "final_channel_enable", "flags", "detail",
)
MEMORY_FAULTS = ((31, "guard"), (30, "payload"), (29, "descriptor"))


def request(rate):
    return struct.pack("<IB", rate, SUBCOMMAND)


def decode(report):
    if len(report) != 64 or report[:2] != bytes((1, OPCODE | 0x80)) or report[4:8] != b"TXL2":
        raise VerificationError("Invalid TXL2 report")
    result = dict(zip(FIELDS, struct.unpack_from("<14I", report, 8)))
    status, cleanup, rate = (result[key] for key in ("status", "cleanup", "rate"))
    if (status not in STATUSES or cleanup >= len(CLEANUPS) or rate not in (0, *RATES)
            or result["flags"] & ~7):
        raise VerificationError("Invalid TXL2 status fields")
    expected = WIRE_FRAMES * 48_000_000 // rate if rate else 0
    result.update(
        status_name=STATUSES[status],
        cleanup_name=CLEANUPS[cleanup],
        memory_faults=[name for bit, name in MEMORY_FAULTS if result["detail"] & (1 << bit)],
        expected_cycles=expected,
        passed=(
            status == 0 and cleanup == 1 and rate in RATES
            and result["source_frames"] == SOURCE_FRAMES and result["terminal_events"] == 1
            and result["flags"] == 7 and result["detail"] >= GAP_CYCLES
            and 8 <= result["prefill_words"] <= result["peak_fifo_words"] <= 32
            and not (result["tx_status"] & 2)
            and all(result[key] == 0 for key in ("raw_dma_error", "final_fifo", "final_channel_enable"))
            and abs(result["tx_cycles"] - expected) <= expected // 20
        ),
    )
    return result


def capture(live, rate):
    report = live.exchange(OPCODE, request(rate), 64)
    if rate and decode(report)["rate"] != rate:
        raise VerificationError("TXL2 reply rate disagrees with request")
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--isolated-device", type=int, choices=RATES,
                        help="start one trial with both I²S pad routes physically isolated")
    source.add_argument("--status", action="store_true", help="read the cached TXL2 report")
    source.add_argument("--replay", type=Path, help="decode one previously captured JSON report")
    args = parser.parse_args()
    try:
        if args.replay:
            report = bytes.fromhex(json.loads(args.replay.read_text())["report"])
        else:
            with HidTransport() as transport:
                report = capture(Live(transport), args.isolated_device or 0)
        result = decode(report)
        print(json.dumps({"trial": result, "report": report.hex()}, indent=2))
        return 0 if result["passed"] or args.status else 1
    except (VerificationError, OSError, KeyError, TypeError, ValueError) as error:
        parser.exit(1, f"Linked DMA bench failed: {error}\n")


if __name__ == "__main__":
    raise SystemExit(main())
