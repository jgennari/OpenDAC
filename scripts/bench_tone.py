"""Generate the v0.2.6 stereo calibration and measurement stimuli."""

import argparse
import math
from pathlib import Path
import struct
import wave


SAMPLE_RATE = 48_000
FRAME_COUNT = 10 * SAMPLE_RATE
FADE_FRAMES = SAMPLE_RATE // 100

STIMULI = {
    'calibration-stereo.wav': ((1000, 4096), (2000, 2048)),
    'measurement-stereo.wav': ((1000, 4096), (1000, 4096)),
}


def write_stimuli(directory):
    directory.mkdir(parents=True, exist_ok=True)
    for filename, channels in STIMULI.items():
        # Both frequencies repeat exactly at an integer number of samples.
        periods = []
        for frequency, peak in channels:
            period = SAMPLE_RATE // frequency
            periods.append([peak * math.sin(math.tau * index / period)
                            for index in range(period)])

        pcm = bytearray(FRAME_COUNT * 4)
        for frame in range(FRAME_COUNT):
            gain = min(frame, FRAME_COUNT - 1 - frame, FADE_FRAMES) / FADE_FRAMES
            left, right = (round(gain * period[frame % len(period)]) for period in periods)
            struct.pack_into('<hh', pcm, frame * 4, left, right)

        path = directory / filename
        with wave.open(str(path), 'wb') as handle:
            handle.setparams((2, 2, SAMPLE_RATE, FRAME_COUNT, 'NONE', 'not compressed'))
            handle.writeframes(pcm)
        print(path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path, help='output directory')
    write_stimuli(parser.parse_args().directory)


if __name__ == '__main__':
    main()
