"""Replay Music Play and early Back in a linked Thumb menu.

Usage: python -B board/hello/live_wav_verify.py path/to/unified-menu.elf
Requires pyelftools and Unicorn. SD, DAC, GPIO, I²S and USB are modeled in memory.
"""

import argparse
from bisect import bisect_left
from io import BytesIO
from pathlib import Path
import struct
import wave

from elftools.common.exceptions import ELFError
from unicorn import UC_HOOK_BLOCK, UC_MEM_READ

import live_amp_verify as amp
from live_rx_verify import AUDIO_MMIO, DAC_ID
from live_sd_verify import (
    FAT_LBA, MASKED_REGS, ROOT_LBA, WAV_LBA, SdBoard, fixture, open_sd_folders, wait_frame,
    wait_player_home,
)
from live_tools_verify import ToolRegisters
from live_verify import (
    CNAK, DOEPCTL0, DOEPTSIZ0, EPENA, FLAC_PROFILES, Live, PAGE, PLAYER_PROFILE, TOP, load_image,
)
from tx_verify import FIFO, I2S, TXDR
from wake_verify import CODEC_MUX, UC_ARM_REG_PC, check

RATE = 48_000
WAV_FRAMES = RATE
SECTOR_BYTES = 512
SELECT, BACK, PLAY = b"\x02", b"\x03", b"\x04"


def wav_fixture():
    """Extend the browsing fixture with one second of distinct stereo PCM16."""
    # Opposite polarity and different amplitudes make swapped or mirrored slots
    # visible. Each 240-frame cycle has zero mean on both channels.
    cycle = (struct.pack("<hh", 2048, -1024) * 120
             + struct.pack("<hh", -2048, 1024) * 120)
    output = BytesIO()
    with wave.open(output, "wb") as wav:
        wav.setparams((2, 2, RATE, 0, "NONE", "not compressed"))
        wav.writeframes(cycle * (WAV_FRAMES // 240))
    audio = output.getvalue()

    disk = fixture()
    root = bytearray(disk[ROOT_LBA])
    struct.pack_into("<I", root, 28, len(audio))
    disk[ROOT_LBA] = bytes(root)

    count = (len(audio) + SECTOR_BYTES - 1) // SECTOR_BYTES
    fat = bytearray(disk[FAT_LBA][:12])  # Reserved entries and end of root chain.
    fat.extend(struct.pack(f"<{count}I", *range(4, count + 3), 0x0FFFFFFF))
    for base, data in ((FAT_LBA, bytes(fat)), (WAV_LBA, audio)):
        for offset in range(0, len(data), SECTOR_BYTES):
            sector = data[offset:offset + SECTOR_BYTES]
            disk[base + offset // SECTOR_BYTES] = sector.ljust(SECTOR_BYTES, b"\0")
    return disk


class WavRegisters(ToolRegisters):
    def __init__(self, startup, shutdown_case=False):
        tone = amp.TONE
        try:
            amp.TONE = True  # Use the existing unmute and remute transcript.
            super().__init__(startup, shutdown_case, bench=True)
        finally:
            amp.TONE = tone
        self.first_pcm = None

    def access(self, cpu, kind, address, size, value, user):
        if (kind == UC_MEM_READ and address == FIFO and self.active
                and self.codec.index == self.burst_edge and self.last_active_poll is not None):
            # SD polling can also refill I²S. The tool's fixed delay between
            # source polls does not apply while Music is feeding the FIFO.
            now = self.previous_nops + bisect_left(
                self.block_nops, cpu.reg_read(UC_ARM_REG_PC) - self.block_address)
            self.last_poll_in_burst = False
            if now == self.last_active_poll:
                self.last_active_poll -= 1  # A poll can execute without a delay-body NOP.
        super().access(cpu, kind, address, size, value, user)

    def write_tx(self, address, value):
        super().write_tx(address, value)
        if address == TXDR and value and self.first_pcm is None:
            self.first_pcm = len(self.tx_words) - 1


class WavBoard(SdBoard):
    def __init__(self, image):
        super().__init__(image)
        self.sd.disk = wav_fixture()
        self.playback = None
        self.play_requested = False
        self.shutdown_case = False
        self.cpu.hook_add(UC_HOOK_BLOCK, self.guard_stack)
        for address in MASKED_REGS:
            # The SD controller and audio guards share some CRU and mux words.
            startup = self.rx.tx.get(address, self.rx.values.get(address, 0))
            self.sd.regs[address] |= startup & ~MASKED_REGS[address]

    def wait(self, condition, description, *, steps=2000, instructions=1024):
        def ready():
            if self.playback is not None:
                if not self.playback.done:
                    self.playback.end_slice(self.entry & ~1)
                elif self.rx_hook is not None:
                    self.playback.finish()
                    # Deleting a block hook invalidates translations. Wait
                    # until Unicorn has completed the final GPIO read.
                    self.cpu.hook_del(self.rx_hook)
                    self.rx_hook = None
            return condition()

        super().wait(ready, description, steps=steps, instructions=instructions)

    def access(self, cpu, kind, address, size, value, user):
        if self.play_requested and address == CODEC_MUX and kind == UC_MEM_READ:
            self.play_requested = False
            self.playback = WavRegisters(self.rx, self.shutdown_case)
            for shared in MASKED_REGS.keys() & AUDIO_MMIO:
                for state in (self.playback.values, self.playback.initial,
                              self.playback.tx, self.playback.original):
                    if shared in state:
                        state[shared] = self.sd.regs[shared]
            self.attach_rx(self.playback)

        model = self.playback
        sd_write = kind != UC_MEM_READ and (value >> 16) & MASKED_REGS.get(address, 0)
        if (model is not None and not model.done and not sd_write
                and (address in AUDIO_MMIO or I2S <= address < I2S + PAGE)):
            model.access(cpu, kind, address, size, value, user)
            return
        super().access(cpu, kind, address, size, value, user)


def verify_pcm(words, first):
    """Check a stereo burst truncated before the one-second source ends."""
    check(first is not None and 0 <= first < len(words) and words[first]
          and len(words) % 2 == 0, "missing or unaligned stereo PCM")
    start = first & ~1
    last = next(index for index in reversed(range(start, len(words))) if words[index])
    end = (last & ~1) + 2
    frames = (end - start) // 2
    check(0 < frames < WAV_FRAMES, f"expected early Stop, captured {frames} PCM frames")
    # Use slot signs so the check tolerates the volume ramp and Stop fade.
    stereo = [(left >> 31, right >> 31)
              for left, right in zip(words[start:end:2], words[start + 1:end:2])
              if left and right]
    check(stereo and stereo[0] == (0, 1) and all(left != right for left, right in stereo),
          "WAV did not produce distinct left/right PCM in fixture order")
    return frames


def verify_report_order(board):
    usb = board.usb

    def out_armed(length):
        return usb.read(DOEPCTL0) & EPENA and usb.read(DOEPTSIZ0) & 0x7F == length

    for status_in, delay_ticks in ((True, 2), (False, 8)):
        if status_in:
            usb.setup(struct.pack("<BBHHH", 0x21, 10, 0, 0, 0))  # SET_IDLE
        else:
            usb.setup(struct.pack("<BBHHH", 0xA1, 1, 0x0300, 0, 64))  # GET_REPORT
        board.wait(usb.in_ready, "preceding transfer IN packet")
        usb.take_in()
        if not status_in:
            board.wait(lambda: out_armed(0), "preceding GET_REPORT status OUT arm")
            usb.out(b"")

        # The host proceeds once the status handshake is on the wire. The
        # previous completion and the new SETUP can both await CPU service.
        usb.queue_setup(struct.pack("<BBHHH", 0x21, 9, 0x0300, 0, 64))
        setup_done = usb.rx.pop()
        usb.trace.clear()
        board.wait(lambda: not usb.rx and not usb.rx_words, "pipelined SETUP data")
        deadline = board.ticks + delay_ticks
        board.wait(lambda: board.ticks >= deadline, "delayed SETUP completion")
        check(not any(int(offset, 16) == DOEPCTL0 and int(value, 16) & CNAK
                      for offset, value in usb.trace),
              f"stale status {'IN' if status_in else 'OUT'} reopened EP0 before SETUP done")
        usb.rx.append(setup_done)
        board.wait(lambda: out_armed(64), "pipelined SET_REPORT data arm")

        sequence = bytes((delay_ticks, 0x52))
        usb.out((b"\x01\x01" + sequence).ljust(64, b"\0"))
        out_done = usb.rx.pop()
        board.wait(lambda: not usb.rx and not usb.rx_words, "SET_REPORT data with delayed completion")
        deadline = board.ticks + delay_ticks
        board.wait(lambda: board.ticks >= deadline, "delayed SET_REPORT completion")
        check(not usb.in_ready(), "SET_REPORT status IN before OUT completion")
        usb.rx.append(out_done)
        board.wait(usb.in_ready, "pipelined SET_REPORT status IN")
        check(usb.take_in() == b"", "SET_REPORT expected a status ZLP")
        board.wait(usb.setup_ready, "SET_REPORT ready for GET_REPORT")
        reply = board.control(0xA1, 1, 0x0300, length=64)
        check(reply[:4] == b"\x01\x81" + sequence, "pipelined SET_REPORT reply sequence")


def verify(image, *, grouped=False, fault=False):
    board = WavBoard(image)
    if fault:
        board.shutdown_case = "timeout"
    board.wait(lambda: board.menu_started, "muted boot", steps=1, instructions=16_000_000)
    board.enumerate()
    board.wait(lambda: board.panel.acks_read == 1, "OLED startup")
    live = Live(board, dac_id=DAC_ID, audio=True)
    wait_player_home(live, grouped=grouped)
    check(not board.sd.commands and not board.sd.clock_updates,
          "SD initialized before opening the library")

    open_sd_folders(live)

    def track_row(frame):
        return frame.library("TEST") and frame.text(2, 25, "WAV")

    wait_frame(live, "TEST.WAV in Folders", track_row)
    check(0 in board.sd.sectors and ROOT_LBA in board.sd.sectors,
          "missing FAT32 boot or root directory read")
    before_play = len(board.sd.sectors)
    board.play_requested = True
    live.input(PLAY)
    board.wait(lambda: board.playback is not None
               and (board.playback.first_pcm is not None or board.playback.done),
               "first nonzero WAV PCM", steps=12000, instructions=8192)
    model = board.playback
    check(not model.done and model.active, "playback ended before Back could stop it")
    verify_report_order(board)
    live.input(BACK)
    board.wait(lambda: model.done, "codec and TX teardown after Back",
               steps=50000, instructions=8192)

    if fault:
        live.audio = False
        live.status(False)
        report = live.exchange(18, 0x92)
        check(report[:4] == b"PCM1" and any(report[24:28]) and report[36] == 1,
              f"missing codec fault or recovery record: {report.hex()}")
        for _ in range(2):
            live.input(PLAY)
            # Allow enough time for the rejected request to reach Slot::poll.
            for _ in range(8):
                live.status(False)
            check(live.exchange(18, 0x92)[:47] == report[:47],
                  "Play during lockout overwrote the original PCM1 fault")
        print("WAV: codec lockout retained the original fault after two Play requests")
        return

    frames = verify_pcm(model.tx_words, model.first_pcm)
    reads = board.sd.sectors[before_play:]
    check(any(lba >= WAV_LBA for lba in reads), "Play did not read WAV data sectors")
    check(not board.sd.fifo and not board.sd.raw, "incomplete SD transfer after Back")
    revision = wait_frame(live, "TEST.WAV in Folders after Back", track_row)
    live.diagnostics(False, revision, 5)
    check(not board.reset_writes, "unexpected Loader or reset request")
    watermark = len(board.cpu.mem_read(TOP - PAGE, PAGE).lstrip(b"\xa5"))
    used = max(TOP - board.lowest_sp, watermark)
    check(0 < used < PAGE, f"stack exhausted or watermark missing: {used}/{PAGE}")
    print(f"WAV: Library → Folders → Play → Back, {frames}/{WAV_FRAMES} PCM frames, "
          f"{len(reads)} CMD17 reads after Play, stack={used}/{PAGE} bytes", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path, help="linked unified Thumb menu ELF")
    parser.add_argument("--profile", choices=("menu64", *FLAC_PROFILES), default="menu64")
    args = parser.parse_args()
    try:
        image = load_image(args.elf, profile=args.profile)
        verify(image, grouped=args.profile == PLAYER_PROFILE)
        if args.profile == PLAYER_PROFILE:
            verify(image, grouped=True, fault=True)
    except (ELFError, OSError, ValueError) as error:
        raise SystemExit(f"verification failed: {error}") from error


if __name__ == "__main__":
    main()
