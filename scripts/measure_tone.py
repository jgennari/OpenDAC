"""Measure a stereo scope capture from a local CSV file."""

import argparse
import csv
import json
import math


COLUMNS = ('time_s', 'left_v', 'right_v')


def read_capture(handle):
    reader = csv.reader(handle, strict=True)
    header = next(reader, [])
    if len(header) != len(COLUMNS) or set(header) != set(COLUMNS):
        raise ValueError('CSV header must contain time_s, left_v and right_v exactly once')
    indices = [header.index(column) for column in COLUMNS]
    samples = []
    for row in reader:
        try:
            if len(row) != len(COLUMNS):
                raise ValueError
            sample = tuple(float(row[index]) for index in indices)
            if not all(map(math.isfinite, sample)):
                raise ValueError
        except ValueError as error:
            raise ValueError(f'CSV line {reader.line_num} must have three finite numbers') from error
        if samples and sample[0] <= samples[-1][0]:
            raise ValueError(f'CSV line {reader.line_num} time must be strictly increasing')
        samples.append(sample)
    if len(samples) < 2:
        raise ValueError('CSV must contain at least two samples')
    return samples


def window_samples(samples, baseline, steady, shutdown):
    start = samples[0][0]
    end = samples[-1][0]
    for name, (begin, finish) in (
        ('baseline', baseline), ('steady', steady), ('shutdown', shutdown),
    ):
        if not start <= begin < finish <= end:
            raise ValueError(f'{name} start and end must increase within the capture')
    if not baseline[1] < steady[0] or not steady[1] < shutdown[0]:
        raise ValueError('windows must be disjoint and ordered baseline, steady, shutdown')

    windows = {
        'baseline': [sample for sample in samples if baseline[0] <= sample[0] <= baseline[1]],
        'startup': [sample for sample in samples if baseline[1] < sample[0] < steady[0]],
        'steady': [sample for sample in samples if steady[0] <= sample[0] <= steady[1]],
        'shutdown': [sample for sample in samples if shutdown[0] <= sample[0] <= shutdown[1]],
    }
    for name, rows in windows.items():
        if len(rows) < 2:
            raise ValueError(f'{name} window must contain at least two samples')
    return windows


def level(rows, channel, reference):
    count = len(rows)
    dc = math.fsum(row[channel] for row in rows) / count
    low = min(row[channel] for row in rows)
    high = max(row[channel] for row in rows)
    peak = max(rows, key=lambda row: abs(row[channel] - reference))
    return {
        'dc_v': dc,
        'dc_from_baseline_v': dc - reference,
        'min_from_baseline_v': low - reference,
        'max_from_baseline_v': high - reference,
        'peak_abs_from_baseline_v': abs(peak[channel] - reference),
        'peak_time_s': peak[0],
        'peak_to_peak_v': high - low,
        'ac_rms_v': math.sqrt(math.fsum((row[channel] - dc) ** 2 for row in rows) / count),
    }


def estimate_frequency(rows, channel, dc, hysteresis):
    """Average periods between qualified rising crossings of the steady mean."""
    crossings = []
    previous_time = rows[0][0]
    previous = rows[0][channel] - dc
    armed = previous <= -hysteresis
    crossing = None
    for row in rows[1:]:
        time = row[0]
        value = row[channel] - dc
        if value <= -hysteresis:
            armed = True
            crossing = None
        if armed and previous < 0 <= value:
            crossing = previous_time + (time - previous_time) * (-previous / (value - previous))
        if armed and crossing is not None and value >= hysteresis:
            crossings.append(crossing)
            armed = False
        previous_time, previous = time, value
    if len(crossings) >= 3 and crossings[-1] > crossings[0]:
        return (len(crossings) - 1) / (crossings[-1] - crossings[0])
    return None


def silence(rows, channels, references, threshold, hold, shutdown_start):
    quiet_start = None
    for row in rows:
        if any(abs(row[channel] - references[channel]) > threshold for channel in channels):
            quiet_start = None
        elif quiet_start is None:
            quiet_start = row[0]
    quiet_duration = 0.0 if quiet_start is None else rows[-1][0] - quiet_start
    settled_at = quiet_start if quiet_duration >= hold else None
    return {
        'quiet_tail_s': quiet_duration,
        'returned': settled_at is not None,
        'settled_at_s': settled_at,
        'settle_delay_s': None if settled_at is None else settled_at - shutdown_start,
    }


def analyze(samples, baseline, steady, shutdown, silence_v, silence_hold_s):
    if not math.isfinite(silence_v) or silence_v <= 0:
        raise ValueError('silence threshold must be finite and positive')
    if not math.isfinite(silence_hold_s) or silence_hold_s <= 0:
        raise ValueError('silence hold time must be finite and positive')
    windows = window_samples(samples, baseline, steady, shutdown)
    channels = {}
    references = {}
    for channel, name in enumerate(('left', 'right'), start=1):
        rows = windows['baseline']
        reference = math.fsum(row[channel] for row in rows) / len(rows)
        references[channel] = reference
        measurements = {window: level(rows, channel, reference)
                        for window, rows in windows.items()}
        measurements['baseline']['within_silence_threshold'] = (
            measurements['baseline']['peak_abs_from_baseline_v'] <= silence_v
        )
        tone = measurements['steady']
        # Set hysteresis above small crossing noise and require a resolvable swing.
        hysteresis = max(silence_v, tone['peak_to_peak_v'] / 10)
        tone['frequency_hz'] = None
        if tone['peak_to_peak_v'] > 2 * hysteresis:
            tone['frequency_hz'] = estimate_frequency(windows['steady'], channel,
                                                      tone['dc_v'], hysteresis)
        measurements['silence'] = silence(windows['shutdown'], (channel,), references,
                                          silence_v, silence_hold_s, shutdown[0])
        channels[name] = measurements

    left, right = (channels[name]['steady'] for name in ('left', 'right'))
    gain_db = None
    if left['frequency_hz'] is not None and right['frequency_hz'] is not None:
        gain_db = 20 * (math.log10(right['ac_rms_v']) - math.log10(left['ac_rms_v']))
    bounds = dict(baseline=baseline, startup=(baseline[1], steady[0]),
                  steady=steady, shutdown=shutdown)
    return {
        'windows': {
            name: {
                'bounds_s': bounds[name],
                'samples': len(rows),
                'first_sample_s': rows[0][0],
                'last_sample_s': rows[-1][0],
                'max_sample_gap_s': max(current[0] - previous[0]
                                        for previous, current in zip(rows, rows[1:])),
            }
            for name, rows in windows.items()
        },
        'silence_threshold_v': silence_v,
        'silence_hold_s': silence_hold_s,
        'channels': channels,
        'right_minus_left_db': gain_db,
        'stereo_silence': silence(windows['shutdown'], (1, 2), references,
                                  silence_v, silence_hold_s, shutdown[0]),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('capture', help='CSV with time_s, left_v and right_v columns')
    parser.add_argument('--baseline', nargs=2, type=float, required=True, metavar=('START', 'END'),
                        help='idle window in seconds')
    parser.add_argument('--steady', nargs=2, type=float, required=True, metavar=('START', 'END'),
                        help='steady tone window in seconds')
    parser.add_argument('--shutdown', nargs=2, type=float, required=True, metavar=('START', 'END'),
                        help='stop and decay window in seconds')
    parser.add_argument('--silence-v', type=float, required=True,
                        help='maximum absolute deviation from baseline per channel')
    parser.add_argument('--silence-hold-s', type=float, required=True,
                        help='minimum final quiet duration in seconds')
    args = parser.parse_args()

    try:
        with open(args.capture, encoding='utf-8-sig', newline='') as handle:
            samples = read_capture(handle)
        report = analyze(samples, args.baseline, args.steady, args.shutdown,
                         args.silence_v, args.silence_hold_s)
        print(json.dumps(report, indent=2, allow_nan=False))
    except (OSError, ValueError, csv.Error, ArithmeticError) as error:
        parser.error(str(error))


if __name__ == '__main__':
    main()
