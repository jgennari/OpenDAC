"""Replay exact FLAC16 through native DMA to EOF and Back during native WAV."""
import argparse
from hashlib import sha256
from pathlib import Path
import struct
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "board/hello"))
from live_engine_play_verify import PlaybackBoard
from live_engine_verify import SAVED_ROUTE, ROUTE_GATES, browse, engine_thread_bounds
from live_flac_verify import ENCODED, FRAMES, flac_fixture, source_frames
from live_native_verify import (
    CAL_BIT, CAL_CLOCKS, CAL_GATE, CAL_RESET, DIGITAL, IDLE_CLOCKS,
    Cal, linked_mirror, status, stream_info,
)
from live_sd_verify import wait_frame
from live_verify import CURRENT, PLAYER_PROFILE, check, load_image
from live_wav_verify import (BACK, PLAY, RATE, SELECT, WAV_FRAMES, WAV_LBA,
                             verify_pcm, verify_report_order, wav_fixture)
from unicorn import UC_MEM_READ


class FlacPlaybackBoard(PlaybackBoard):
    def __init__(self, image, mirror, *, thread_bounds=None):
        super().__init__(image, mirror, thread_bounds=thread_bounds)
        self.sd.disk, self.final_sector = flac_fixture(ENCODED)

    def access(self, cpu, kind, address, size, value, user):
        released = self.releases
        super().access(cpu, kind, address, size, value, user)
        if self.releases != released:
            self.cal = Cal(self.image, cpu, self.mirror)
        if (address == CURRENT and kind == UC_MEM_READ and self.ticks % 16 == 0
                and self.cal is not None and not self.regs[CAL_RESET] & CAL_BIT):
            self.cal.run(cpu)


def start(board, live):
    board.phase = "Play"
    live.input(PLAY)
    board.wait(lambda: board.phase != "Play", "native playback preflight", steps=2048,
               instructions=4096)


def terminal_status(board, live):
    for _ in range(1024):
        begin = board.ticks
        board.wait(lambda: board.ticks - begin >= 128, "paced native player", steps=256,
                   instructions=16384)
        result = status(live)
        if result[0] in (4, 5, 6):
            return result
    raise ValueError(f"Native playback did not retire: {result}")


def verify_teardown(board, live):
    restored = {address: board.regs[address] for address in SAVED_ROUTE}
    restored[ROUTE_GATES] &= 0xf
    check(restored == SAVED_ROUTE and tuple(board.regs[address] for address in CAL_CLOCKS) == IDLE_CLOCKS,
          "Native cleanup did not restore clock and route")
    check(board.codec.registers[0x020000] == 0xfe and board.codec.registers[0x090003] == 0xab,
          "DAC did not power down muted")
    check(live.exchange(0x15, 0x95, b"\xff") == DIGITAL, "Native playback left output busy")


def verify_stack_and_storage(board, live):
    check(not board.sd.fifo and not board.sd.raw and not board.reset_writes,
          "Native replay left pending SD or reset unexpectedly")
    return board.verify_stack(live)


def replay_flac(image, mirror, thread_bounds=None):
    check(stream_info(ENCODED) == (RATE, 16, FRAMES), "unexpected FLAC fixture format")
    board = FlacPlaybackBoard(image, mirror, thread_bounds=thread_bounds)
    live = browse(board, "PULSE", "FLAC")
    read_start = len(board.sd.sectors)
    start(board, live)
    board.wait(lambda: any(board.blocks[-1]) if board.blocks else False, "first FLAC PCM",
               steps=16_000, instructions=4096)
    print("FLAC16 Core B decode reached native DMA", flush=True)
    refill_start = len(board.sd.sectors)
    check(board.final_sector not in board.sd.sectors[read_start:refill_start],
          "FLAC source was fully read before playback began")
    result = terminal_status(board, live)
    check(result[:5] == (4, RATE, FRAMES, FRAMES, 0) and result[9] == 0, f"FLAC EOF: {result}")
    pcm = [pair for block in board.blocks for pair in struct.iter_unpack("<II", block)]
    expected = [tuple((sample << 14) & 0xffffffff for sample in pair) for pair in source_frames()]
    first = next((index for index, pair in enumerate(pcm) if any(pair)), len(pcm))
    end = first + FRAMES
    check(first >= 16 and len(pcm) >= end + 480, "FLAC DMA PCM or silence truncated")
    for index, (actual, wanted) in enumerate(zip(pcm[first:end], expected)):
        check(actual == wanted, f"FLAC DMA frame {index}: {actual!r}, expected {wanted!r}")
    check(not any(any(pair) for pair in pcm[end:]), "Unexpected PCM after FLAC EOF")
    check(board.final_sector in board.sd.sectors[refill_start:], "FLAC refill omitted final sector")
    check(board.releases == board.retires == 1 and board.cal.stack.minimum
          and board.regs[CAL_GATE] & CAL_BIT and board.regs[CAL_RESET] & CAL_BIT,
          "CAL did not run and retire")
    verify_teardown(board, live)
    wait_frame(live, "PULSE.FLAC after EOF",
               lambda frame: frame.selected_library_row("PULSE", "FLAC", legacy=False))
    live.input(BACK)
    wait_frame(live, "SD Card source", lambda frame: frame.library_tile("SD CARD"))
    live.input(BACK)
    wait_frame(live, "Folders", lambda frame: frame.library_tile("FOLDERS"))
    live.input(b"\x01" + struct.pack("<i", 1))
    wait_frame(live, "Files", lambda frame: frame.library_tile("FILES"))
    live.input(SELECT)
    wait_frame(live, "Vorbis title in Files", lambda frame: frame.selected_library_row("STEREO PULSE", "FLAC", legacy=False))
    watermark = verify_stack_and_storage(board, live)
    print(f"FLAC16: {FRAMES} exact stereo DMA frames through EOF, NTV1 {result}, "
          f"{watermark}", flush=True)


def replay_wav_stop(image, mirror, thread_bounds=None):
    board = PlaybackBoard(image, mirror, thread_bounds=thread_bounds)
    board.sd.disk = wav_fixture()
    live = browse(board, "TEST", "WAV")
    read_start = len(board.sd.sectors)
    start(board, live)
    board.wait(lambda: any(board.blocks[-1]) if board.blocks else False, "first WAV PCM",
               steps=16_000, instructions=4096)
    verify_report_order(board)
    live.input(BACK)
    result = terminal_status(board, live)
    check(result[:2] == (4, RATE) and 0 < result[2] < WAV_FRAMES
          and result[3:5] == (WAV_FRAMES, 0) and result[9] == 0, f"WAV Back: {result}")
    words = [word for block in board.blocks for (word,) in struct.iter_unpack("<I", block)]
    first = next((index for index, word in enumerate(words) if word), None)
    frames = verify_pcm(words, first)
    check(any(lba >= WAV_LBA for lba in board.sd.sectors[read_start:]),
          "WAV Play did not read data sectors")
    check(board.releases == board.retires == 0, "WAV started CAL")
    verify_teardown(board, live)
    revision = wait_frame(live, "TEST.WAV after Back",
                          lambda frame: frame.selected_library_row("TEST", "WAV", legacy=False))
    live.diagnostics(False, revision, 5)
    watermark = verify_stack_and_storage(board, live)
    print(f"WAV Back: {frames}/{WAV_FRAMES} stereo DMA frames, NTV1 {result}, "
          f"{watermark}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    parser.add_argument("--case", choices=("flac", "wav-stop"))
    args = parser.parse_args()
    mirror = linked_mirror(args.elf)
    check(mirror is not None, "expected a linked CAL RX mirror")
    print(f"Replay ELF SHA-256 {sha256(args.elf.read_bytes()).hexdigest()}", flush=True)
    image = load_image(args.elf, profile=PLAYER_PROFILE)
    thread_bounds = engine_thread_bounds(args.elf)
    if args.case in (None, "flac"):
        replay_flac(image, mirror, thread_bounds)
    if args.case in (None, "wav-stop"):
        replay_wav_stop(image, mirror, thread_bounds)


if __name__ == "__main__":
    main()
