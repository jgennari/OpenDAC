"""Replay digital-only local playback through the linked engine and modeled SD/DAC/TX."""

import argparse
from hashlib import sha256
import struct
from pathlib import Path

from unicorn import UC_MEM_READ

from ack_verify import CODEC_DATA, CODEC_DIR, CODEC_INPUT, CODEC_MUX, PINS, SCL, SDA
from live_dma_verify import (
    BANK, CH5, CLR, CONFIG, CRU, DMAC1, DMACR, ENABLE, FIFO, I2S1, INTSR, RAW_TFR, XFER,
)
from live_engine_verify import EngineBoard, FIXTURES, SAVED_ROUTE, browse, engine_thread_bounds
from live_native_verify import IDLE_CLOCKS, CAL_CLOCKS, linked_mirror, status
from live_verify import CURRENT, PAGE, PLAYER_PROFILE, check, load_image
from live_sd_verify import FAT_LBA, ROOT_LBA, WAV_LBA
from live_wav_verify import PLAY, RATE, wav_fixture
from wake_verify import MUTE_DATA, MUTE_DIR, MUTE_INPUT, MUTE_MUX, POWER_MUX


# Larger than the PCM reserve and not a multiple of a DMA block.
WAV_FRAMES = 9_617


def short_wave_fixture():
    disk = wav_fixture()
    size = 44 + 4 * WAV_FRAMES
    sectors = (size + 511) // 512
    root = bytearray(disk[ROOT_LBA])
    audio = bytearray(disk[WAV_LBA])
    fat = bytearray(disk[FAT_LBA])
    struct.pack_into("<I", root, 28, size)
    struct.pack_into("<I", audio, 4, size - 8)
    struct.pack_into("<I", audio, 40, size - 44)
    struct.pack_into("<I", fat, (sectors + 2) * 4, 0x0fffffff)
    disk.update({ROOT_LBA: bytes(root), WAV_LBA: bytes(audio), FAT_LBA: bytes(fat)})
    return disk


class Codec:
    """GPIO I²C slave for the register writes and single-byte reads used by native output."""

    def __init__(self):
        self.registers = {
            0x010000: 0x43, 0x010001: 0x13, 0x010002: 0x10,
            0x020000: 0xfe, 0x090003: 0xa8, 0x01000d: 3, 0x010006: 6,
            0x0f0010: 255, 0x0f0011: 0xf8, 0x0b0000: 0x1e, 0x080000: 0x30,
            0x090001: 0x78, 0x090002: 0x78, 0x0f0000: 0x10,
        }
        self.selected = 0
        self.active = False
        self.packet = bytearray()
        self.phase = 0
        self.byte = 0
        self.peer_low = 0

    def edge(self, old, new):
        if old & PINS == 0 and new & PINS == SDA:
            self.active = True
            self.packet.clear()
            self.phase = self.byte = self.peer_low = 0
        elif self.active and old & PINS == SDA and new & PINS == 0:
            if self.packet and self.packet[0] == 0x66:
                check(len(self.packet) in (5, 6) and self.packet[4] == 1,
                      f"unexpected DAC write {self.packet.hex()}")
                self.selected = int.from_bytes(self.packet[1:4], "big")
                if len(self.packet) == 6:
                    self.registers[self.selected] = self.packet[5]
            self.active = False
            self.peer_low = 0
        elif self.active and old & SCL and not new & SCL:
            self.peer_low = 0
            phase = self.phase
            self.phase += 1
            if self.packet and self.packet[0] == 0x67:
                if phase == 8:
                    self.peer_low = SDA
                elif 9 <= phase < 17:
                    data = self.registers.get(self.selected, 0)
                    self.peer_low = 0 if data & (1 << (16 - phase)) else SDA
            elif phase % 9 == 8:
                self.peer_low = SDA
            else:
                self.byte = (self.byte << 1) | int(not new & SDA)
                if phase % 9 == 7:
                    self.packet.append(self.byte)
                    self.byte = 0


class PlaybackBoard(EngineBoard):
    def __init__(self, image, mirror, *, thread_bounds=None):
        super().__init__(image, FIXTURES / "stereo-44k1-24.flac", "playback", mirror,
                         thread_bounds=thread_bounds)
        self.sd.disk = short_wave_fixture()
        self.regs.update(SAVED_ROUTE)
        self.codec = Codec()
        self.gpio = dict.fromkeys((
            CODEC_DATA, CODEC_DIR, CODEC_INPUT, CODEC_MUX, MUTE_DATA, MUTE_DIR,
            MUTE_INPUT, MUTE_MUX, POWER_MUX, 0x500100bc, 0x50010000,
        ), 0)
        self.regs[DMACR] = 0x001f0000
        self.fifo = self.underrun = self.phase_ticks = self.remaining = 0
        self.blocks = []
        self.cycle = None

    def advance(self):
        if self.regs.get(XFER):
            self.phase_ticks += RATE * 2 * 128
            if self.phase_ticks >= 48_000_000:
                self.phase_ticks -= 48_000_000
                if self.fifo:
                    self.fifo -= 1
                else:
                    self.underrun = 2
        if self.regs.get(ENABLE) and self.regs[DMACR] & 0x100 and self.fifo <= 16:
            count = min(8, self.remaining)
            self.fifo += count
            self.remaining -= count
            if not self.remaining:
                self.regs[ENABLE] = 0
                self.regs[RAW_TFR] = CH5

    def peripheral_write(self, address, value):
        if address == ENABLE and value & CH5:
            check(self.regs[CONFIG] == 1 and self.regs[BANK + 0x10] == 0
                  and self.regs[BANK + 0x1c] == 960, "invalid player DMA block")
            source = self.regs[BANK]
            check(source in (0x03010000, 0x03010f00), f"unexpected DMA source {source:#x}")
            self.blocks.append(bytes(self.cpu.mem_read(source, 3840)))
            self.remaining = 960
            self.regs[ENABLE] = CH5
            return
        if address == XFER and value:
            self.phase_ticks = 0
        # Only the arm operation differs from the isolated direct DMA model.
        if address == XFER:
            check(not value or (value == 1 and self.fifo >= 8), "unprimed TX start")
            self.regs[XFER] = value
        elif address == CLR:
            check(value == 1 and not self.regs.get(XFER), "TX clear before stop")
            self.fifo = 0
        elif address in (CRU + 0x20, CRU + 0x84):
            mask = value >> 16
            self.regs[address] = (self.regs[address] & ~mask) | (value & mask)
        elif address == ENABLE:
            check(value == CH5 << 8, "nonlocal DMA channel write")
            self.regs[ENABLE] = self.remaining = 0
        elif DMAC1 + 0x310 <= address <= DMAC1 + 0x330:
            check(value == CH5 << 8, "nonlocal DMA mask")
        elif DMAC1 + 0x338 <= address <= DMAC1 + 0x358:
            check(value == CH5, "nonlocal DMA acknowledgement")
            self.regs[address - 0x78] = 0
        elif address == I2S1 + 20:
            if value & 4:
                self.underrun = 0
        elif address in (CRU + 0x54, DMACR, CONFIG, I2S1, I2S1 + 8,
                         *(BANK + offset for offset in (0, 8, 0x10, 0x18, 0x1C, 0x40, 0x44))):
            self.regs[address] = value
        else:
            raise ValueError(f"unexpected DMA or I²S write {address:#x} = {value:#x}")

    def access(self, cpu, kind, address, size, value, user):
        if not self.native:
            return super().access(cpu, kind, address, size, value, user)
        reading = kind == UC_MEM_READ
        if address == CURRENT and reading and self.phase != "Play":
            if self.cycle is None:
                self.cycle = self.ticks * 19200
            self.cycle += 128
            self.ticks += 1
            self.advance()
            value = -self.cycle & 0xffffff
        elif address in self.gpio:
            if not reading:
                old = self.gpio[address]
                if address == CODEC_DIR:
                    self.codec.edge(old, value)
                if address == MUTE_MUX:
                    mask = value >> 16
                    value = (old & ~mask) | (value & mask)
                self.gpio[address] = value
                return
            value = self.gpio[address]
            if address == CODEC_INPUT:
                value = (self.pins & ~PINS) | (~(self.gpio[CODEC_DIR] | self.codec.peer_low) & PINS)
                value |= self.gpio[CODEC_DATA] & self.gpio[CODEC_DIR] & 4
            elif address == MUTE_INPUT:
                value = self.gpio[MUTE_DATA] & self.gpio[MUTE_DIR]
        elif DMAC1 <= address < DMAC1 + PAGE or FIFO <= address <= XFER + 4:
            if not reading:
                self.peripheral_write(address, value)
                return
            value = self.regs.get(address, 0)
            if address == FIFO:
                value = self.fifo
            elif address == INTSR:
                value = self.underrun
            elif address == BANK + 0x40:
                value |= 1 << 9
        else:
            return super().access(cpu, kind, address, size, value, user)
        cpu.mem_write(address, struct.pack("<I", value))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    args = parser.parse_args()
    print(f"Replay ELF SHA-256 {sha256(args.elf.read_bytes()).hexdigest()}", flush=True)
    mirror = linked_mirror(args.elf)
    check(mirror is not None, "expected a linked CAL RX mirror")
    board = PlaybackBoard(load_image(args.elf, profile=PLAYER_PROFILE), mirror,
                          thread_bounds=engine_thread_bounds(args.elf))
    live = browse(board, "TEST", "WAV")
    board.phase = "Play"
    live.input(PLAY)
    board.wait(lambda: board.phase != "Play", "native preflight", steps=2048, instructions=4096)
    board.wait(lambda: any(board.blocks[-1]) if board.blocks else False, "first WAV PCM",
               steps=16_000, instructions=4096)
    print("WAV reached DMA", flush=True)
    board.wait(lambda: not board.regs.get(XFER) and board.codec.registers[0x020000] == 0xfe,
               "WAV codec and TX retirement", steps=8_192, instructions=16_384)
    for _ in range(32):
        result = status(live)
        if result[0] in (4, 5, 6):
            break
    check(result[:5] == (4, RATE, WAV_FRAMES, WAV_FRAMES, 0), f"WAV EOF: {result}")
    check(not board.releases and not board.retires, "WAV started CAL")
    check(tuple(board.regs[address] for address in CAL_CLOCKS) == IDLE_CLOCKS, "APLL not restored")
    check(board.codec.registers[0x020000] == 0xfe and board.codec.registers[0x090003] == 0xab,
          "DAC did not power down muted")
    pcm = [pair for block in board.blocks for pair in struct.iter_unpack("<II", block)]
    start = next((i for i, pair in enumerate(pcm) if any(pair)), len(pcm))
    end = next((i for i in range(len(pcm) - 1, start - 1, -1) if any(pcm[i])), start - 1)
    # Digital-only qualification deliberately bypasses the listening volume.
    expected = [tuple((sample << 14) & 0xffffffff for sample in
                      ((2048, -1024) if frame % 240 < 120 else (-2048, 1024)))
                for frame in range(WAV_FRAMES)]
    check(pcm[start:end + 1] == expected, "WAV DMA PCM differs from the exact unity-gain fixture")
    check(len(pcm) - end - 1 >= 480, "missing silent tail")
    watermark = board.verify_stack(live)
    print(f"WAV Play-through-EOF passed, {WAV_FRAMES} stereo frames, NTV1 {result}, {watermark}")


if __name__ == "__main__":
    main()
