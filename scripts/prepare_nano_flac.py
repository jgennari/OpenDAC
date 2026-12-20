"""Stage 48 kHz FLAC copies of high-rate stereo recordings in a separate directory."""

import argparse
from pathlib import Path
import shutil
import subprocess
import tempfile


def info(path):
    with path.open('rb') as stream:
        prefix = stream.read(42)
    if (len(prefix) != 42 or prefix[:4] != b'fLaC' or prefix[4] & 127
            or prefix[5:8] != b'\0\0\x22'):
        raise ValueError(f"Missing native FLAC STREAMINFO in {path}")
    config = int.from_bytes(prefix[18:26], 'big')
    return (config >> 44, ((config >> 41) & 7) + 1, ((config >> 36) & 31) + 1,
            config & ((1 << 36) - 1), int.from_bytes(prefix[10:12], 'big'))


def prepare(source, destination):
    rate, channels, _, frames, _ = info(source)
    if rate not in (88200, 96000) or channels != 2:
        return False
    if destination.exists():
        raise FileExistsError(destination)
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=destination.parent) as tmp:
        out = Path(tmp) / 'track.flac'
        subprocess.run([
            'ffmpeg', '-nostdin', '-v', 'error', '-xerror', '-i', str(source),
            '-map', '0:a:0', '-map_metadata', '0', '-af',
            'aresample=48000:osf=s16:dither_method=triangular',
            '-c:a', 'flac', '-compression_level', '5', '-frame_size', '4096', str(out)
        ], check=True)
        hz, ch, bits, samples, block = info(out)
        if ((hz, ch, bits) != (48000, 2, 16) or block > 4608 or not samples
                or frames and abs(samples - frames * 48000 / rate) > 1):
            raise ValueError(f"Unexpected converted format or duration for {source}")
        # Exclusive creation also protects against a concurrent destination change.
        with out.open('rb') as src, destination.open('xb') as dst:
            shutil.copyfileobj(src, dst)
    return True


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path)
    parser.add_argument('destination', type=Path)
    args = parser.parse_args()
    root = args.source.resolve(strict=True)
    target = args.destination.resolve()
    if not root.is_dir() or target.is_relative_to(root) or root.is_relative_to(target):
        parser.error('Use separate, non-overlapping source and output directories')
    for path in sorted(root.rglob('*')):
        rel = path.relative_to(root)
        if (path.suffix.lower() != '.flac' or any(p.startswith('.') for p in rel.parts)
                or path.is_symlink() or not path.is_file()):
            continue
        dest = target / rel
        if not dest.resolve().is_relative_to(target):
            parser.error(f'Output escapes destination directory: {dest}')
        if prepare(path, dest):
            print(dest)


if __name__ == '__main__':
    main()
