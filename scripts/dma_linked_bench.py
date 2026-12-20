"""Capture or replay TXL2 and TXR2 reports from the isolated LLP monitor."""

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
SNAPSHOTS = {
    "deadline": (0x44, b"TXLD"),
    "halt": (0x48, b"TXLH"),
    "rolling": (0x57, b"TXRW"),
}
SNAPSHOT_FIELDS = (
    "rate", "raw_tfr", "raw_block", "raw_err", "ch_en", "cfg", "llp", "sar",
    "ctl_h", "xfer", "dmacr", "fifo",
)


ROLLING_FIELDS = (
    "rate", "handoff_gap_begin", "handoff_gap_end", "final_gap_begin", "final_gap_end",
    "handoff_irq", "rearm", "final_irq", "eof", "stop", "systick_origin", "minimum_cycles",
)


def request(rate, *, rolling=False):
    return struct.pack("<IB", rate, 0x52 if rolling else SUBCOMMAND)


def decode(report):
    if (len(report) != 64 or report[:2] != bytes((1, OPCODE | 0x80))
            or report[4:8] not in (b"TXL2", b"TXR2")):
        raise VerificationError("Invalid linked DMA report")
    rolling = report[4:8] == b"TXR2"
    result = dict(zip(FIELDS, struct.unpack_from("<14I", report, 8)))
    status, cleanup, rate = (result[key] for key in ("status", "cleanup", "rate"))
    if (status not in STATUSES or cleanup >= len(CLEANUPS) or rate not in (0, *RATES)
            or result["flags"] & ~7):
        raise VerificationError("Invalid TXL2 status fields")
    expected = WIRE_FRAMES * 48_000_000 // rate if rate else 0
    memory_faults = [name for bit, name in MEMORY_FAULTS if result["detail"] & (1 << bit)]
    result.update(
        protocol=report[4:8].decode(),
        status_name=STATUSES[status],
        cleanup_name=CLEANUPS[cleanup],
        memory_faults=memory_faults,
        expected_cycles=expected,
        passed=(
            status == 0 and cleanup == 1 and rate in RATES
            and result["source_frames"] == SOURCE_FRAMES and result["terminal_events"] == (2 if rolling else 1)
            and result["flags"] == 7 and not memory_faults and result["detail"] >= (28_800 if rolling else GAP_CYCLES)
            and 8 <= result["prefill_words"] <= result["peak_fifo_words"] <= 32
            and not (result["tx_status"] & 2)
            and all(result[key] == 0 for key in ("raw_dma_error", "final_fifo", "final_channel_enable"))
            and abs(result["tx_cycles"] - expected) <= expected // 20
        ),
    )
    return result


def capture(live, rate, *, rolling=False):
    report = live.exchange(OPCODE, request(rate, rolling=rolling), 64)
    trial = decode(report)
    if trial["protocol"] != ("TXR2" if rolling else "TXL2") or (rate and trial["rate"] != rate):
        raise VerificationError("Linked DMA reply disagrees with request")
    return report


def decode_snapshot(report, name):
    _, magic = SNAPSHOTS[name]
    if len(report) != 64 or report[:2] != bytes((1, OPCODE | 0x80)) or report[4:8] != magic:
        raise VerificationError(f"Invalid {magic.decode()} snapshot reply")
    words = struct.unpack_from("<14I", report, 8)
    rate = words[0]
    if any(words[12:]) or rate not in (0, *RATES) or (rate == 0 and any(words[1:12])):
        raise VerificationError(f"Invalid {magic.decode()} snapshot fields")
    return {"present": rate != 0, **dict(zip(ROLLING_FIELDS if name == "rolling" else SNAPSHOT_FIELDS, words))}


def capture_snapshots(live, *, rolling=False):
    reports = {}
    for name, (selector, magic) in SNAPSHOTS.items():
        if name == "rolling" and not rolling:
            continue
        try:
            report = live.exchange(OPCODE, struct.pack("<IB", 0, selector), 64)
            snapshot = decode_snapshot(report, name)
        except VerificationError as error:
            raise VerificationError(f"Unable to read {magic.decode()} cache: {error}") from error
        reports[name] = (report, snapshot)
    return reports


def snapshot_output(reports):
    return {
        "snapshots": {name: snapshot for name, (_, snapshot) in reports.items()},
        "snapshot_reports": {name: report.hex() for name, (report, _) in reports.items()},
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--isolated-device", type=int, choices=RATES,
                        help="start one trial with both I²S pad routes physically isolated")
    source.add_argument("--status", action="store_true", help="read the cached TXL2 report")
    source.add_argument("--snapshots", action="store_true", help="read the deadline and halt caches")
    source.add_argument("--replay", type=Path, help="decode previously captured bench JSON")
    parser.add_argument("--rolling", action="store_true", help="select TXR2 or include TXRW")
    args = parser.parse_args()
    try:
        if args.replay:
            saved = json.loads(args.replay.read_text())
            if "snapshot_reports" in saved:
                reports = {}
                snapshots = saved["snapshot_reports"]
                names = ("deadline", "halt", "rolling") if "rolling" in snapshots else ("deadline", "halt")
                for name in names:
                    report = bytes.fromhex(snapshots[name])
                    reports[name] = (report, decode_snapshot(report, name))
                print(json.dumps(snapshot_output(reports), indent=2))
                return 0
            report = bytes.fromhex(saved["report"])
        else:
            with HidTransport() as transport:
                live = Live(transport)
                if args.snapshots:
                    print(json.dumps(snapshot_output(capture_snapshots(live, rolling=args.rolling)), indent=2))
                    return 0
                report = capture(live, args.isolated_device or 0, rolling=args.rolling)
        result = decode(report)
        print(json.dumps({"trial": result, "report": report.hex()}, indent=2))
        return 0 if result["passed"] or args.status else 1
    except (VerificationError, OSError, KeyError, TypeError, ValueError) as error:
        parser.exit(1, f"Linked DMA bench failed: {error}\n")


if __name__ == "__main__":
    raise SystemExit(main())
