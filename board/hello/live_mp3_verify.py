"""Replay tagged MP3 from FAT32 to the linked Nano I²S output in Unicorn."""

import argparse
from pathlib import Path
import struct

from unicorn import UC_PROT_READ, UC_PROT_WRITE

from live_flac_verify import CadenceBoard, FIFO_CYCLES, FLAC_ARENA, FLAC_ARENA_END
from live_sd_verify import FAT_LBA, ROOT_LBA, fixture, library_rows, open_sd_folders, wait_frame, wait_player_home
from live_verify import Live, PAGE, PLAYER_PROFILE, TOP, load_image
from live_wav_verify import BACK, DAC_ID, PLAY, SELECT
from wake_verify import check

FIXTURES = Path(__file__).resolve().parents[1] / "tests/fixtures"
# Source frames and the post-gain FIFO checksum from the host decoder test.
CASES = {
    "short": ("mp3-pulse.mp3", 29_760, 0xD6EEE664),
    "crc128": ("mp3-crc-128.mp3", 144_000, 0x56028559),
    "crc192": ("mp3-crc-192.mp3", 144_000, 0x90406D5F),
}
FIRST_PCM = 4


def mp3_disk(path):
    audio = path.read_bytes()
    count = (len(audio) + 511) // 512
    disk = fixture()
    root = struct.pack("<11sB14xHI", b"PULSE   MP3", 0x20, 3, len(audio))
    disk[ROOT_LBA] = root.ljust(512, b"\0")
    fat = disk[FAT_LBA][:12] + struct.pack(f"<{count}I", *range(4, count + 3), 0x0fffffff)
    for offset in range(0, len(fat), 512):
        disk[FAT_LBA + offset // 512] = fat[offset:offset + 512].ljust(512, b"\0")
    for i in range(count):
        disk[ROOT_LBA + 1 + i] = audio[i * 512:(i + 1) * 512].ljust(512, b"\0")
    return disk, ROOT_LBA + count


def verify(image, sd_us, case):
    filename, expected_frames, expected_hash = CASES[case]
    board = CadenceBoard(image, sd_us, False)
    board.cpu.mem_map(FLAC_ARENA, FLAC_ARENA_END - FLAC_ARENA, UC_PROT_READ | UC_PROT_WRITE)
    board.sd.disk, last_lba = mp3_disk(FIXTURES / filename)
    board.wait(lambda: board.menu_started, "muted boot", steps=1, instructions=16_000_000)
    board.enumerate()
    board.wait(lambda: board.panel.acks_read == 1, "OLED startup")
    live = Live(board, dac_id=DAC_ID, audio=True)
    wait_player_home(live, grouped=True)
    open_sd_folders(live)

    def track_row(frame):
        return library_rows(frame, ("PULSE",))

    wait_frame(live, "PULSE.MP3 in Folders", track_row)
    board.play_requested = True
    live.input(PLAY)
    board.wait(lambda: board.playback is not None and board.playback.first_pcm is not None,
               "first MP3 PCM", steps=12_000, instructions=8192)
    check(last_lba not in board.sd.sectors, "fixture was fully read before PCM started")
    model = board.playback
    board.wait(lambda: model.done, "MP3 playback through natural EOF",
               steps=80_000, instructions=8192)

    status = live.exchange(18, 0x92)
    check(status[:4] == b"PCM1", "missing PCM diagnostics")
    sent, total, minimum, media, refill, codec, pcm, timed = struct.unpack_from("<8I", status, 4)
    watermark = len(board.cpu.mem_read(TOP - PAGE, PAGE).lstrip(b"\xa5"))
    stack = max(TOP - board.lowest_sp, watermark)
    print(f"MP3 {case}: {sent}/{total} frames, FIFO min {minimum} words, max refill {refill} us, "
          f"FIFO gap {board.max_gap / 48:.1f} us, {board.empty_count} deadline breaches, "
          f"stack {stack}/{PAGE}, media/codec/PCM errors {media}/{codec}/{pcm}", flush=True)
    if board.first_empty is not None:
        gap, level, frames, lba, pc = board.first_empty
        print(f"First missed deadline: {gap} cycles, {level} TX words, "
              f"{frames} frames sent, sector {lba}, PC {pc:#010x}", flush=True)
    check(last_lba in board.sd.sectors, "MP3 refill never reached the last SD sector")
    check(sent == total == expected_frames and not (media or codec or pcm), "MP3 did not finish cleanly")
    check(0 < stack < PAGE and not board.reset_writes, "MP3 exceeded the stack or reset")
    check(0 < board.max_gap < FIFO_CYCLES and not board.empty_count, "MP3 missed the FIFO deadline")
    check(not board.sd.fifo and not board.sd.raw, "incomplete SD transfer")

    start = model.first_pcm - FIRST_PCM
    stop = start + expected_frames * 2
    check(start >= 32 and start % 2 == 0 and len(model.tx_words) >= stop + 32,
          "misaligned or truncated MP3 PCM")
    digest = 0x811c9dc5
    for word in model.tx_words[start:stop]:
        for byte in word.to_bytes(4, "little"):
            digest = ((digest ^ byte) * 0x01000193) & 0xffffffff
    check(digest == expected_hash, f"MP3 TX checksum {digest:08x}, expected {expected_hash:08x}")
    check(not any(model.tx_words[:start]) and not any(model.tx_words[stop + 128:]),
          "unexpected PCM outside MP3 playback")
    wait_frame(live, "PULSE.MP3 restored after EOF", track_row)

    live.input(BACK)
    wait_frame(live, "SD Card source", lambda frame: frame.library_tile("SD CARD"))
    live.input(BACK)
    wait_frame(live, "Folders", lambda frame: frame.library_tile("FOLDERS"))
    live.input(b"\x01" + struct.pack("<i", 1))
    wait_frame(live, "Files", lambda frame: frame.library_tile("FILES"))
    live.input(SELECT)
    wait_frame(live, "ID3 title in Files", lambda frame: library_rows(frame, ("MPEG PULSE",)))
    print(f"MP3: Folders, tagged catalog, natural EOF, and FIFO checksum {digest:08x}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    parser.add_argument("--sd-us", type=int, default=1100)
    parser.add_argument("--case", choices=(*CASES, "all"), default="short")
    args = parser.parse_args()
    image = load_image(args.elf, profile=PLAYER_PROFILE)
    for case in CASES if args.case == "all" else (args.case,):
        verify(image, args.sd_us, case)
