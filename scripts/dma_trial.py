"""Run or replay the disconnected-pad native-rate DMAC1 TX trial."""

import argparse
import json
from pathlib import Path
import struct

from phase5_verify import HidTransport, Live, VerificationError

OPCODE = 0x16
RATES = (88_200, 96_000)
STATUSES = dict(enumerate((
    "complete", "idle", "already_attempted", "blocked", "cal_handoff",
    "pads_connected", "transport_busy", "clock_route", "scratch_readback",
    "poll_limit", "evidence_mismatch",
)))
STATUSES.update(enumerate((
    "dma_memory", "dma_configuration", "dma_busy", "dma_error", "tx_underrun",
    "fifo_level", "dma_start", "dma_deadline", "dma_halt",
), start=16))
CLEANUPS = ("unchanged", "restored", "halt_unconfirmed", "rollback_unconfirmed")
FIELDS = (
    "status", "cleanup", "rate", "source_frames", "tx_cycles", "prefill_words",
    "peak_fifo_words", "completed_blocks", "raw_dma_error", "tx_status",
    "final_fifo", "final_channel_enable", "flags", "detail",
)


def decode(report):
    if len(report) != 64 or report[:2] != bytes((1, OPCODE | 0x80)) or report[4:8] != b"TXD1":
        raise VerificationError("Invalid TXD1 report")
    result = dict(zip(FIELDS, struct.unpack_from("<14I", report, 8)))
    status, cleanup, rate = (result[key] for key in ("status", "cleanup", "rate"))
    if (status not in STATUSES or cleanup >= len(CLEANUPS) or rate not in (0, *RATES)
            or result["flags"] & ~7):
        raise VerificationError("Invalid TXD1 status fields")
    expected = 960 * 48_000_000 // rate if rate else 0
    result.update(
        status_name=STATUSES[status],
        cleanup_name=CLEANUPS[cleanup],
        expected_cycles=expected,
        passed=(
            status == 0 and cleanup == 1 and rate in RATES
            and result["source_frames"] == 480 and result["completed_blocks"] == 2
            and result["flags"] == 7
            and 8 <= result["prefill_words"] <= result["peak_fifo_words"] <= 32
            and not (result["tx_status"] & 2)
            and all(result[key] == 0 for key in ("raw_dma_error", "final_fifo", "final_channel_enable"))
            and abs(result["tx_cycles"] - expected) <= expected // 20
        ),
    )
    return result


def exchange(live, rate):
    return live.exchange(OPCODE, struct.pack("<I", rate), 64)


def capture(live, rates):
    reports = []
    for rate in rates:
        report = exchange(live, rate)
        decoded = decode(report)
        if rate and decoded["rate"] != rate:
            raise VerificationError(f"Reply rate {decoded['rate']} disagrees with request {rate}")
        reports.append(report)
        if rate and not decoded["passed"]:
            break
    return reports


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--device", nargs="+", type=int, choices=RATES, metavar="RATE",
                        help="trigger each listed rate sequentially on a running monitor")
    source.add_argument("--status", action="store_true", help="read the last report without triggering TX")
    source.add_argument("--replay", type=Path, help="decode a previously saved capture offline")
    args = parser.parse_args()
    try:
        if args.replay:
            saved = json.loads(args.replay.read_text())
            reports = [bytes.fromhex(report) for report in saved["reports"]]
            if not reports:
                raise VerificationError("No reports in capture")
        else:
            rates = args.device or [0]
            if len(set(rates)) != len(rates):
                raise VerificationError("Each rate can run once per diagnostic boot")
            with HidTransport() as transport:
                reports = capture(Live(transport), rates)
        decoded = [decode(report) for report in reports]
        passed = all(report["passed"] for report in decoded)
        print(json.dumps({
            "passed": passed,
            "trials": decoded,
            "reports": [report.hex() for report in reports],
        }, indent=2))
        return 0 if passed or args.status else 1
    except (VerificationError, OSError, KeyError, TypeError, ValueError) as error:
        parser.exit(1, f"DMA trial failed: {error}\n")


if __name__ == "__main__":
    raise SystemExit(main())
