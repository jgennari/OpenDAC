"""Generate deterministic 48 kHz stereo qualification tones on the development Mac."""
import argparse
from itertools import repeat
import math
from pathlib import Path
import struct
import wave

RATE = 48000


def chunk(tag, data):
    return tag + struct.pack("<I", len(data)) + data + bytes(len(data) % 2)


def tone_pcm(frequencies, amplitudes, start=0):
    pcm = bytearray()
    for i, amplitude in enumerate(amplitudes, start):
        pcm.extend(struct.pack("<hh", *(round(amplitude * math.sin(2 * math.pi * f * i / RATE))
                                        for f in frequencies)))
    return pcm


def write_wav(path, tags, blocks):
    info = b"INFO" + b"".join(chunk(tag, value.encode() + b"\0") for tag, value in tags)
    fmt = struct.pack("<HHIIHH", 1, 2, RATE, RATE * 4, 4, 16)
    header = b"WAVE" + chunk(b"fmt ", fmt) + chunk(b"LIST", info)
    size = sum(map(len, blocks))
    with path.open("xb") as dest:
        dest.write(b"RIFF" + struct.pack("<I", len(header) + 8 + size))
        dest.write(header + b"data" + struct.pack("<I", size))
        for block in blocks:
            dest.write(block)
    with wave.open(str(path)) as src:
        assert src.getparams()[:4] == (2, 2, RATE, size // 4)
        for block in blocks:
            assert src.readframes(len(block) // 4) == block


def track(folder, number, seconds, frequencies):
    name = f"ECHO0{number}"
    tags = [(b"INAM", name), (b"IART", "EchoLab"), (b"IPRD", "Scope"), (b"ITRK", str(number))]
    pcm = tone_pcm(frequencies, repeat(8192, RATE))
    path = folder / (name + ".WAV")
    write_wav(path, tags, [pcm] * seconds)
    print(path, frequencies, seconds)


def full_scale_track(folder):
    seconds = 75
    frequencies = (1000, 500)
    peak = 32767
    fade_frames = RATE // 10
    fade_in = [peak * i / (fade_frames - 1) for i in range(fade_frames)]
    pcm = tone_pcm(frequencies, repeat(peak, RATE))
    first = tone_pcm(frequencies, fade_in) + pcm[fade_frames * 4:]
    last = pcm[:-fade_frames * 4] + tone_pcm(frequencies, reversed(fade_in), RATE - fade_frames)
    path = folder / "FULL01.WAV"
    tags = [(b"INAM", "FULL01"), (b"IART", "EchoLab"), (b"IPRD", "Full Scale")]
    write_wav(path, tags, [first, *repeat(pcm, seconds - 2), last])
    print(path, frequencies, seconds)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--full-scale", action="store_true", help="write only FULL01.WAV to target/bench026/full")
    if parser.parse_args().full_scale:
        folder = Path(__file__).resolve().parents[1] / "target" / "bench026" / "full"
        folder.mkdir(parents=True, exist_ok=True)
        full_scale_track(folder)
        return

    folder = Path.home() / "Downloads" / "EchoLab-Scope"
    folder.mkdir(exist_ok=True)
    track(folder, 1, 60, (1000, 500))
    track(folder, 2, 15, (500, 1000))


if __name__ == "__main__":
    main()
