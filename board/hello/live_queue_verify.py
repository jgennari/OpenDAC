"""Replay cross-folder browsing and Stop against the linked RX64 menu.

Usage: python -B board/hello/live_queue_verify.py path/to/menu.elf
Requires pyelftools and Unicorn. SD, USB and audio hardware are modeled in memory.
"""

import argparse
from pathlib import Path
import struct

from elftools.common.exceptions import ELFError

import live_wav_verify as wav
from live_sd_verify import FAT_LBA, ROOT_LBA, fixture, open_sd_folders, wait_frame
from phase5_verify import Frame
from wake_verify import check


def row(name, cluster, attributes=0x10, size=0):
    return struct.pack('<11sB14xHI', name, attributes, cluster, size)


def directory(*entries):
    return b''.join(entries).ljust(512, b'\0')


def nested_fixture():
    """Move the long WAV into ALBUM1 and give ALBUM2 a distinct track."""
    disk = wav.wav_fixture()
    original = disk[ROOT_LBA][:32]
    fat = (bytearray(disk[FAT_LBA]) + bytearray(disk[FAT_LBA + 1])
           + bytearray(disk[FAT_LBA + 2]) + bytearray(512))
    first_album, second_album, other_track = 390, 391, 392
    for cluster in (first_album, second_album, other_track):
        struct.pack_into('<I', fat, cluster * 4, 0x0FFFFFFF)
    for i in range(4):
        disk[FAT_LBA + i] = bytes(fat[512 * i:512 * (i + 1)])
    disk[ROOT_LBA] = directory(row(b'ALBUM1     ', first_album),
                               row(b'ALBUM2     ', second_album))
    disk[ROOT_LBA + first_album - 2] = directory(original)
    other = fixture()[ROOT_LBA + 1]
    size = struct.unpack_from('<I', other, 4)[0] + 8
    disk[ROOT_LBA + second_album - 2] = directory(row(b'OTHER   WAV', other_track, 0x20, size))
    disk[ROOT_LBA + other_track - 2] = other
    return disk, ROOT_LBA + second_album - 2


def verify(image):
    board = wav.WavBoard(image)
    board.sd.disk, second_album_lba = nested_fixture()
    board.wait(lambda: board.menu_started, 'muted boot', steps=1, instructions=16_000_000)
    board.enumerate()
    board.wait(lambda: board.panel.acks_read == 1, 'OLED startup')
    live = wav.Live(board, dac_id=wav.DAC_ID, audio=True)
    wait_frame(live, 'Home', Frame.legacy_home)

    def label(name, footer=None):
        wait_frame(live, name, lambda frame:
            frame.library(name) and (footer is None or frame.text(2, 25, footer)))

    def now(name):
        wait_frame(live, 'Now Playing ' + name, lambda frame:
                   frame.track('NOW PLAYING', name) and frame.total_time('0:01'))

    select, back, play, right = wav.SELECT, wav.BACK, wav.PLAY, b'\x01' + struct.pack('<i', 1)
    open_sd_folders(live)
    label('ALBUM1')
    live.input(select)
    label('TEST', 'WAV')
    board.play_requested = True
    live.input(play)
    board.wait(lambda: board.playback is not None and board.playback.first_pcm is not None,
               'first WAV PCM', steps=12000, instructions=8192)
    model = board.playback
    live.input(select)
    label('TEST', 'WAV')
    live.input(back)
    label('ALBUM1')
    live.input(right)
    label('ALBUM2')
    before_open = len(board.sd.sectors)
    live.input(select)
    label('OTHER', 'WAV')
    check(not model.done and model.active, 'playback stopped while browsing ALBUM2')
    check(second_album_lba in board.sd.sectors[before_open:], 'ALBUM2 was not read during playback')
    live.input(play)
    now('TEST')
    live.input(back)
    board.wait(lambda: model.done, 'WAV teardown', steps=50000, instructions=8192)
    label('TEST', 'WAV')
    check(not board.sd.fifo and not board.sd.raw and not board.reset_writes,
          'incomplete SD transfer or unexpected reset')
    frames = wav.verify_pcm(model.tx_words, model.first_pcm)
    live.input(back)
    label('ALBUM1')
    used = max(wav.TOP - board.lowest_sp,
               len(board.cpu.mem_read(wav.TOP - wav.PAGE, wav.PAGE).lstrip(b'\xa5')))
    check(0 < used < wav.PAGE, f'stack exhausted or watermark missing: {used}/{wav.PAGE}')
    print(f'Cross-folder browse, original Now Playing, and Stop restoration passed '
          f'with {frames} PCM frames and {used}/{wav.PAGE} stack bytes')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path, help="linked 64 KiB unified Thumb menu ELF")
    args = parser.parse_args()
    try:
        verify(wav.load_image(args.elf, profile="menu64"))
    except (ELFError, OSError, ValueError) as error:
        raise SystemExit(f"verification failed: {error}") from error


if __name__ == "__main__":
    main()
