"""Decode a linked engine ELF under the strict CAL RX mirror guard.

By default, stage a synthetic CAL reset image and MP3 context. With --menu,
capture those bytes from the real menu Play launch using the admission model.
Both modes supply source bytes and consume PCM at the CAL mailbox boundary.
"""
import argparse
from pathlib import Path
import struct

from elftools.elf.elffile import ELFFile
from unicorn import UC_ARCH_ARM, UC_MODE_MCLASS, UC_MODE_THUMB, Uc
from unicorn.arm_const import UC_ARM_REG_PC

from live_engine_verify import AdmissionBoard, browse
from live_mp3_verify import FIXTURES, mp3_disk
from live_native_verify import CAL_BOTTOM, CAL_TOP, HIGH, HIGH_SIZE, Cal, linked_mirror
from live_verify import IMAGE, PAGE, PLAYER_PROFILE, check, load_image
from live_wav_verify import PLAY

# Thumbv7-M layout of the full engine's two-slot mailbox and boot context.
# The menu capture checks the context and Worker fields before using offsets.
MAILBOX = HIGH + 0x3000
CONTEXT = MAILBOX + 0xC20
STOP, STATUS, INPUT_STATE = MAILBOX + 0xC1C, MAILBOX + 0xC1D, MAILBOX + 0xC1E
INPUT_BYTES, INPUT_REQUEST = MAILBOX + 0x810, MAILBOX + 0xC10
GUARD = struct.pack("<I", 0x43616C42)
CASES = {
    "pulse": ("mp3-pulse.mp3", 27_342, 0x31DF4C74),
    "crc-stop": ("mp3-crc-192.mp3", 303, 0x374A988E),
}


def audio_offset(data):
    if not data.startswith(b"ID3"):
        return 0
    size = 0
    for octet in data[6:10]:
        size = size * 128 + octet
    return 10 + size + (10 if data[3] == 4 and data[5] & 16 else 0)


def synthetic_cal(elf, image, mirror, data):
    with elf.open("rb") as stream:
        symbols = ELFFile(stream).get_section_by_name(".symtab")
        def mirrored_pc(name):
            symbol = next(sym for sym in symbols.iter_symbols() if name in sym.name)
            return ((symbol["st_value"] & ~1) - mirror.source + mirror.base) | 1

        reset = mirrored_pc("echolab_decode_core_reset")
        fault = mirrored_pc("echolab_decode_core_fault")
        entry = mirrored_pc("12worker_entry")

    arm = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    code = image[0]
    arm.mem_map(IMAGE, (len(code) + PAGE - 1) & -PAGE)
    arm.mem_write(IMAGE, code)
    arm.mem_map(mirror.base, mirror.size)
    arm.mem_write(mirror.base, code[:mirror.size])
    arm.mem_map(HIGH, HIGH_SIZE)
    vectors = [fault] * 258
    vectors[:2] = [CAL_TOP, reset]
    for index in (7, 8, 9, 10, 13):
        vectors[index] = 0
    vectors[256:] = [entry, CONTEXT]
    arm.mem_write(HIGH, struct.pack("<258I", *vectors))
    arm.mem_write(CAL_BOTTOM, GUARD)
    arm.mem_write(CONTEXT, struct.pack("<BB2xII", 1, 0, audio_offset(data), 44_100))
    arm.mem_write(CONTEXT + 0x20,
                  struct.pack("<7IB", len(data), 0, 0, 0, MAILBOX, len(data), 0, 7))
    cal = Cal(image, arm, mirror)
    cal.cpu.mem_write(HIGH, bytes(arm.mem_read(HIGH, HIGH_SIZE)))
    return cal


class CaptureBoard(AdmissionBoard):
    def __init__(self, image, mirror, path):
        super().__init__(image, mirror, wav=False)
        self.sd.disk = mp3_disk(path)[0]
        self.snapshot = None

    def access(self, cpu, kind, address, size, value, user):
        releases = self.releases
        super().access(cpu, kind, address, size, value, user)
        if self.releases != releases:
            self.snapshot = Cal(self.image, cpu, self.mirror)
            self.snapshot.cpu.mem_write(HIGH, bytes(cpu.mem_read(HIGH, HIGH_SIZE)))


def menu_cal(image, mirror, path):
    board = CaptureBoard(image, mirror, path)
    live = browse(board, "PULSE", "MP3")
    board.phase = "Play"
    live.input(PLAY)
    board.wait(lambda: board.snapshot is not None, "menu CAL release",
               steps=4096, instructions=4096)
    return board.snapshot


def verify(cal, data, case):
    cpu = cal.cpu
    context = struct.unpack("<I", cpu.mem_read(HIGH + 257 * 4, 4))[0]
    check(context == CONTEXT, "CAL mailbox layout changed")
    codec, policy, offset, rate = struct.unpack("<BB2xII", cpu.mem_read(context, 12))
    check((codec, policy, offset, rate) == (1, 0, audio_offset(data), 44_100),
          "CAL launch context did not select native MP3")
    check(struct.unpack("<II", cpu.mem_read(context + 0x30, 8)) == (MAILBOX, len(data)),
          "CAL Worker layout or source size changed")

    _, expected_frames, expected_hash = CASES[case]
    next_slot = frames = 0
    checksum = 0x811C9DC5
    for _ in range(20_000):
        cpu.emu_start(cal.entry, cal.fault, count=2048)
        pc = cpu.reg_read(UC_ARM_REG_PC)
        check(pc != cal.fault, "CAL entered its fault handler")
        cal.entry = pc | 1
        if cpu.mem_read(INPUT_STATE, 1)[0] == 1:
            offset, length = struct.unpack("<II", cpu.mem_read(INPUT_REQUEST, 8))
            length = min(length, 31)
            check(length > 0 and offset + length <= len(data), "invalid CAL read request")
            cpu.mem_write(INPUT_BYTES, data[offset:offset + length])
            cpu.mem_write(INPUT_REQUEST + 8, struct.pack("<I", length))
            cpu.mem_write(INPUT_STATE, b"\x02")
        for _ in range(2):
            slot = MAILBOX + next_slot * 1032
            if cpu.mem_read(slot + 1028, 1)[0] == 0:
                break
            count = struct.unpack("<I", cpu.mem_read(slot + 1024, 4))[0]
            check(1 <= count <= 128, "invalid mailbox PCM length")
            for (sample,) in struct.iter_unpack("<i", cpu.mem_read(slot, count * 8)):
                check(sample & 0xFFFF == 0, "invalid PCM16 alignment")
                for byte in struct.pack("<h", sample >> 16):
                    checksum = ((checksum ^ byte) * 0x01000193) & 0xFFFFFFFF
            frames += count
            cpu.mem_write(slot + 1028, b"\x00")
            next_slot ^= 1
        if case == "crc-stop" and frames >= 128:
            cpu.mem_write(STOP, b"\x01")
        status = cpu.mem_read(STATUS, 1)[0]
        if status >= 2:
            break
    expected_status = 3 if case == "crc-stop" else 2
    check((status, frames, checksum) == (expected_status, expected_frames, expected_hash),
          f"unexpected CAL result ({status}, {frames}, {checksum:08x})")
    check(bytes(cpu.mem_read(CAL_BOTTOM, 4)) == GUARD, "CAL stack guard changed")
    print(f"{case}: {frames} frames, PCM16 {checksum:08x}, {cal.stack.report()}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    parser.add_argument("--case", choices=CASES, default="pulse")
    parser.add_argument("--menu", action="store_true", help="use the actual menu-staged CAL context")
    args = parser.parse_args()
    mirror = linked_mirror(args.elf)
    check(mirror is not None, "expected a linked CAL RX mirror")
    image = load_image(args.elf, profile=PLAYER_PROFILE)
    path = FIXTURES / CASES[args.case][0]
    data = path.read_bytes()
    cal = menu_cal(image, mirror, path) if args.menu else synthetic_cal(args.elf, image, mirror, data)
    verify(cal, data, args.case)


if __name__ == "__main__":
    main()
