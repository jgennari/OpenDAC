"""Verify a TXL2/TXR2 or reference PCM burst in an offline logic capture."""

import argparse
import csv
import math
from pathlib import Path
import struct


BLOCK_COUNTS = (480, 401, 463)
SILENT_FRAMES = 480
SLOT_BITS = 32
FRAME_BITS = 2 * SLOT_BITS
COLUMNS = ("time_s", "bclk", "lrck", "data")


class CaptureError(ValueError):
    """The capture or its reference failed validation."""


def bench_frames():
    frames = []
    for slot, count in enumerate(BLOCK_COUNTS, 1):
        for position in range(1, count + 1):
            tag = (slot << 20) | (position << 8)
            frames.append((tag, tag | 0x80000000))
    return frames


def reference_frames(path):
    raw = path.read_bytes()
    if not raw or len(raw) % 8:
        raise CaptureError("reference must contain whole 8-byte stereo frames")
    return list(struct.iter_unpack("<II", raw))


def read_edges(path):
    """Return BCLK rising samples and (sample index, LRCK level, edge time)."""
    samples, boundaries = [], []
    with path.open(encoding="utf-8-sig", newline="") as file:
        rows = csv.reader(file, strict=True)
        header = [name.strip() for name in next(rows, [])]
        if len(header) != len(COLUMNS) or set(header) != set(COLUMNS):
            raise CaptureError("CSV header must contain time_s,bclk,lrck,data")
        order = [header.index(name) for name in COLUMNS]
        previous = None
        ws_edge = None
        for row in rows:
            if not row:
                continue
            try:
                if len(row) != len(COLUMNS):
                    raise ValueError
                stamp, bclk, lrck, data = (row[i].strip() for i in order)
                time = float(stamp)
                if not math.isfinite(time) or {bclk, lrck, data} - {"0", "1"}:
                    raise ValueError
                bclk, lrck, data = int(bclk), int(lrck), int(data)
            except ValueError:
                raise CaptureError(f"CSV line {rows.line_num}: invalid time or logic levels") from None
            if previous is not None:
                prev_time, prev_bclk, prev_lrck, prev_data = previous
                if time <= prev_time:
                    raise CaptureError(f"CSV line {rows.line_num}: timestamps must increase")
                if lrck != prev_lrck:
                    if ws_edge is not None:
                        raise CaptureError(f"{time:.9g} s: multiple LRCK edges between BCLK samples")
                    ws_edge = time
                if bclk > prev_bclk:
                    if lrck != prev_lrck or data != prev_data:
                        raise CaptureError(f"{time:.9g} s: LRCK/data changes at BCLK sample edge")
                    if ws_edge is not None:
                        boundaries.append((len(samples), lrck, ws_edge))
                        ws_edge = None
                    samples.append((time, data))
            previous = time, bclk, lrck, data
    return samples, boundaries


def clock_rate(times, nominal, name, rate_tolerance, period_tolerance):
    if len(times) < 2:
        raise CaptureError(f"too few {name} edges to measure rate")
    period = 1 / nominal
    for start, end in zip(times, times[1:]):
        width = end - start
        if abs(width / period - 1) > period_tolerance:
            raise CaptureError(
                f"{name} gap or short period at {end:.9g} s: "
                f"{width * 1e9:.1f} ns, expected {period * 1e9:.1f} ns"
            )
    measured = (len(times) - 1) / (times[-1] - times[0])
    if abs(measured / nominal - 1) > rate_tolerance:
        raise CaptureError(f"{name} rate {measured:.3f} Hz, expected {nominal} Hz")
    return measured


def decode(samples, boundaries):
    if not boundaries:
        raise CaptureError("no sampled LRCK transitions")
    first, first_channel, _ = boundaries[0]
    if first > SLOT_BITS:
        raise CaptureError("missing LRCK transition at start of burst")
    if first >= SLOT_BITS - 1 and first_channel == 1:
        # LRCK can already be low in the initial snapshot. The first right
        # transition fixes the preceding left word's position.
        boundaries = [(first - SLOT_BITS, 0, None), *boundaries]

    words = []
    for (start, channel, _), (end, _, _) in zip(boundaries, boundaries[1:]):
        if end - start != SLOT_BITS:
            raise CaptureError(
                f"{samples[end][0]:.9g} s: LRCK slot has {end - start} BCLK cycles, expected 32"
            )
        if channel != len(words) % 2:
            raise CaptureError("first complete slot must be left (LRCK low)")
        word = 0
        # Skip the bit sampled on the start boundary. The LSB is sampled
        # on the next channel's boundary because normal I²S delays the MSB.
        for _, bit in samples[start + 1:end + 1]:
            word = (word << 1) | bit
        words.append(word)

    trailing = len(samples) - 1 - boundaries[-1][0]
    if trailing >= SLOT_BITS:
        raise CaptureError("missing LRCK transition at end of burst")
    if len(words) % 2:
        raise CaptureError("incomplete stereo frame at end of burst")
    return list(zip(words[::2], words[1::2])), boundaries, trailing


def verify(path, rate, source, silent_frames, rate_tolerance=0.01, period_tolerance=0.20):
    samples, boundaries = read_edges(path)
    frames, boundaries, trailing = decode(samples, boundaries)
    expected = source + [(0, 0)] * silent_frames
    for index, (actual, wanted) in enumerate(zip(frames, expected)):
        if actual != wanted:
            time = samples[boundaries[index * 2][0] + 1][0]
            region = "source" if index < len(source) else "silent tail"
            actual_left, actual_right = actual
            wanted_left, wanted_right = wanted
            raise CaptureError(
                f"{region} frame {index + 1} at {time:.9g} s: "
                f"got L/R {actual_left:08x}/{actual_right:08x}, "
                f"expected {wanted_left:08x}/{wanted_right:08x}"
            )
    if len(frames) != len(expected):
        raise CaptureError(
            f"decoded {len(frames)} stereo frames, expected {len(expected)} "
            f"({len(source)} source + {silent_frames} silent)"
        )

    bclk = clock_rate([time for time, _ in samples], rate * FRAME_BITS, "BCLK",
                      rate_tolerance, period_tolerance)
    lrck = clock_rate([time for _, _, time in boundaries if time is not None],
                      rate * 2, "LRCK half-cycle", rate_tolerance, period_tolerance) / 2
    return bclk, lrck, trailing


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture", type=Path, help="edge CSV with time_s,bclk,lrck,data")
    parser.add_argument("--rate", required=True, type=int, choices=(88200, 96000))
    parser.add_argument("--pcm", type=Path, help="raw stereo LE32 source words, excluding tail")
    parser.add_argument("--silent-frames", type=int, default=SILENT_FRAMES,
                        help="zero frames after --pcm source (default: 480)")
    parser.add_argument("--rate-tolerance-pct", type=float, default=1.0)
    parser.add_argument("--period-tolerance-pct", type=float, default=20.0)
    args = parser.parse_args()
    if args.silent_frames < 0 or (args.pcm is None and args.silent_frames != SILENT_FRAMES):
        parser.error("--silent-frames must be nonnegative and requires --pcm for nondefault values")
    if not 0 < args.rate_tolerance_pct < 50 or not 0 < args.period_tolerance_pct < 50:
        parser.error("timing tolerances must be greater than 0 and less than 50 percent")
    try:
        source = reference_frames(args.pcm) if args.pcm else bench_frames()
        bclk, lrck, trailing = verify(args.capture, args.rate, source, args.silent_frames,
                                      args.rate_tolerance_pct / 100, args.period_tolerance_pct / 100)
    except (CaptureError, OSError, UnicodeError, csv.Error) as error:
        parser.exit(1, f"FAIL: {error}\n")
    print(f"PASS: {len(source)} source + {args.silent_frames} silent stereo frames, "
          f"BCLK {bclk:.3f} Hz, LRCK {lrck:.3f} Hz, "
          f"{trailing} trailing BCLK samples beyond final LSB")


if __name__ == "__main__":
    main()
