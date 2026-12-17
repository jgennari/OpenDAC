"""Generate deterministic 48 kHz stereo qualification tones on the development Mac."""
import math
from pathlib import Path
import struct
import wave

RATE = 48000


def chunk(tag, data):
    return tag + struct.pack("<I", len(data)) + data + bytes(len(data) % 2)


def track(folder, number, seconds, frequencies):
    name = f"ECHO0{number}"
    info = b"INFO" + b"".join(chunk(tag, value.encode() + b"\0") for tag, value in [
        (b"INAM", name), (b"IART", "EchoLab"), (b"IPRD", "Scope"), (b"ITRK", str(number))
    ])
    fmt = struct.pack("<HHIIHH", 1, 2, RATE, RATE * 4, 4, 16)
    pcm = bytearray()
    for i in range(RATE):
        pcm.extend(struct.pack("<hh", *(round(8192 * math.sin(2 * math.pi * f * i / RATE))
                                        for f in frequencies)))
    path = folder / (name + ".WAV")
    with path.open("xb") as dest:
        header = b"WAVE" + chunk(b"fmt ", fmt) + chunk(b"LIST", info)
        dest.write(b"RIFF" + struct.pack("<I", len(header) + 8 + len(pcm) * seconds))
        dest.write(header + b"data" + struct.pack("<I", len(pcm) * seconds))
        for _ in range(seconds):
            dest.write(pcm)
    with wave.open(str(path)) as src:
        assert src.getparams()[:4] == (2, 2, RATE, RATE * seconds)
        assert src.readframes(RATE) == pcm
    print(path, frequencies, seconds)


if __name__ == "__main__":
    folder = Path.home() / "Downloads" / "EchoLab-Scope"
    folder.mkdir(exist_ok=True)
    track(folder, 1, 60, (1000, 500))
    track(folder, 2, 15, (500, 1000))
