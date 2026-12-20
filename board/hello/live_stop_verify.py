"""Replay late Back from the indexed Files view of a linked player ELF.

Run with python -B and pyelftools/Unicorn. All peripherals are modeled in memory.
The cadence model records FIFO depletion and continues with a synthetic reserve
so a failing image can still report its Stop acknowledgement and cleanup.
"""

import argparse
from pathlib import Path
import struct

from elftools.common.exceptions import ELFError
from unicorn import UC_PROT_READ, UC_PROT_WRITE

from live_flac_verify import (
    CD_AUDIO, FIFO_CYCLES, FIRST_AUDIO_LBA, FLAC_ARENA, FLAC_ARENA_END,
    CadenceBoard, cd_output, expected_slots, lfn_slot,
)
from live_sd_verify import FAT_LBA, ROOT_LBA, fixture, library_rows, wait_frame, wait_player_home
from live_verify import Live, PLAYER_PROFILE, load_image
from live_wav_verify import DAC_ID, PLAY, SELECT
from wake_verify import check

STOP_AFTER = 44_000


def catalog_disk(count):
    """Build distinct FAT chains with the same CD PCM and similar filenames."""
    audio = CD_AUDIO.read_bytes()
    chunks = [audio[i:i + 512].ljust(512, b"\0") for i in range(0, len(audio), 512)]
    disk = fixture()
    root = bytearray()
    fat = [0x0FFFFFF8, 0x0FFFFFFF, 0x0FFFFFFF]
    for index in range(count):
        alias = f"PULSE{index:03d}FLA".encode()
        name = "PULSE.FLAC" if index == 0 else f"ZZZZZZ{index:02d}.FLAC"
        first = len(fat)
        root += lfn_slot(name, alias) + struct.pack("<11sB14xHI", alias, 0x20, first, len(audio))
        for offset, chunk in enumerate(chunks):
            disk[FIRST_AUDIO_LBA + first - 3 + offset] = chunk
            fat.append(first + offset + 1 if offset + 1 < len(chunks) else 0x0FFFFFFF)
    root += bytes(32)  # Directory end marker, including when the last entry fills a sector.
    cluster = 2
    for offset in range(0, len(root), 512):
        disk[ROOT_LBA + cluster - 2] = bytes(root[offset:offset + 512]).ljust(512, b"\0")
        if offset + 512 < len(root):
            fat[cluster] = len(fat)
            cluster = len(fat)
            fat.append(0x0FFFFFFF)
    encoded_fat = struct.pack(f"<{len(fat)}I", *fat)
    for offset in range(0, len(encoded_fat), 512):
        disk[FAT_LBA + offset // 512] = encoded_fat[offset:offset + 512].ljust(512, b"\0")
    return disk


def open_files(board, count):
    board.cpu.mem_map(FLAC_ARENA, FLAC_ARENA_END - FLAC_ARENA, UC_PROT_READ | UC_PROT_WRITE)
    board.sd.disk = catalog_disk(count)
    board.wait(lambda: board.menu_started, "muted boot", steps=1, instructions=16_000_000)
    board.enumerate()
    board.wait(lambda: board.panel.acks_read == 1, "OLED startup")
    live = Live(board, dac_id=DAC_ID, audio=True)
    wait_player_home(live, grouped=True)
    live.input(SELECT)
    wait_frame(live, "Folders tile", lambda frame: frame.library_tile("FOLDERS"))
    live.input(b"\x01" + struct.pack("<i", 1))
    wait_frame(live, "Files tile", lambda frame: frame.library_tile("FILES"))
    live.input(SELECT)
    for _ in range(600):
        result = live.exchange(19, 0x93)
        check(result[:4] == b"IDX1", "missing index status")
        tracks, _, complete, full, skipped = struct.unpack_from("<5I", result, 4)
        if complete:
            check(tracks == count and not (full or skipped), f"index has {tracks}/{count} files")
            break
    else:
        raise ValueError("Files index did not complete")
    wait_frame(live, "first indexed FLAC", lambda frame: pulse_row(frame, count))
    return live


def pulse_row(frame, count):
    labels = ("PULSE", *(f"ZZZZZZ{index:02d}" for index in range(1, min(count, 4))))
    return library_rows(frame, labels)


def pcm_status(live):
    result = live.exchange(18, 0x92)
    check(result[:4] == b"PCM1", "missing PCM1 diagnostics")
    return struct.unpack_from("<8I", result, 4), result[36:47], struct.unpack_from("<HHII", result, 48)


class StopBoard(CadenceBoard):
    def __init__(self, image):
        super().__init__(image, 2100, False)
        self.stop_gap = 0

    def access(self, cpu, kind, address, size, value, user):
        previous = self.last_poll
        super().access(cpu, kind, address, size, value, user)
        if (self.out_at is not None and previous is not None and self.last_poll != previous
                and self.last_poll >= self.out_at):
            self.stop_gap = max(self.stop_gap, self.last_poll - previous)


def run(image, count, expected):
    board = StopBoard(image)
    live = open_files(board, count)
    print(f"{count} Files entries indexed", flush=True)
    board.play_requested = True
    live.input(PLAY)
    board.wait(lambda: board.playback is not None and board.playback.first_pcm is not None,
               "first FLAC PCM", steps=12_000, instructions=8192)
    model = board.playback
    for threshold in (12_000, 28_000, STOP_AFTER):
        board.wait(lambda: model.done or (len(model.tx_words) - model.first_pcm) // 2 >= threshold,
                   f"playback through {threshold} frames", steps=120_000, instructions=8192)
        # The refill pump continues writing TX words between outer-loop
        # publications of stats[0]. A PCM1 request may read the prior count.
        for _ in range(3):
            before, _, reserve = pcm_status(live)
            check(model.active and not any(before[i] for i in (3, 5, 6)) and reserve[0] > 0,
                  f"playback faulted or ended before late Back: {before}, {reserve}")
            if before[0] >= threshold - 16:
                break
        check(before[0] >= threshold - 16,
              f"PCM1 did not reach {threshold} frames before late Back: {before}")
    check(not board.empty_count, "TX deadline missed before late Back")
    board.stop = True
    board.wait(lambda: model.done, "late Back teardown", steps=120_000, instructions=8192)
    check(board.out_at is not None and board.ack_at is not None, "Back was not acknowledged")
    reply = board.control(0xA1, 1, 0x0300, length=64)
    check(reply == b"\x01\x82\x71\x09".ljust(64, b"\0"), "unexpected Back reply")
    after, recovery, _ = pcm_status(live)
    sent, total, _, media_error, _, codec_error, pcm_error, timed = after
    latency = board.ack_at - board.out_at
    print(f"{count} Files: pre-Back {before[0]} frames, reserve {reserve[0]}, "
          f"OUT to status {latency / 48:.0f} us, max TX gap after Back {board.stop_gap / 48:.1f} us, "
          f"worst overall {board.max_gap / 48:.1f} us, FIFO misses {board.empty_count}, "
          f"PCM1 {sent}/{total} frames, media/codec/PCM {media_error}/{codec_error}/{pcm_error}, "
          f"timed shutdown {timed}, recovery {recovery.hex()}", flush=True)
    if board.first_empty is not None:
        gap, level, frames, lba, pc = board.first_empty
        print(f"First miss: {gap} cycles with {level} TX words after {frames} frames, "
              f"LBA {lba}, PC {pc:#010x}", flush=True)
    check(0 < board.stop_gap <= board.max_gap < FIFO_CYCLES and not board.empty_count,
          f"{count}-entry Files Stop missed the modeled TX FIFO deadline")
    check(not (media_error or codec_error or pcm_error or timed or any(recovery)),
          "confirmed codec shutdown did not finish cleanly")
    check(board.stop_sector == len(board.sd.sectors) and not board.sd.fifo and not board.sd.raw
          and not board.reset_writes, "Stop left SD busy, issued another CMD17 or reset")
    check(latency <= 480_000 and before[0] <= sent < total == len(expected) // 2,
          "Back did not interrupt playback before EOF within the dispatch budget")
    start = model.first_pcm
    end = start + 2 * sent
    check(start % 2 == 0 and model.tx_words[start:end] == expected[:2 * sent]
          and not any(model.tx_words[end + 128:]), "unexpected FLAC prefix or Stop fade tail")
    wait_frame(live, "selected FLAC restored in Files after Back", lambda frame: pulse_row(frame, count))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    parser.add_argument("--tracks", type=int, nargs="+", default=[1, 32])
    args = parser.parse_args()
    if not all(1 <= count <= 32 for count in args.tracks):
        parser.error("--tracks must be between 1 and 32")
    try:
        image = load_image(args.elf, profile=PLAYER_PROFILE)
        expected = list(expected_slots(cd_output()))
        for count in args.tracks:
            run(image, count, expected)
    except (ELFError, OSError, ValueError) as error:
        raise SystemExit(f"verification failed: {error}") from error


if __name__ == "__main__":
    main()
