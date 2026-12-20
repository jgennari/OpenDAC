#!/usr/bin/env python3
"""Link and run the real native FLAC mailbox on an emulated Cortex-M3."""
import argparse
from dataclasses import dataclass
import os
from pathlib import Path
import struct
import subprocess
import tempfile

from elftools.elf.elffile import ELFFile
from unicorn import (
    UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_MCLASS, UC_MODE_THUMB,
    UC_PROT_EXEC, UC_PROT_READ, UC_PROT_WRITE, Uc, UcError,
)
from unicorn.arm_const import (
    UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2,
    UC_ARM_REG_SP, UC_CPU_ARM_CORTEX_M3,
)

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / "target/exp-worker-bench"
CPU_HZ = 192_000_000
PAGE = 4096
STACK_FILL = 0xA5


def require(condition, message):
    if not condition:
        raise ValueError(message)


def build():
    subprocess.run(
        ["cargo", "rustc", "--offline", "--locked", "-p", "echolab-board",
         "--example", "native_worker", "--no-default-features", "--features", "live-flac",
         "--release", "--target", "thumbv7m-none-eabi",
         "--config", "profile.release.opt-level=3",
         "--config", 'profile.release.lto="fat"',
         "--config", "profile.release.codegen-units=1",
         "--config", 'profile.release.strip="none"',
         "--", "-C", f"link-arg=-T{ROOT / 'scripts/native_worker.ld'}",
         "-C", f"link-arg=-Map={TARGET / 'native_worker.map'}"],
        cwd=ROOT, env={**os.environ, "CARGO_TARGET_DIR": str(TARGET)}, check=True,
    )
    return TARGET / "thumbv7m-none-eabi/release/examples/native_worker"


@dataclass(frozen=True)
class Frame:
    offset: int
    size: int
    samples: int
    rate: int
    first_sample: int


def analyze(path, directory):
    analysis = directory / "frames.ana"
    subprocess.run(
        ["flac", "--silent", "--analyze", "--force", f"--output-name={analysis}", str(path)],
        check=True,
    )
    frames = []
    samples = 0
    with analysis.open() as source:
        for line in source:
            if not line.startswith("frame="):
                continue
            fields = dict(item.split("=") for item in line.strip().split("\t"))
            size, count, rate = (int(fields[key]) for key in ("bits", "blocksize", "sample_rate"))
            require(size % 8 == 0 and int(fields["channels"]) == 2, "invalid FLAC frame index")
            frames.append(Frame(int(fields["offset"]), size // 8, count, rate, samples))
            samples += count
    require(frames, f"{path}: empty FLAC frame index")
    return frames


def crc_table(width, polynomial):
    table = []
    for byte in range(256):
        value = byte << (width - 8)
        for _ in range(8):
            high = value >> (width - 1)
            value = ((value << 1) & ((1 << width) - 1)) ^ (polynomial if high else 0)
        table.append(value)
    return table


CRC8 = crc_table(8, 0x07)
CRC16 = crc_table(16, 0x8005)


def crc(data, table, width):
    value = 0
    for byte in data:
        value = ((value << 8) & ((1 << width) - 1)) ^ table[(value >> (width - 8)) ^ byte]
    return value


def recode_frame(frame, number):
    # Only fixed-block recordings are used here. Up to 128 blocks fit in the
    # one-byte FLAC UTF-8-coded frame number. The subframes stay byte-identical.
    require(frame[:2] == b"\xff\xf8", "benchmark requires fixed-block FLAC")
    first = frame[4]
    number_bytes = 1
    if first & 0x80:
        number_bytes = 8 - (first ^ 0xFF).bit_length()
        require(2 <= number_bytes <= 6, "invalid FLAC frame number")
    block_code, rate_code = frame[2] >> 4, frame[2] & 15
    extra = {6: 1, 7: 2}.get(block_code, 0) + {12: 1, 13: 2, 14: 2}.get(rate_code, 0)
    checksum_at = 4 + number_bytes + extra
    header = frame[:4] + bytes([number]) + frame[4 + number_bytes:checksum_at]
    body = header + bytes([crc(header, CRC8, 8)]) + frame[checksum_at + 1:-2]
    return body + crc(body, CRC16, 16).to_bytes(2, "big")


def make_window(path, frames):
    with path.open("rb") as source:
        prefix = bytearray(source.read(42))
        require(prefix[:4] == b"fLaC" and prefix[4] & 127 == 0, "missing STREAMINFO")
        settings = int.from_bytes(prefix[18:26], "big")
        require(((settings >> 36) & 31) == 23, "benchmark requires 24-bit samples")
        prefix[4] |= 0x80  # Only STREAMINFO is needed in the extracted stream.
        count = sum(frame.samples for frame in frames)
        prefix[18:26] = ((settings >> 36 << 36) | count).to_bytes(8, "big")
        prefix[26:42] = bytes(16)
        encoded = []
        for number, frame in enumerate(frames):
            source.seek(frame.offset)
            original = source.read(frame.size)
            require(len(original) == frame.size, "truncated FLAC frame")
            encoded.append(recode_frame(original, number))
        lengths = [len(frame) for frame in encoded]
        prefix[12:15] = min(lengths).to_bytes(3, "big")
        prefix[15:18] = max(lengths).to_bytes(3, "big")
    return b"".join([prefix, *encoded])


def reference_pcm(path, start, count):
    return subprocess.run(
        ["flac", "--silent", "--decode", "--stdout", "--force-raw-format",
         "--endian=little", "--sign=signed", f"--skip={start}", f"--until={start + count}",
         str(path)],
        stdout=subprocess.PIPE, check=True,
    ).stdout


class Guest:
    def __init__(self, path):
        with path.open("rb") as source:
            elf = ELFFile(source)
            require(
                elf["e_machine"] == "EM_ARM" and elf.elfclass == 32 and elf.little_endian,
                "expected 32-bit little-endian ARM ELF",
            )
            self.segments = [
                (s["p_vaddr"], s["p_memsz"], s["p_flags"], s.data())
                for s in elf.iter_segments() if s["p_type"] == "PT_LOAD"
            ]
            self.symbols = {
                s.name: (s["st_value"], s["st_size"])
                for s in elf.get_section_by_name(".symtab").iter_symbols()
            }
        self.stack_floor = self.address("__stack_floor")
        self.stack_top = self.address("__stack_top")

    def address(self, name):
        return self.symbols[name][0]

    def layout(self):
        print(f"Image span {self.address('__image_end'):,} B")
        for name in ("BENCH_MAILBOX", "BENCH_WORKSPACE", "BENCH_CONFIG"):
            address, size = self.symbols[name]
            print(f"  {name} {size:,} B at {address:#010x}")
        arena_bytes = sum(size for _, size, flags, _ in self.segments if flags & 2)
        print(f"  Static RAM span {arena_bytes:,} B")
        print(f"  Stack reservation {self.stack_top - self.stack_floor:,} B")

    def run(self, flac, reference, frames, read_size, require_end):
        vm = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
        vm.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M3)
        for address, size, flags, data in self.segments:
            require(address % PAGE == 0, "unaligned PT_LOAD")
            # ELF PF_X/PF_W/PF_R are 1/2/4, Unicorn uses 4/2/1.
            perms = ((flags & 1) * UC_PROT_EXEC) | (flags & 2) | ((flags & 4) >> 2)
            vm.mem_map(address, (size + PAGE - 1) & -PAGE, perms)
            if data:
                vm.mem_write(address, data)

        vm.mem_map(self.stack_floor, self.stack_top - self.stack_floor,
                   UC_PROT_READ | UC_PROT_WRITE)
        vm.mem_write(self.stack_floor, bytes([STACK_FILL]) * (self.stack_top - self.stack_floor))
        config = struct.pack("<I42s", len(flac), flac[:42])
        vm.mem_write(self.address("BENCH_CONFIG"), config)

        # Expand each signed packed 24-bit sample into a little-endian I²S word
        # by prepending a zero byte. All source bits and padding are compared.
        frame_count = sum(frame.samples for frame in frames)
        require(len(reference) == 6 * frame_count, "libFLAC reference sample count differs")
        expected = bytearray(8 * frame_count)
        for byte in range(3):
            expected[byte + 1::4] = reference[byte::3]

        entry = self.address("bench_worker_poll") & ~1
        read = self.address("bench_read") & ~1
        pcm = self.address("bench_pcm") & ~1
        end = self.address("bench_end") & ~1
        fault = self.address("echolab_decode_core_fault") & ~1
        return_pc = None
        poll_start = 0
        poll_peak = 0
        instructions = worker = samples = reads = 0
        totals = []
        frame_index = frame_samples = 0
        last_worker = last_total = first_output = 0
        status = None

        def instruction(vm, pc, _size, _):
            nonlocal instructions, worker, return_pc, samples, reads, status
            nonlocal frame_index, frame_samples, last_worker, last_total
            nonlocal first_output, poll_start, poll_peak
            if pc == return_pc:
                poll_peak = max(poll_peak, worker - poll_start)
                return_pc = None
            if pc == entry:
                require(return_pc is None, "nested worker poll")
                return_pc = vm.reg_read(UC_ARM_REG_LR) & ~1
                poll_start = worker
            if pc == fault:
                raise ValueError("guest reached Cortex-M fault vector")
            if pc == end:
                status = vm.reg_read(UC_ARM_REG_R0)
                vm.emu_stop()
                return
            if pc == read:
                offset = vm.reg_read(UC_ARM_REG_R0)
                destination = vm.reg_read(UC_ARM_REG_R1)
                length = vm.reg_read(UC_ARM_REG_R2)
                require(0 < length <= 1024 and offset + length <= len(flac),
                        "mailbox read outside input")
                count = min(length, read_size)
                vm.mem_write(destination, flac[offset:offset + count])
                vm.reg_write(UC_ARM_REG_R0, count)
                vm.reg_write(UC_ARM_REG_PC, (pc + 2) | 1)  # Skip host ABI BKPT.
                reads += 1
                return
            if pc == pcm:
                source = vm.reg_read(UC_ARM_REG_R0)
                count = vm.reg_read(UC_ARM_REG_R1)
                require(0 < count <= 128 and frame_index < len(frames), "invalid PCM batch")
                require(samples + count <= frame_count, "PCM past expected EOF")
                actual = vm.mem_read(source, 8 * count)
                if actual != expected[8 * samples:8 * (samples + count)]:
                    mismatch = next(i for i in range(8 * count)
                                    if actual[i] != expected[8 * samples + i])
                    raise ValueError(f"PCM differs at source frame "
                                     f"{frames[0].first_sample + samples + mismatch // 8}")
                if frame_samples == 0:
                    first_output = worker - last_worker
                samples += count
                frame_samples += count
                require(frame_samples <= frames[frame_index].samples, "PCM crossed FLAC block")
                if frame_samples == frames[frame_index].samples:
                    totals.append((worker - last_worker, instructions - last_total, first_output))
                    frame_index += 1
                    frame_samples = 0
                    last_worker, last_total = worker, instructions
                    if not require_end and samples == frame_count:
                        vm.emu_stop()
                        return
                vm.reg_write(UC_ARM_REG_PC, (pc + 2) | 1)
                return
            instructions += 1
            if return_pc is not None:
                worker += 1
            if instructions > frame_count * 3000 + 100_000:
                raise ValueError("guest exceeded instruction limit")

        vm.hook_add(UC_HOOK_CODE, instruction)
        stack, reset = struct.unpack("<II", vm.mem_read(0, 8))
        require(stack == self.stack_top and reset & 1, "invalid reset vector")
        vm.reg_write(UC_ARM_REG_SP, stack)
        try:
            vm.emu_start(reset, 0xFFFFFFFF)
        except UcError as error:
            pc = vm.reg_read(UC_ARM_REG_PC)
            sp = vm.reg_read(UC_ARM_REG_SP)
            raise ValueError(f"guest trap at PC={pc:#010x}, SP={sp:#010x}: {error}") from error
        if require_end:
            require(status == 2, f"guest failed to report End (status {status})")
        require(samples == frame_count and len(totals) == len(frames), "missing PCM at End")
        require(0 < worker < instructions, "worker instruction attribution failed")
        require(all(0 < first <= w <= total for w, total, first in totals),
                "invalid worker instruction totals")
        stack_bytes = vm.mem_read(self.stack_floor, self.stack_top - self.stack_floor)
        untouched = len(stack_bytes) - len(stack_bytes.lstrip(bytes([STACK_FILL])))
        return totals, worker, instructions, poll_peak, reads, len(stack_bytes) - untouched


def benchmark(guest, path, block_count, read_size, directory):
    index = analyze(path, directory)
    block_count = min(block_count, len(index))
    largest = max(range(len(index)), key=lambda i: index[i].size)
    ranges = {
        0: "opening",
        (len(index) - block_count) // 2: "middle",
        min(largest, len(index) - block_count): "largest compressed block",
        len(index) - block_count: "tail",
    }
    print(f"\n{path.name}, {index[0].rate:,} Hz, {len(index):,} FLAC blocks", flush=True)
    for start, label in sorted(ranges.items()):
        frames = index[start:start + block_count]
        count = sum(frame.samples for frame in frames)
        original = start == 0
        clip = path.read_bytes() if original else make_window(path, frames)
        reference = reference_pcm(path, frames[0].first_sample, count)
        totals, worker, total, poll_peak, reads, stack = guest.run(
            clip, reference, frames, read_size, require_end=not original or len(frames) == len(index),
        )
        worst = max(w / f.samples for f, (w, _, _) in zip(frames, totals))
        first_ms = max(first for _, _, first in totals) / CPU_HZ * 1000
        budget = CPU_HZ / frames[0].rate
        print(f"  {label}, blocks {start}–{start + block_count - 1}, "
              f"{count:,} frames verified")
        print(f"    worker {worker / count:,.1f} inst/frame avg, {worst:,.1f} peak block; "
              f"guest {total / count:,.1f} avg; budget {budget:,.1f} cycles/frame")
        print(f"    worker budget {worker / count / budget:.1%} avg, "
              f"{worst / budget:.1%} peak at 1 cycle/instruction; "
              f"peak block fits at up to {budget / worst:.2f} cycles/instruction")
        print(f"    peak first PCM {first_ms:.3f} ms on same model")
        print(f"    longest poll {poll_peak:,} inst; {reads:,} reads; "
              f"stack touched {stack:,} B", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("flac", type=Path, nargs="*", default=[
        ROOT / "target/hires/88200.flac", ROOT / "target/hires/96000.flac",
    ])
    parser.add_argument("--blocks", type=int, choices=range(1, 129), default=4,
                        metavar="N", help="FLAC blocks per sampled window (1–128, default 4)")
    parser.add_argument("--read-size", type=int, choices=range(1, 1025), default=512,
                        metavar="BYTES", help="maximum host read (1–1024, default 512)")
    parser.add_argument("--elf", type=Path, help="use an already linked worker ELF")
    args = parser.parse_args()
    for path in args.flac:
        require(path.is_file(), f"recording not found: {path}")
    guest = Guest(args.elf or build())
    guest.layout()
    scratch_dir = TARGET if TARGET.exists() else None
    with tempfile.TemporaryDirectory(prefix="worker-bench-", dir=scratch_dir) as temporary:
        for path in args.flac:
            benchmark(guest, path.resolve(), args.blocks, args.read_size, Path(temporary))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(str(error)) from error
