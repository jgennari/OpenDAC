#!/usr/bin/env python3
"""Produce the offline OpenDAC v0.2.0 audio baseline as JSON."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import zipfile


CHUNK = 1024 * 1024
F15 = {
    "menu.elf": "e6ae5abc089a36edefcb174de025e6c1d5d2184fb36060a42c685aafdce2f73e",
    "menu.candidate": "428fcb2c22bbd8678eddc91d8f583495937aa8ce1abe904bd99b2f473e799c1b",
}
F15_COMMIT = "5db519ecbd9c0da78e7b4d1dcd6006fec963a462"
RELEASE_NAME = "OpenDAC-player-v0.1.1.zip"
RELEASE_COMMIT = "d1f5d25063b992d52776605be97d6c0e71a53dd6"
RELEASE_SHA256 = "0161fe10168d9207b6036ad14c80fcf5575bf2f3aa0daeae02424525d335e8d2"
FIXTURES = {
    "here": ("target/here/here.flac", 96000, 18350080),
    "original_88200": ("target/hires/88200.flac", 88200, 14985173),
    "original_96000": ("target/hires/96000.flac", 96000, 16416000),
}
CAPTURES = (
    "d7anchor", "d8anchor", "d8analog", "d8whole", "d8cold",
    "f15whole", "f15gracie", "f15hoz48", "f15recipe",
)


def digest(stream):
    sha = hashlib.sha256()
    size = 0
    for data in iter(lambda: stream.read(CHUNK), b""):
        sha.update(data)
        size += len(data)
    return {"bytes": size, "sha256": sha.hexdigest()}


def file_digest(path):
    with path.open("rb") as stream:
        return digest(stream)


def command_output(args):
    # Media-tool stderr may contain private paths or metadata.
    result = subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    if result.returncode:
        raise ValueError(f"{args[0]} failed (exit {result.returncode})")
    return result.stdout


def pcm_reference(path, rate, expected_frames):
    streams = json.loads(command_output([
        "ffprobe", "-v", "error", "-select_streams", "a",
        "-show_entries", "stream=codec_name,sample_rate,channels,bits_per_raw_sample",
        "-of", "json", str(path),
    ]))["streams"]
    if len(streams) != 1:
        raise ValueError("expected exactly one audio stream")
    stream = streams[0]
    if (stream.get("codec_name"), stream.get("sample_rate"), stream.get("channels"),
            stream.get("bits_per_raw_sample")) != ("flac", str(rate), 2, "24"):
        raise ValueError(f"expected stereo PCM24 FLAC at {rate} Hz")
    with subprocess.Popen([
        "ffmpeg", "-nostdin", "-v", "error", "-xerror", "-i", str(path),
        "-map", "0:a:0", "-c:a", "pcm_s32le", "-f", "s32le", "pipe:1",
    ], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as process:
        pcm = digest(process.stdout)
        if process.wait():
            raise ValueError("FFmpeg decode failed")
    frames, remainder = divmod(pcm["bytes"], 8)
    if remainder or frames != expected_frames:
        raise ValueError(f"expected {expected_frames} whole stereo frames, got {pcm['bytes']} PCM bytes")
    return {
        "rate_hz": rate, "channels": 2, "source_bits": 24, "frames": frames,
        "flac": file_digest(path), "pcm_s32le": pcm,
    }


def release_archive(path):
    sidecar = path.with_name(path.name + ".sha256")
    if not path.exists() and not sidecar.exists():
        return {"status": "missing"}
    archive = file_digest(path)
    fields = sidecar.read_text(encoding="ascii").split()
    if fields != [RELEASE_SHA256, RELEASE_NAME] or archive["sha256"] != RELEASE_SHA256:
        raise ValueError("release archive does not match its published checksum sidecar")
    with zipfile.ZipFile(path) as package:
        manifest = json.loads(package.read("latest.json"))
        with package.open("player.bin") as player:
            payload = digest(player)
    if (manifest.get("version"), manifest.get("commit"), manifest.get("size"),
            manifest.get("sha256")) != ("v0.1.1", RELEASE_COMMIT, payload["bytes"], payload["sha256"]):
        raise ValueError("release archive has an unexpected manifest or payload")
    return {"status": "verified", "archive": archive, "player_bin": payload, "commit": RELEASE_COMMIT}


def report_words(log, prefix, count):
    pattern = rf"^{re.escape(prefix)} \(([0-9]+(?:, [0-9]+){{{count - 1}}})\)$"
    matches = re.findall(pattern, log, flags=re.MULTILINE)
    if len(matches) != 1:
        raise ValueError(f"expected exactly one {prefix} report with {count} words")
    words = [int(word) for word in matches[0].split(", ")]
    if max(words) >= 2**32:
        raise ValueError(f"{prefix} report contains a word outside u32 range")
    return words


def full_fifo_us(rate_hz):
    return 32 * 1_000_000 / (2 * rate_hz)


def service_gap(log, rate_hz):
    meter = report_words(log, "NTM1", 14)
    gap = meter[12]
    budget = full_fifo_us(rate_hz)
    return {
        "rate_hz": rate_hz, "playing_render_gap_us": gap,
        "full_fifo_us": budget, "gap_over_full_fifo_us": gap - budget,
    }


def handoff_window(rate_hz, delay_us, fifo_words, source_reserve_frames):
    """Count missed stereo frame slots in one injected rearm window.

    DMA stops at completion t=0 with a whole-frame FIFO occupancy. Model the
    earliest serializer slot at t=0 and immediate refill at service if a full
    next block is available. No recovery time is inferred for an empty source.
    Source reserve is measured upstream of the FIFO, in complete frames.
    """
    if (rate_hz <= 0 or delay_us < 0 or not 0 <= fifo_words <= 32
            or fifo_words % 2 or source_reserve_frames < 0):
        raise ValueError("invalid handoff window")
    slots = (delay_us * rate_hz + 999_999) // 1_000_000
    rearm_us = delay_us if source_reserve_frames >= 480 else None
    return {
        "rate_hz": rate_hz, "injected_completion_to_service_us": delay_us,
        "completion_to_rearm_us": rearm_us,
        "completion_fifo_words": fifo_words, "source_reserve_frames_at_completion": source_reserve_frames,
        "serializer_underrun_frame_slots_before_service": max(0, slots - fifo_words // 2),
    }


def baseline(root, release_dir):
    launch = root / "target/launch"
    f15 = {name: file_digest(launch / "f15" / name) for name in F15}
    if any(f15[name]["sha256"] != expected for name, expected in F15.items()):
        raise ValueError("f15 ELF or candidate differs from the pinned original")
    captures = {
        name: file_digest(launch / f"{name}.log") for name in CAPTURES
    }
    here_replay = file_digest(root / "target/here/replay.log")
    recipe = (launch / "f15recipe.log").read_text(encoding="utf-8")
    rx = re.search(r"^RX image: .* \(([\d,]+) B\)$", recipe, re.MULTILINE)
    margin = re.search(r"^Low RX ends at 0x[0-9a-f]+ with ([\d,]+) B to the high page$", recipe, re.MULTILINE)
    if not rx or not margin or f"ELF SHA-256 {F15['menu.elf']}" not in recipe.splitlines():
        raise ValueError("f15 recipe log lacks linked size or matching ELF identity")
    gaps = {}
    for name in ("d7anchor", "d8anchor", "d8analog"):
        log = (launch / f"{name}.log").read_text(encoding="utf-8")
        rate_hz = report_words(log, "Final", 14)[1]
        gaps[name] = service_gap(log, rate_hz)
    cold = report_words((launch / "d8cold.log").read_text(encoding="utf-8"), "Final", 14)
    if (cold[1], cold[2], cold[4]) != (88200, 0, 25) or not 0 < cold[13] < 2**31:
        raise ValueError("unexpected d8 cold-start cadence record")

    return {
        "schema_version": 1,
        "f15": {
            "commit": F15_COMMIT, "feature": "live-native-full", "files": f15,
            "linked_rx_bytes": int(rx[1].replace(",", "")),
            "low_rx_margin_bytes": int(margin[1].replace(",", "")),
        },
        "release_virtual_nano": release_archive(release_dir / RELEASE_NAME),
        "ffmpeg_version": command_output(["ffmpeg", "-version"]).decode().splitlines()[0],
        "ffprobe_version": command_output(["ffprobe", "-version"]).decode().splitlines()[0],
        "fixtures": {
            name: pcm_reference(root / path, rate, frames)
            for name, (path, rate, frames) in FIXTURES.items()
        },
        "local_capture_digests": {**captures, "here_replay": here_replay},
        "historical_render_gaps": gaps,
        "historical_silent_dma_cadence": {
            "selected_rate_hz": cold[1], "silent_frames": 1920, "elapsed_us": cold[13],
            "inferred_frames_per_second": 1_920_000_000 / cold[13],
        },
        "full_fifo_budget_us_by_rate": {
            str(rate): full_fifo_us(rate) for rate in (44100, 48000, 88200, 96000)
        },
        "injected_direct_handoff_windows": [
            handoff_window(rate, delay, words, reserve)
            for rate in (88200, 96000)
            for delay in (0, 442, 444, 468, 500)
            for words in (16, 32)
            for reserve in (0, 480)
        ],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent)
    parser.add_argument("--release-dir", type=Path, help="directory holding the ZIP and its .sha256 sidecar")
    args = parser.parse_args()
    try:
        result = baseline(args.root.resolve(), args.release_dir or args.root / "target/epic020/baseline-release")
    except FileNotFoundError as error:
        parser.exit(1, f"audio baseline: required input or tool missing ({Path(error.filename).name})\n")
    except (OSError, ValueError, TypeError, KeyError, zipfile.BadZipFile) as error:
        parser.exit(1, f"audio baseline: {error}\n")
    print(json.dumps(result, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
