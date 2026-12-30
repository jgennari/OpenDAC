#!/usr/bin/env python3
"""Generate local synthetic SD playback qualification fixtures."""

import argparse
import json
from pathlib import Path
import shutil
import subprocess


def mp3_counts(path, rate, channels):
    # The generator disables ID3 and CRC, so the first bytes are the
    # MPEG header. Its Xing/Info frame is skipped by board/src/mp3.rs.
    with path.open("rb") as audio:
        prefix = audio.read(182)
    mpeg1 = rate >= 32000
    samples = 1152 if mpeg1 else 576
    side = (17 if channels == 1 else 32) if mpeg1 else (9 if channels == 1 else 17)
    tag = prefix[4 + side:]
    if tag[:4] not in (b"Xing", b"Info"):
        raise ValueError(f"{path}: missing MP3 frame count tag")
    flags = int.from_bytes(tag[4:8], "big")
    count = int.from_bytes(tag[8:12], "big")
    if not flags & 1 or not count:
        raise ValueError(f"{path}: missing MP3 frame count")
    offset = 12 + (4 if flags & 2 else 0) + (100 if flags & 4 else 0) + (4 if flags & 8 else 0)
    encoder = tag[offset:offset + 24]
    delay = padding = 0
    if len(encoder) == 24 and encoder.startswith((b"LAME", b"Lavc", b"Lavf")):
        delay = (encoder[21] << 4) | (encoder[22] >> 4)
        padding = ((encoder[22] & 15) << 8) | encoder[23]

    # Firmware applies its 529-frame decoder compensation only when
    # the encoded end padding can cover it. The two adjustments cancel
    # in the total, but a smaller padding disables both trims.
    start_trim, end_trim = (delay + 529, padding - 529) if padding >= 529 else (0, 0)
    encoded_frames = count * samples
    return {
        "encoded_audio_frames": encoded_frames,
        "start_trim_frames": start_trim,
        "end_trim_frames": end_trim,
        "source_frames": encoded_frames - start_trim - end_trim,
    }


def generate_tone(media, relative, rate, channels, seconds):
    path = media / relative
    codec = {
        ".MP3": ["-c:a", "libmp3lame", "-q:a", "4", "-write_xing", "1", "-id3v2_version", "0"],
        ".WAV": ["-c:a", "pcm_s16le"],
        ".FLA": ["-c:a", "flac", "-sample_fmt", "s16", "-f", "flac"],
    }[path.suffix]
    signal = "0.01*sin(2*PI*440*t)"
    if channels == 2:
        signal += "|0.008*sin(2*PI*660*t)"
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-n", "-f", "lavfi",
        "-i", f"aevalsrc={signal}:s={rate}:d={seconds}", *codec, str(path),
    ], check=True)
    counts = mp3_counts(path, rate, channels) if path.suffix == ".MP3" else {
        "source_frames": rate * seconds,
    }
    output_rate = 48000 if path.suffix == ".MP3" and rate < 44100 else rate
    return {
        "path": relative,
        "expected_result": "play",
        "source_hz": rate,
        "source_channels": channels,
        "tone_seconds": seconds,
        **counts,
        "output_hz": output_rate,
        "output_frames": (counts["source_frames"] * output_rate + rate - 1) // rate,
    }


def generate(destination):
    destination.mkdir()
    try:
        media = destination / "media"
        (media / "BENCH").mkdir(parents=True)
        (media / "ALBUM").mkdir()
        tracks = []
        for index, rate in enumerate((8000, 11025, 12000, 16000, 22050, 24000, 32000), 1):
            for suffix, channels in (("A", 1), ("B", 2)):
                tracks.append(generate_tone(media, f"BENCH/{index:02}{suffix}.MP3", rate, channels, 6))

        for name, rate in (("08.MP3", 44100), ("09.WAV", 48000), ("10.FLA", 96000)):
            tracks.append(generate_tone(media, f"BENCH/{name}", rate, 2, 45))

        for name, header in (("11.MP3", b"ID3\xff"), ("12.WAV", b"RIFF"), ("13.FLA", b"fLaC\xff")):
            relative = f"BENCH/{name}"
            (media / relative).write_bytes(header)
            tracks.append({
                "path": relative,
                "expected_result": "reject",
                "source_frames": 0,
                "output_frames": 0,
            })

        for name, rate, channels in (
            ("01.WAV", 48000, 2), ("02.MP3", 24000, 1),
            ("03.FLA", 48000, 2), ("04.MP3", 44100, 2),
        ):
            tracks.append(generate_tone(media, f"ALBUM/{name}", rate, channels, 2))

        (destination / "manifest.json").write_text(
            json.dumps({"media_root": "media", "tracks": tracks}, indent=2) + "\n",
            encoding="utf-8",
        )
    except (Exception, KeyboardInterrupt):
        shutil.rmtree(destination)
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path, help="new directory under an existing parent")
    args = parser.parse_args()
    try:
        generate(args.destination.absolute())
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"{parser.prog}: {error}\n")
    print(args.destination.absolute())


if __name__ == "__main__":
    main()
