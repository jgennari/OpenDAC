"""Replay read-only Music browsing in the linked 64 KiB Thumb menu offline.

Usage: python -B board/hello/live_sd_verify.py path/to/menu
Use the same pyelftools and Unicorn environment as live_verify.py.
"""

import argparse
from collections import deque
from io import BytesIO
from pathlib import Path
import struct
import sys
import wave

from elftools.common.exceptions import ELFError
from unicorn import UC_HOOK_BLOCK, UC_HOOK_MEM_UNMAPPED, UC_MEM_READ
from unicorn.arm_const import UC_ARM_REG_PRIMASK, UC_ARM_REG_SP

from live_rx_verify import DAC_ID, RxBoard, StreamingRxRegisters
from live_size_verify import map_scratch
from live_verify import DIR, INPUT, Live, PAGE, TOP, load_image
from rx_cases import cases
from wake_verify import check

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scripts"))
from phase5_verify import Frame, LIBRARY_CURSOR, LIBRARY_ICONS

SD = 0x60020000
CRU = 0x40180000
GRF = 0x50010000
GPIO = 0x40160000
DETECT = 1 << 11
GPIO_CONFIG = {GPIO + offset for offset in (0x30, 0x34, 0x38, 0x3C, 0x48)}
GPIO_RAW, GPIO_EOI = GPIO + 0x44, GPIO + 0x4C
CLOCK_SELECT, CARD_GATE, BUS_GATE, GPIO_GATE, RESET = (
    CRU + offset for offset in (0x30, 0x84, 0x98, 0xA4, 0xC4)
)
MASKED_REGS = {
    CLOCK_SELECT: 0x009F, CARD_GATE: 1 << 8, BUS_GATE: 1 << 11,
    GPIO_GATE: 1 << 4, RESET: 1 << 1, GRF + 4: 0x00C0,
    GRF + 0x20: 0xFC00, GRF + 0x24: 0x003F,
}
REPORT_REGS = (INPUT, DIR, GRF + 4, GRF + 0x20, GRF + 0x24,
               CLOCK_SELECT, CARD_GATE, BUS_GATE, RESET)

CTRL, PWREN, CLKDIV, CLKENA, TMOUT, CTYPE, BLKSIZ, BYTCNT, INTMASK, CMDARG, CMD, RESP0 = (
    SD + offset for offset in (0, 4, 8, 0x10, 0x14, 0x18, 0x1C, 0x20, 0x24, 0x28, 0x2C, 0x30)
)
RAW, STATUS, FIFOTH, FIFO = (SD + offset for offset in (0x44, 0x48, 0x4C, 0x200))
CMD_DONE, DTO, RX_REQUEST = 1 << 2, 1 << 3, 1 << 5
CLOCK_UPDATE = 0x80202000
RCA = 0xABCD0000
# CMD word, argument, response words, in card initialization order.
IDENTIFY = (
    (0xA0008100, 0, ()),
    (0xA0002148, 0x1AA, (0x1AA,)),
    (0xA0002177, 0, (1 << 5,)),
    (0xA0002069, 0x40FF8000, (0xC0FF8000,)),
    (0xA00021C2, 0, (1, 2, 3, 4)),
    (0xA0002143, 0, (RCA,)),
    (0xA00021C9, RCA, (0, 0x23450000, 0x5B590001, 0x400E0000)),
    (0xA0002147, RCA, (0x900,)),
    (0xA000214D, RCA, (0x900,)),
)
READ_SINGLE = 0xA0002351
FAT_LBA, FAT_SECTORS = 32, 512
ROOT_LBA = FAT_LBA + FAT_SECTORS
WAV_LBA = ROOT_LBA + 1


def fixture():
    """A sparse FAT32 superfloppy with one one-cluster PCM file."""
    output = BytesIO()
    with wave.open(output, "wb") as wav:
        wav.setparams((2, 2, 48_000, 0, "NONE", "not compressed"))
        wav.writeframes(struct.pack("<hh", 32, -32) * 100)
    audio = output.getvalue()
    fields = b"INFO" + b"".join(
        name + struct.pack("<I", len(value)) + value + bytes(len(value) % 2)
        for name, value in [(b"IART", b"EchoLab"), (b"IPRD", b"Scope"), (b"INAM", b"Stereo")]
    )
    audio += b"LIST" + struct.pack("<I", len(fields)) + fields
    check(len(audio) <= 512, "INFO escaped one-cluster fixture")
    audio = b"RIFF" + struct.pack("<I", len(audio) - 8) + audio[8:]

    boot = bytearray(512)
    boot[:11] = b"\xeb\x58\x90ECHOLAB "
    struct.pack_into("<HBHB", boot, 11, 512, 1, FAT_LBA, 1)
    boot[21] = 0xF8
    struct.pack_into("<IIHHI", boot, 32, ROOT_LBA + 65_525, FAT_SECTORS, 0, 0, 2)
    struct.pack_into("<HH", boot, 48, 0xFFFF, 0xFFFF)  # no FSInfo or backup
    boot[66] = 0x29
    boot[71:90] = b"ECHOLAB SD FAT32   "
    boot[510:512] = b"\x55\xaa"

    fat = struct.pack("<4I", 0x0FFFFFF8, 0x0FFFFFFF, 0x0FFFFFFF, 0x0FFFFFFF)
    root = bytearray(512)
    root[:12] = b"TEST    WAV\x20"
    struct.pack_into("<HI", root, 26, 3, len(audio))
    return {0: bytes(boot), FAT_LBA: fat.ljust(512, b"\0"),
            ROOT_LBA: bytes(root), WAV_LBA: audio.ljust(512, b"\0")}


class SdRegisters:
    def __init__(self):
        self.disk = fixture()
        self.regs = dict.fromkeys([*MASKED_REGS, *GPIO_CONFIG], 0)
        self.regs.update({CARD_GATE: 1 << 8, BUS_GATE: 1 << 11, RESET: 1 << 1})
        self.commands = []
        self.sectors = []
        self.clock_updates = []
        self.response = (0,) * 4
        self.raw = 0
        self.fifo = deque()

    def card_clock_hz(self):
        selector = self.regs[CLOCK_SELECT] & MASKED_REGS[CLOCK_SELECT]
        check(selector in (0x80, 0x82), "expected SDMMC0 to use the crystal at /1 or /3")
        divider = self.clock_updates[-1][1]
        return 24_000_000 // ((selector & 0x1F) + 1) // max(1, 2 * divider)

    def command(self, value):
        regs = self.regs
        check(not self.fifo and not self.raw, "new SD command with pending FIFO or interrupts")
        if value == CLOCK_UPDATE:
            self.clock_updates.append((regs.get(CLKENA, 0), regs.get(CLKDIV, 0)))
            return
        check(regs.get(PWREN) == 1 and self.clock_updates and self.clock_updates[-1][0] == 1,
              "card command with power or clock off")
        argument = regs[CMDARG]
        index = len(self.commands)
        if index < len(IDENTIFY):
            word, arg, response = IDENTIFY[index]
            check((value, argument) == (word, arg) and self.card_clock_hz() == 400_000,
                  f"unexpected SD identification command {value:#x}/{argument:#x} at step {index}")
            self.response = (*response, *(0,) * (4 - len(response)))
        else:
            check(value == READ_SINGLE, f"unexpected SD command {value:#x}; only CMD17 is allowed")
            live_player_clock = (regs[CLOCK_SELECT] & MASKED_REGS[CLOCK_SELECT]) == 0x80
            if index == len(IDENTIFY):
                div = 30 if live_player_clock else 10
                check(self.clock_updates == [(0, 0), (0, div), (1, div), (0, div), (0, 1), (1, 1)],
                      f"unexpected SD clock update sequence {self.clock_updates}")
            expected_hz = 12_000_000 if live_player_clock else 4_000_000
            check(self.card_clock_hz() == expected_hz and regs.get(BLKSIZ) == regs.get(BYTCNT) == 512,
                  "CMD17 requires transfer clock and exactly one sector")
            check(argument in self.disk, f"CMD17 outside the fixture at LBA {argument}")
            self.sectors.append(argument)
            self.fifo.extend(struct.unpack("<128I", self.disk[argument]))
            self.response = (0x900, 0, 0, 0)
            # DTO may already be set while the firmware is draining the FIFO.
            self.raw |= DTO | RX_REQUEST
        self.commands.append(value & 63)
        self.raw |= CMD_DONE

    def read(self, address):
        if SD <= address < SD + PAGE:
            self.check_clock()
        if address in (GPIO_RAW, CMD, CTRL):
            return 0  # card present, START accepted and reset self-cleared
        if address == RAW:
            return self.raw
        if address == STATUS:
            return len(self.fifo) << 17 if self.fifo else 1 << 2
        if address == FIFO:
            check(self.fifo, "SD FIFO read while empty")
            return self.fifo.popleft()
        if RESP0 <= address < RESP0 + 16:
            return self.response[(address - RESP0) // 4]
        check(address in self.regs, f"unexpected SD-related read at {address:#x}")
        return self.regs[address]

    def check_clock(self):
        check(not (self.regs[BUS_GATE] | self.regs[RESET]),
              "SDMMC0 accessed while bus clock gated or reset asserted")

    def write(self, address, value):
        if SD <= address < SD + PAGE:
            self.check_clock()
        if address in MASKED_REGS:
            mask = value >> 16
            check(mask and not mask & ~MASKED_REGS[address],
                  f"unexpected SD clock/mux write mask {mask:#x} at {address:#x}")
            self.regs[address] = (self.regs[address] & ~mask) | (value & mask)
        elif address in GPIO_CONFIG:
            check(not (self.regs[address] ^ value) & ~DETECT, "unrelated GPIO0 configuration changed")
            self.regs[address] = value
        elif address == GPIO_EOI:
            check(value == DETECT, "unexpected GPIO0 edge acknowledgement")
        elif address == CMD:
            self.command(value)
        elif address == RAW:
            self.raw &= ~value  # write-one-to-clear
        elif address == CTRL:
            check(value == 7, f"unexpected SD CTRL {value:#x}; only reset is allowed")
        elif address in (PWREN, CLKDIV, CLKENA, TMOUT, CTYPE, BLKSIZ, BYTCNT, INTMASK, CMDARG, FIFOTH):
            if address in (CTYPE, INTMASK):
                check(value == 0, "SDMMC0 must use one-bit bus and masked IRQ delivery")
            self.regs[address] = value
        else:
            raise ValueError(f"unexpected SD-related write {value:#x} at {address:#x}")


class SdBoard(RxBoard):
    def __init__(self, image):
        status, transactions, _, fault = next(case[1:] for case in cases() if case[0] == "no flags")
        super().__init__(image, False, StreamingRxRegisters(status, transactions, fault))
        self.sd = SdRegisters()
        self.sd_accesses = 0
        self.lowest_sp = TOP
        self.cpu.mem_map(SD, PAGE)
        map_scratch(self)
        self.cpu.hook_add(UC_HOOK_MEM_UNMAPPED, self.report_unmapped)

    def guard_stack(self, cpu, _address, _size, _user):
        sp = cpu.reg_read(UC_ARM_REG_SP)
        self.lowest_sp = min(self.lowest_sp, sp)
        check(TOP - PAGE <= sp <= TOP, f"SP {sp:#x} outside the {PAGE}-byte stack")

    def report_unmapped(self, cpu, _kind, address, _size, _value, _user):
        self.guard_stack(cpu, 0, 0, None)
        raise ValueError(f"unmapped access at {address:#x}")

    def access(self, cpu, kind, address, size, value, user):
        if self.menu_started:
            read = kind == UC_MEM_READ
            controller_access = SD <= address < SD + PAGE
            sd_masked_access = address in MASKED_REGS and (
                read or (value >> 16) & MASKED_REGS[address]
            )
            if (sd_masked_access or address in GPIO_CONFIG or
                    address in (GPIO_RAW, GPIO_EOI) or controller_access):
                check(size == 4 and address % 4 == 0 and cpu.reg_read(UC_ARM_REG_PRIMASK) == 1,
                      f"invalid SD-related MMIO at {address:#x}")
                self.sd_accesses += int(controller_access)
                if read:
                    cpu.mem_write(address, struct.pack("<I", self.sd.read(address)))
                else:
                    self.sd.write(address, value)
                return
            if address == DIR and not read and (value ^ self.values[DIR]) & DETECT:
                # Preserve the shared GPIO0 direction shadow used by the OLED model.
                if (value ^ self.values[DIR]) == DETECT:
                    self.values[DIR] = value
                    return
            if address == INPUT and read:
                super().access(cpu, kind, address, size, value, user)
                level, = struct.unpack("<I", cpu.mem_read(address, 4))
                cpu.mem_write(address, struct.pack("<I", level & ~DETECT))
                return
        super().access(cpu, kind, address, size, value, user)


def wait_frame(live, description, predicate):
    last = None
    for _ in range(24):
        revision = live.status(False)
        if revision == last:
            continue
        pixels = bytearray()
        for index in range(16):
            page = live.exchange(3, 0x83, bytes((index,)))
            page_revision, page_index = struct.unpack_from("<IB", page)
            check(page_index == index and not any(page[37:]), "malformed mirror page")
            if page_revision != revision:
                break
            pixels.extend(page[5:37])
        else:
            if live.status(False) == revision:
                if predicate(Frame(revision, 2, bytes(pixels))):
                    return revision
                last = revision
    raise ValueError(f"{description} did not appear in the Live mirror (last revision {last})")


def library_rows(frame, labels, *, selected=0, folders=0):
    """Match a complete standalone page, including the cursor and blank rows."""
    for row in range(4):
        pixels = frame.pixels[row * 128:(row + 1) * 128]
        if row >= len(labels):
            if any(pixels):
                return False
            continue
        cursor = LIBRARY_CURSOR + b"\0" if row == selected else bytes(6)
        icon = LIBRARY_ICONS["GROUP" if row < folders else "FILE"]
        if pixels[:15] != cursor + icon + bytes(2):
            return False
        label = labels[row]
        end = 15 + sum(4 if char == " " else 6 for char in label)
        if (not frame.text(15, row * 8, label) or any(pixels[end:])
                or any(pixel & 0x80 for pixel in pixels[15:end])):
            return False
    return True


def wait_player_home(live, *, grouped):
    if grouped:
        return wait_frame(live, "Home with Player selected", Frame.player_home)
    return wait_frame(live, "Home with Music selected", Frame.legacy_home)


def open_sd_folders(live):
    live.input(b"\x02")
    wait_frame(live, "Folders category", lambda frame: frame.library_tile("FOLDERS"))
    live.input(b"\x02")
    wait_frame(live, "SD Card source", lambda frame: frame.library_tile("SD CARD"))
    live.input(b"\x02")


def verify(image):
    board = SdBoard(image)
    board.cpu.hook_add(UC_HOOK_BLOCK, board.guard_stack)
    board.wait(lambda: board.menu_started, "muted boot", steps=1, instructions=16_000_000)
    board.enumerate()
    board.wait(lambda: board.panel.acks_read == 1, "OLED startup")
    live = Live(board, dac_id=DAC_ID, audio=True)
    wait_frame(live, "Home with Music selected", Frame.legacy_home)
    check(not board.sd.commands and not board.sd.clock_updates, "SD initialized before entering Music")

    open_sd_folders(live)
    revision = wait_frame(live, "TEST.WAV in Folders",
                          lambda frame: library_rows(frame, ("TEST",)))
    sd = board.sd
    check(0 in sd.sectors, "Music entry did not read the FAT32 boot sector")
    check(sd.clock_updates == [(0, 0), (0, 10), (1, 10), (0, 10), (0, 1), (1, 1)],
          f"unexpected SD clock update sequence {sd.clock_updates}")

    check(ROOT_LBA in sd.sectors, "Folders did not read the FAT32 root directory")
    check(len(sd.commands) > len(IDENTIFY) and not sd.fifo and not sd.raw,
          "incomplete SD initialization or sector transfer")

    accesses_before = board.sd_accesses
    report = live.exchange(17, 0x91)
    check(report[:4] == b"SD01" and 0 < int.from_bytes(report[56:], "little") < PAGE, f"invalid SD report {report.hex()}")
    values = struct.unpack_from("<9I", report, 4)
    expected = (board.values[DIR], *(sd.regs[address] for address in REPORT_REGS[2:]))
    check(not values[0] & DETECT and values[1:] == expected,
          f"SD01 register snapshot differs from modeled registers: {values}")
    check(board.sd_accesses == accesses_before, "SD01 diagnostic accessed SDMMC0")
    live.diagnostics(False, revision, 3)
    # Verify that metadata produces distinct labels from the filename.
    forward = b"\x01" + struct.pack("<i", 1)
    select, back = b"\x02", b"\x03"
    for event, label, kind in (
        (back, "SD CARD", "tile"), (back, "FOLDERS", "tile"),
        (forward, "FILES", "tile"), (select, "STEREO", "file"),
        (back, "FILES", "tile"), (forward, "ARTISTS", "tile"),
        (select, "ECHOLAB", "folder"), (select, "SCOPE", "folder"), (select, "STEREO", "file"),
        (back, "SCOPE", "folder"), (back, "ECHOLAB", "folder"), (back, "ARTISTS", "tile"),
        (forward, "ALBUMS", "tile"), (select, "SCOPE", "folder"),
        (select, "STEREO", "file"), (back, "SCOPE", "folder"), (back, "ALBUMS", "tile"),
    ):
        live.input(event)
        if kind == "tile":
            wait_frame(live, label, lambda frame: frame.library_tile(label))
        else:
            wait_frame(live, label, lambda frame: library_rows(frame, (label,), folders=kind == "folder"))
    check(not board.reset_writes, "unexpected Loader or reset request")
    watermark = len(board.cpu.mem_read(TOP - PAGE, PAGE).lstrip(b"\xa5"))
    used = max(TOP - board.lowest_sp, watermark)
    check(0 < used <= PAGE, f"invalid stack high-water mark {used}/{PAGE}")
    print(f"SD01: Music mounted FAT32, Folders showed TEST.WAV, "
          f"CMD17 LBAs={sd.sectors}, stack={used}/{PAGE} bytes", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path, help="64 KiB Thumb menu ELF")
    args = parser.parse_args()
    try:
        verify(load_image(args.elf, profile="menu64"))
    except (ELFError, OSError, ValueError) as error:
        raise SystemExit(f"verification failed: {error}") from error


if __name__ == "__main__":
    main()
