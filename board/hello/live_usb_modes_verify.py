"""Replay player navigation, switched USB descriptors and read-only SD BOT on linked Thumb code."""

import argparse
from pathlib import Path
import struct

from unicorn import UC_HOOK_BLOCK, UC_PROT_READ, UC_PROT_WRITE

from live_sd_verify import PWREN, SdBoard, wait_frame
from live_size_verify import checksum
from live_verify import (
    Controller, DCTL, DIEPCTL0, DIEPINT0, DOEPCTL0, DOEPTSIZ0, DSTS,
    ENUM_DONE, EPENA, EPDIS, FIFO0, GRSTCTL, GRXSTSP, Live,
    OUT_DATA, OUT_DONE, PAGE, RESET, STALL, check, load_image,
)
from live_wav_verify import BACK, SELECT, WavBoard
from image.nano import PLAYER_PROFILE

BULK_IN = DIEPCTL0 + 0x20
BULK_OUT = DOEPCTL0 + 0x20
AUDIO_OUT = DOEPCTL0 + 0x40


class Endpoints(Controller):
    def __init__(self, dedicated_fifos):
        super().__init__(dedicated_fifos)
        self.bulk = bytearray()
        self.frame = 0
        self.disconnects = 0

    def read(self, offset):
        if offset == GRXSTSP and len(self.rx[0]) == 3:
            status, payload, endpoint = self.rx.popleft()
            for index in range(0, len(payload), 4):
                self.rx_words.append(int.from_bytes(payload[index:index + 4], "little"))
            return status << 17 | len(payload) << 4 | endpoint
        if offset == DSTS:
            return super().read(offset) | self.frame << 8
        if offset == (BULK_IN + 0x18):
            return 64 - len(self.bulk) // 4
        return super().read(offset)

    def write(self, offset, value):
        if offset == BULK_OUT and value & EPENA and not value & EPDIS:
            check(not any(len(entry) == 3 and entry[0] == OUT_DONE and entry[2] == 1
                          for entry in self.rx),
                  "bulk OUT rearmed before the previous CBW completion was consumed")
        if offset == FIFO0 + 0x1000:
            check(self.read(BULK_IN) & EPENA, "bulk IN FIFO write without a transfer")
            self.bulk.extend(struct.pack("<I", value))
            return
        if offset == BULK_IN + 8 or offset in (BULK_OUT + 8, AUDIO_OUT + 8):
            self.registers[offset] = self.read(offset) & ~value
            return
        if offset in (BULK_IN, BULK_OUT, AUDIO_OUT) and value & EPDIS:
            value &= ~EPENA
        if offset == DCTL:
            if value & 2 and not self.read(DCTL) & 2:
                self.disconnects += 1
            if value & (1 << 9):
                self.interrupts |= 1 << 7
            if value & (1 << 10):
                self.interrupts &= ~(1 << 7)
            value &= ~((1 << 8) | (1 << 9) | (1 << 10))
        if offset == GRSTCTL and value & (1 << 5):
            if ((value >> 6) & 31) in (1, 16) or not self.dedicated_fifos:
                self.bulk.clear()
        super().write(offset, value)

    def class_out(self, endpoint, payload):
        reg = DOEPCTL0 + endpoint * 0x20
        check(self.read(reg) & EPENA and len(payload) <= self.read(reg + 0x10) & 0x7ffff,
              "OUT transfer not armed")
        self.registers[reg] &= ~EPENA
        self.rx.extend(((OUT_DATA, payload, endpoint), (OUT_DONE, b"", endpoint)))

    def in_bulk_ready(self):
        size = self.read(BULK_IN + 0x10) & 0x7ffff
        return self.read(BULK_IN) & EPENA and len(self.bulk) == (size + 3) // 4 * 4

    def take_bulk(self):
        size = self.read(BULK_IN + 0x10) & 0x7ffff
        result = bytes(self.bulk[:size])
        self.bulk.clear()
        self.registers[BULK_IN] &= ~EPENA
        self.registers[BULK_IN + 8] = 1
        return result


def rotate(live, delta):
    live.input(b"\x01" + struct.pack("<i", delta))


def dots(frame, count, selected):
    x, y = 54, 2
    for index in range(count + 1):
        for column in range(4):
            for row in range(3):
                byte = frame.pixels[(y + row) // 8 * 128 + x + index * 4 + column]
                lit = bool(byte & (1 << ((y + row) % 8)))
                if lit != (index < count and column < 3 and (row == 2 or index == selected)):
                    return False
    return True


def card(live, header, title, count, selected, subtitle=None):
    return wait_frame(
        live, f"{header} / {title} ({selected + 1}/{count})",
        lambda frame: frame.text(2, 0, header) and frame.text(25, 13, title)
        and dots(frame, count, selected)
        and (subtitle is None or frame.text(25, 24, subtitle)),
    )


def navigation(board):
    live = Live(board, audio=True)
    disconnects = board.usb.disconnects

    def home(title, selected):
        card(live, "OPENDAC", title, 4, selected)

    def choice(title, count, selected):
        wait_frame(live, f"{title} value ({selected + 1}/{count})",
                   lambda frame: frame.text(2, 0, title) and dots(frame, count, selected))

    def boot_home(frame):
        if frame.player_home() and dots(frame, 4, 0):
            print(f"Player Home checksum={checksum(frame.pixels):08x}", flush=True)
            return True
        return False

    wait_frame(live, "Home with Player selected", boot_home)
    check(not board.sd.commands, "Player Home initialized SD")
    live.input(SELECT)
    card(live, "LIBRARY", "FOLDERS", 4, 0)
    live.input(BACK)
    home("PLAYER", 0)
    rotate(live, 1)
    home("TOOLS", 1)
    live.input(SELECT)
    tools = ("SINE TONE", "NOTE TO HZ", "WAVEFORM", "NOISE", "SWEEP", "STEREO CHECK", "BENCH TEST")
    for index, title in enumerate(tools):
        card(live, "TOOLS", title, len(tools), index)
        rotate(live, 1)
    card(live, "TOOLS", tools[0], len(tools), 0)
    rotate(live, 2)
    live.input(SELECT)
    choice("WAVEFORM", 4, 0)
    rotate(live, 1)
    choice("WAVEFORM", 4, 1)
    live.input(BACK)
    card(live, "TOOLS", tools[2], len(tools), 2)
    rotate(live, 1)
    live.input(SELECT)
    choice("NOISE", 3, 0)
    rotate(live, 1)
    choice("NOISE", 3, 1)
    live.input(BACK)
    card(live, "TOOLS", tools[3], len(tools), 3)
    live.input(BACK)
    home("TOOLS", 1)
    rotate(live, 1)
    home("USB", 2)
    live.input(SELECT)
    card(live, "USB", "LIVE CONTROL", 3, 0)
    rotate(live, 1)
    card(live, "USB", "USB DAC", 3, 1)
    rotate(live, 1)
    card(live, "USB", "USB FILE", 3, 2)
    live.input(BACK)
    home("USB", 2)
    rotate(live, 1)
    home("SETTINGS", 3)
    live.input(SELECT)
    card(live, "SETTINGS", "SCREEN TIMEOUT", 3, 0)
    live.input(SELECT)
    choice("TIMEOUT", 4, 0)
    live.input(BACK)
    card(live, "SETTINGS", "SCREEN TIMEOUT", 3, 0)
    rotate(live, 1)
    card(live, "SETTINGS", "AUTO ADVANCE", 3, 1, "ON")
    live.input(SELECT)
    choice("ADVANCE", 2, 0)
    rotate(live, 1)
    choice("ADVANCE", 2, 1)
    live.input(BACK)
    card(live, "SETTINGS", "AUTO ADVANCE", 3, 1, "ON")
    live.input(SELECT)
    choice("ADVANCE", 2, 0)
    rotate(live, 1)
    live.input(SELECT)
    card(live, "SETTINGS", "AUTO ADVANCE", 3, 1, "OFF")
    rotate(live, 1)
    card(live, "SETTINGS", "VOLUME LIMIT", 3, 2, "100%")
    live.input(SELECT)
    choice("LIMIT", 4, 3)
    rotate(live, -3)
    choice("LIMIT", 4, 0)
    live.input(SELECT)
    card(live, "SETTINGS", "VOLUME LIMIT", 3, 2, "25%")
    live.input(BACK)
    home("SETTINGS", 3)
    rotate(live, 1)
    home("PLAYER", 0)
    check(not board.reset_writes and board.usb.disconnects == disconnects, "navigation reset or switched USB")


def select(board, mode):
    live = Live(board, audio=True)
    rotate(live, 2)
    live.input(SELECT)
    rotate(live, mode)
    count = board.usb.disconnects
    live.input(SELECT)
    board.wait(lambda: board.usb.disconnects > count and board.usb.setup_ready()
               and not board.usb.read(DCTL) & 2, "USB reattach", steps=8192)
    board.usb.interrupts |= RESET | ENUM_DONE
    board.wait(lambda: not board.usb.interrupts & (RESET | ENUM_DONE), "alternate bus reset")
    board.control(0, 5, 7)


def leave(board):
    usb = board.usb
    count = usb.disconnects
    target = board.ticks + 40
    board.pins = 0
    board.wait(lambda: board.ticks >= target, "hold physical Play")
    board.pins = 2
    board.wait(lambda: usb.disconnects > count, "physical Play returns to Live")
    board.enumerate()


def dac(board):
    select(board, 1)
    usb = board.usb
    check(board.descriptor(3, 2, 255, language=0x409)[2:].decode("utf-16-le") == "Echo Nano DAC",
          "DAC product string")
    header = board.descriptor(2, 0, 9)
    length = int.from_bytes(header[2:4], "little")
    usb.setup(struct.pack("<BBHHH", 0x80, 6, 0x200, 0, length))
    config = bytearray()
    while len(config) < length:
        board.wait(usb.in_ready, "UAC configuration packet")
        config.extend(usb.take_in())
    board.wait(lambda: usb.read(DOEPCTL0) & EPENA and usb.read(DOEPTSIZ0) & 127 == 0,
               "UAC configuration status OUT")
    usb.out(b"")
    board.wait(usb.setup_ready, "UAC configuration complete")
    check(len(config) == 100 and config.startswith(header), "UAC configuration length")
    check(config[-16:-7] == bytes((9, 5, 2, 9, 196, 0, 1, 0, 0)), "UAC PCM endpoint")
    board.control(0, 9, 1)
    check(board.control(0x81, 10, index=1, length=1) == b"\0", "default alt setting")
    check(not usb.read(AUDIO_OUT) & EPENA, "audio OUT armed at alt 0")
    board.control(1, 11, 1, index=1)
    board.wait(lambda: usb.read(AUDIO_OUT) & EPENA, "audio OUT configured at alt 1")
    def send_audio():
        usb.frame += 1
        usb.class_out(2, struct.pack("<hh", 2048, -2048) * 48)
        board.wait(lambda: usb.read(AUDIO_OUT) & EPENA, "isochronous packet rearm")

    send_audio()
    board.play_requested = True
    for _ in range(2):
        send_audio()
    board.wait(lambda: board.playback is not None, "codec starts after USB prefill",
               steps=10000, instructions=8192)
    board.wait(lambda: board.playback.codec.index >= board.playback.burst_edge,
               "codec unmutes for USB PCM", steps=10000, instructions=8192)
    # EPENA can rise again before OUT_DONE or the next I²S sample. Sending
    # another packet at every rearm can overrun the 256-frame queue before
    # the gain ramp even produces its first nonzero sample. Supply exactly
    # the 144-frame prefill, then let the guest service both peripherals.
    for _ in range(3):
        send_audio()
    board.wait(lambda: board.playback.first_pcm is not None
               and len(board.playback.tx_words) >= board.playback.first_pcm + 2
               and not usb.rx and not usb.rx_words,
               "stereo PCM after three USB packets", steps=128, instructions=1024)
    first = board.playback.first_pcm
    check(first is not None and board.playback.tx_words[first] >> 31 == 0
          and board.playback.tx_words[first + 1] >> 31 == 1,
          "USB PCM did not reach the I²S stereo slots")
    board.control(1, 11, index=1)
    board.wait(lambda: not usb.read(AUDIO_OUT) & EPENA, "alt 0 stops isochronous OUT")
    board.wait(lambda: board.playback.done, "codec remutes when USB stream stops",
               steps=12000, instructions=8192)
    leave(board)


def command(board, cdb, expected=0, *, status=0, incoming=True, data_length=None):
    usb = board.usb
    cbw = struct.pack("<4sIIBBB", b"USBC", 0x5A, expected, 0x80 if incoming else 0, 0, len(cdb))
    board.wait(lambda: usb.read(BULK_OUT) & EPENA, "arm BOT CBW")
    usb.class_out(1, cbw + cdb.ljust(16, b"\0"))
    result = bytearray()
    size = expected if data_length is None else data_length
    if incoming and expected:
        while len(result) < size or (len(result) == size < expected and size % 64 == 0):
            board.wait(usb.in_bulk_ready, "SCSI read data")
            payload = usb.take_bulk()
            if not payload:
                break
            result.extend(payload)
    board.wait(usb.in_bulk_ready, "BOT CSW")
    signature, tag, residue, actual_status = struct.unpack("<4sIIB", usb.take_bulk())
    check((signature, tag, residue, actual_status) == (b"USBS", 0x5A, expected - len(result), status),
          "incorrect command status, tag or residue")
    return bytes(result)


def storage(board):
    select(board, 2)
    usb = board.usb
    check(board.descriptor(2, 0, 32)[9:18] == bytes((9, 4, 0, 0, 2, 8, 6, 0x50, 0)),
          "MSC BOT interface descriptor")
    board.control(0, 9, 1)
    check(board.control(0xa1, 0xfe, length=1) == b"\0", "one MSC LUN")
    check(command(board, bytes.fromhex("120000002400"), 36)[8:16] == b"EchoLab ", "SCSI INQUIRY")
    check(command(board, bytes.fromhex("25000000000000000000"), 8)[4:] == b"\0\0\x02\0",
          "SCSI capacity reports 512-byte sectors")
    check(command(board, bytes.fromhex("28000000000000000100"), 512) == board.sd.disk[0],
          "SD sector delivered to host unmodified")
    command(board, bytes.fromhex("2a000000000000000100"), 512, status=1, incoming=False)
    check(usb.read(BULK_OUT) & STALL, "write transfer did not halt OUT")
    board.control(0x02, 1, index=1)
    sense = command(board, bytes.fromhex("030000001200"), 18)
    check(sense[2] == 7 and sense[12] == 0x27, "SCSI write-protected sense")
    board.wait(lambda: usb.read(BULK_OUT) & EPENA, "arm malformed CBW")
    usb.class_out(1, bytes(31))
    board.wait(lambda: usb.read(BULK_OUT) & STALL and usb.read(BULK_IN) & STALL,
               "invalid CBW halts both endpoints")
    board.control(0x21, 0xff)
    board.control(0x02, 1, index=1)
    board.control(0x02, 1, index=0x81)
    command(board, bytes(6))  # TEST UNIT READY after reset recovery.
    check(board.sd.sectors == [0], "only the requested read accessed SD data")
    leave(board)
    check(board.sd.regs[PWREN] == 0, "raw SD session closed on mode exit")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    image = load_image(parser.parse_args().elf, profile=PLAYER_PROFILE)
    for dedicated, scenario in ((True, navigation), (True, dac), (True, storage), (False, storage)):
        board = WavBoard(image) if scenario is dac else SdBoard(image)
        board.usb = Endpoints(dedicated)
        board.cpu.mem_map(0x03010000, PAGE, UC_PROT_READ | UC_PROT_WRITE)
        board.cpu.hook_add(UC_HOOK_BLOCK, board.guard_stack)
        board.wait(lambda: board.menu_started, "muted boot", steps=1, instructions=16_000_000)
        board.enumerate()
        scenario(board)
        print(f"{scenario.__name__} passed with {'dedicated' if dedicated else 'shared'} FIFOs")


if __name__ == "__main__":
    main()
