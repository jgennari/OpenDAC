"""Estimate relative tone levels across one saved DPOS350P display acquisition."""

import argparse
import json
import math
from pathlib import Path
import statistics
import struct


WORDS = 23752
CHANNEL_BYTES = WORDS * 2


def display_channels(data):
    if len(data) < 32:
        raise ValueError('truncated DPOS350P header')
    marker, header, following, anchor, start, length, end, _ = struct.unpack_from('>8I', data)
    if (marker, following - header, anchor, start - following, length, end) != (
        50, 50, 56032, 56032, 2 * CHANNEL_BYTES, len(data)
    ) or header < 32 or start + length != end:
        raise ValueError('unsupported DPOS350P display layout')
    return tuple(struct.unpack_from(f'>{WORDS}H', data, start + i * CHANNEL_BYTES)
                 for i in range(2))


def tone_fit(samples, frequency, rate):
    """Fit a sine, cosine and DC term and return peak and explained AC power."""
    omega = math.tau * frequency / rate
    basis = [[function(omega * i) for i in range(len(samples))]
             for function in (math.cos, math.sin)]
    centered = []
    for row in basis:
        center = statistics.fmean(row)
        centered.append([value - center for value in row])
    c, s = centered
    mean = statistics.fmean(samples)
    x = [value - mean for value in samples]
    cc, ss, cs = sum(v*v for v in c), sum(v*v for v in s), sum(a*b for a, b in zip(c, s))
    xc, xs = sum(a*b for a, b in zip(x, c)), sum(a*b for a, b in zip(x, s))
    det = cc * ss - cs * cs
    a, b = (xc * ss - xs * cs) / det, (xs * cc - xc * cs) / det
    power = sum(v*v for v in x)
    return math.hypot(a, b), (a * xc + b * xs) / power if power else 0.0


def stable_runs(bins, tolerance, minimum):
    start = 0
    while start < len(bins):
        if bins[start]['flags']:
            start += 1
            continue
        low = bins[start]['levels_db'].copy()
        high = low.copy()
        end = start + 1
        while end < len(bins) and not bins[end]['flags']:
            levels = bins[end]['levels_db']
            next_low = list(map(min, zip(low, levels)))
            next_high = list(map(max, zip(high, levels)))
            if any(hi - lo > tolerance for lo, hi in zip(next_low, next_high)):
                break
            low, high = next_low, next_high
            end += 1
        if end - start >= minimum:
            yield start, end
        start = end


def analyze(channels, span, frequencies, bin_count=40, tolerance=0.35, minimum=3):
    if not math.isfinite(span) or span <= 0:
        raise ValueError('visible span must be finite and positive')
    if not math.isfinite(tolerance) or tolerance <= 0 or not 2 <= minimum <= bin_count <= WORDS:
        raise ValueError('invalid plateau criteria')
    rate = WORDS / span
    if not math.isfinite(rate) or any(not math.isfinite(f) or f <= 0 for f in frequencies):
        raise ValueError('invalid display rate or tone frequency')
    if min(frequencies) * (WORDS // bin_count) / rate < 4 or max(frequencies) > rate / 8:
        raise ValueError('unsupported tone sampling: require four cycles per bin and eight values per cycle')

    bins = []
    for i in range(bin_count):
        lo, hi = i * WORDS // bin_count, (i + 1) * WORDS // bin_count
        levels, quality, flags = [], [], []
        for channel, (values, frequency) in enumerate(zip(channels, frequencies), 1):
            samples = values[lo:hi]
            peak, explained = tone_fit(samples, frequency, rate)
            levels.append(20 * math.log10(peak) if peak else None)
            quality.append(explained)
            if peak < 1 or explained < 0.60:
                flags.append(f'CH{channel}: weak or incoherent expected tone; check aliasing, timebase or transition')
                continue
            half = len(samples) // 2
            first, _ = tone_fit(samples[:half], frequency, rate)
            second, _ = tone_fit(samples[half:], frequency, rate)
            if min(first, second) < 1 or abs(20 * math.log10(first / second)) > 0.6:
                flags.append(f'CH{channel}: level changes within bin')
        bins.append({'index': i, 'screen_s': [lo / rate, hi / rate],
                     'levels_db': levels, 'tone_power_fraction': quality, 'flags': flags})

    plateaus = []
    for start, end in stable_runs(bins, tolerance, minimum):
        levels = list(zip(*(entry['levels_db'] for entry in bins[start:end])))
        plateaus.append({
            'bins': [start, end],
            'screen_s': [bins[start]['screen_s'][0], bins[end-1]['screen_s'][1]],
            'levels_db': [statistics.median(values) for values in levels],
            'within_plateau_spread_db': [max(values) - min(values) for values in levels],
        })
    baseline = plateaus[0]['levels_db'] if plateaus else None
    for entry in bins + plateaus:
        levels = entry.pop('levels_db')
        entry['relative_db'] = [
            value - reference if value is not None and not entry.get('flags') else None
            for value, reference in zip(levels, baseline)
        ] if baseline else [None, None]
    warnings = ['Provisional display coordinates; verify the frozen screenshot and event log.']
    if len(plateaus) < 2:
        warnings.append('Fewer than two stable tone plateaus found.')
    if any(entry['flags'] for entry in bins):
        warnings.append('One or more bins excluded from relative estimates.')
    return {'display_values_per_s': rate, 'frequencies_hz': frequencies,
            'warnings': warnings, 'plateaus': plateaus, 'bins': bins}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('waveform', type=Path)
    parser.add_argument('--span-s', required=True, type=float, help='visible screenshot span in seconds')
    parser.add_argument('--frequencies-hz', nargs=2, type=float, default=(1000, 500),
                        metavar=('CH1', 'CH2'))
    parser.add_argument('--bins', type=int, default=40)
    parser.add_argument('--plateau-spread-db', type=float, default=0.35)
    parser.add_argument('--min-plateau-bins', type=int, default=3)
    args = parser.parse_args()
    try:
        report = analyze(display_channels(args.waveform.read_bytes()), args.span_s,
                         args.frequencies_hz, args.bins, args.plateau_spread_db,
                         args.min_plateau_bins)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    print(json.dumps(report, indent=2, allow_nan=False))


if __name__ == '__main__':
    main()
