"""Inspect a local FNIRSI DPOS350P waveform and its paired screenshot as raw bytes."""

import argparse
import hashlib
import json
from pathlib import Path


PREVIEW_BYTES = 64


def inspect_file(path, offsets=()):
    with path.open('rb') as handle:
        digest = hashlib.sha256()
        size = 0
        for block in iter(lambda: handle.read(65536), b''):
            digest.update(block)
            size += len(block)

        previews = {}
        for offset in dict.fromkeys((0, *offsets, max(0, size - PREVIEW_BYTES))):
            if not 0 <= offset < size:
                raise ValueError(f'{path}: byte offset {offset} is outside the file ({size} bytes)')
            handle.seek(offset)
            previews[offset] = handle.read(PREVIEW_BYTES)

    return {
        'path': str(path),
        'size_bytes': size,
        'sha256': digest.hexdigest(),
        'previews': [{'offset_bytes': offset, 'hex': data.hex(' ')}
                     for offset, data in previews.items()],
    }


def byte_offset(value):
    try:
        return int(value, 16 if value.lower().startswith('0x') else 10)
    except ValueError as error:
        raise argparse.ArgumentTypeError('expected a decimal or 0x-prefixed byte offset') from error


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('waveform', type=Path, help='local copy of the scope waveform')
    parser.add_argument('screenshot', type=Path, help='local screenshot of the same frozen acquisition')
    parser.add_argument('--offset', type=byte_offset, action='append', default=[],
                        help='also show up to 64 waveform bytes from this offset (repeatable)')
    args = parser.parse_args()

    try:
        if args.waveform.samefile(args.screenshot):
            raise ValueError('waveform and screenshot must be separate files')
        report = {
            'waveform': inspect_file(args.waveform, args.offset),
            'screenshot': inspect_file(args.screenshot),
        }
    except (OSError, ValueError) as error:
        parser.error(str(error))
    print(json.dumps(report, indent=2))


if __name__ == '__main__':
    main()
