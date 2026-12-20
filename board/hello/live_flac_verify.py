"""Replay FLAC browsing and full playback in a linked Thumb menu.

Usage: python -B board/hello/live_flac_verify.py path/to/menu.elf
Requires pyelftools and Unicorn. All peripherals are modeled in memory.
"""

import argparse
from bisect import bisect_left
from functools import cache
from math import sin, tau
from pathlib import Path
from random import Random
import struct

from elftools.common.exceptions import ELFError
from unicorn import UC_HOOK_BLOCK, UC_MEM_READ, UC_PROT_READ, UC_PROT_WRITE

from live_sd_verify import (
    CMD, DTO, FAT_LBA, RAW, ROOT_LBA, RX_REQUEST, STATUS, fixture, library_rows, open_sd_folders,
    wait_frame, wait_player_home,
)
from live_verify import (
    CURRENT, DOEPCTL0, DOEPTSIZ0, EPENA, FLAC_PROFILES, IMAGE, Live, PAGE, PLAYER_PROFILE, TOP, load_image,
)
from live_wav_verify import BACK, DAC_ID, PLAY, SELECT, WavBoard
from tx_verify import DEPTH, FIFO as TX_FIFO, XFER
from wake_verify import UC_ARM_REG_PC, check

ENCODED = Path(__file__).with_name("fixtures") / "pulse.flac"
FIRST_AUDIO_LBA = ROOT_LBA + 1
SECTOR_BYTES = 512
FRAMES = 12_289  # Exceeds the 8192-frame PCM ring and ends in a short block.
FLAC_ARENA = 0x03010000
FLAC_ARENA_END = 0x03022000
CADENCE = ENCODED.with_name("cadence.flac")
CD_AUDIO = ENCODED.with_name("cd_audio.flac")
BLOCK = 4608
CADENCE_FRAMES = 5 * BLOCK
CD_RATE = 44_100
CD_FRAMES = 14 * 4096
FRAME_CYCLES = 1000  # 48 MHz CPU and 48 kHz stereo sample clock.
FIFO_CYCLES = (DEPTH // 2) * FRAME_CYCLES


def thumb_cycles(first, second=None):
    """Cortex-M3 core cycles before any taken-branch refill (Arm DDI 0337)."""
    if second is None:
        if first & 0xfe00 in (0xb400, 0xbc00):  # PUSH / POP
            return 1 + (first & 0x1ff).bit_count()
        if first & 0xf000 == 0xc000:  # LDM / STM
            return 1 + (first & 0xff).bit_count()
        if (first & 0xf800 == 0x4800 or first & 0xf000 == 0x5000
                or first & 0xe000 == 0x6000 or first & 0xe000 == 0x8000):
            return 2
        return 1
    if first & 0xffd0 == 0xfb90 and second & 0xf0f0 == 0xf0f0:  # SDIV / UDIV
        return 12  # Operand-dependent, use the documented upper end.
    if first & 0xfff0 in (0xfb80, 0xfba0, 0xfbc0, 0xfbe0):
        # SMULL, UMULL, SMLAL and UMLAL are also operand-dependent.
        return {0xfb80: 5, 0xfba0: 5, 0xfbc0: 7, 0xfbe0: 6}[first & 0xfff0]
    if first & 0xfe40 == 0xe800:  # LDM / STM, including wide PUSH / POP
        return 1 + second.bit_count()
    if first & 0xfff0 == 0xe8d0 and second & 0xffe0 == 0xf000:  # TBB / TBH
        return 2  # The block hook adds the taken-branch refill.
    if first & 0xfe40 == 0xe840:  # LDRD / STRD, and exclusive accesses
        return 3
    if first & 0xfe00 == 0xf800:  # Single load/store
        return 2
    return 1


def source_frames():
    """Original stereo PCM16 before libFLAC encoding and playback gain."""
    for i in range(FRAMES):
        yield 12_000 - 291 * (i % 83), -10_000 + 463 * (i % 43)


def cadence_frames():
    rng = Random(20261219)
    for i in range(CADENCE_FRAMES):
        if 3 * BLOCK <= i < 4 * BLOCK:
            # Constant left and 12 wasted bits on the right in this block.
            yield 0x500000, ((i % 12) - 6) * 0x40000
        else:
            yield rng.randrange(-0x800000, 0x800000), rng.randrange(-0x800000, 0x800000)


def cd_frames():
    """Synthetic bass, panned chord tones and short percussion transients."""
    rng = Random(CD_RATE)
    for i in range(CD_FRAMES):
        t = i / CD_RATE
        bass = 4800 * sin(tau * 110 * t + 1.2) + 900 * sin(tau * 220 * t)
        chord = 3400 * sin(tau * 261.626 * t + 0.5) + 1800 * sin(tau * 329.628 * t)
        lead = 2700 * sin(tau * 391.995 * t + 2.2) + 800 * sin(tau * 783.99 * t)
        envelope = 0.78 + 0.18 * sin(tau * 2.4 * t + 0.7)
        texture = 32 + 2 * max(0, 400 - i % 8192)
        yield (round(envelope * (bass + chord + lead / 3)) + rng.randrange(-texture, texture),
               round(envelope * (bass + chord / 3 + lead)) + rng.randrange(-texture, texture))


def cd_output():
    """Reference linear interpolation at 48 kHz across the whole PCM stream."""
    pcm = list(cd_frames())
    for phase in range(0, len(pcm) * 160, 147):
        index, fraction = divmod(phase, 160)
        stereo = []
        for a, b in zip(pcm[index], pcm[min(index + 1, len(pcm) - 1)]):
            step = (b - a) * fraction
            stereo.append(a + (-1 if step < 0 else 1) * (abs(step) // 160))
        yield tuple(stereo)


def lfn_slot(name, alias):
    """One FAT long-name slot, enough for PULSE.FLAC."""
    checksum = 0
    for byte in alias:
        checksum = (((checksum >> 1) | (checksum << 7)) + byte) & 0xff
    name_bytes = (name + "\0").encode("utf-16le").ljust(26, b"\xff")
    return struct.pack("<B10sBBB12sH4s", 0x41, name_bytes[:10], 0x0f, 0, checksum,
                       name_bytes[10:22], 0, name_bytes[22:])


def flac_fixture(path=ENCODED):
    audio = path.read_bytes()
    count = (len(audio) + SECTOR_BYTES - 1) // SECTOR_BYTES
    check(1 < count and audio.startswith(b"fLaC"), "invalid multi-sector FLAC fixture")
    alias = b"PULSE~1 FLA"
    root = lfn_slot("PULSE.FLAC", alias) + struct.pack("<11sB14xHI", alias, 0x20, 3, len(audio))
    disk = fixture()
    disk[ROOT_LBA] = root.ljust(SECTOR_BYTES, b"\0")
    fat = disk[FAT_LBA][:12] + struct.pack(f"<{count}I", *range(4, count + 3), 0x0fffffff)
    for i in range(0, len(fat), SECTOR_BYTES):
        disk[FAT_LBA + i // SECTOR_BYTES] = fat[i:i + SECTOR_BYTES].ljust(SECTOR_BYTES, b"\0")
    for i in range(count):
        chunk = audio[i * SECTOR_BYTES:(i + 1) * SECTOR_BYTES]
        disk[FIRST_AUDIO_LBA + i] = chunk.ljust(SECTOR_BYTES, b"\0")
    return disk, FIRST_AUDIO_LBA + count - 1


def expected_slots(samples):
    # Music starts at 15%, ramps for 480 frames and packs PCM16 into bits 29:14.
    for i, stereo in enumerate(samples, 1):
        gain = (15 * 32768 // 100) * min(i, 480) // 480
        for sample in stereo:
            scaled = abs(sample) * gain // 32768
            yield ((-scaled if sample < 0 else scaled) << 14) & 0xffffffff


def verify_pcm(words, start, samples=None):
    check(start is not None and start >= 32 and start % 2 == 0
          and len(words) % 2 == 0 and not any(words[:start]),
          "expected silent priming followed by aligned FLAC PCM")
    expected = list(expected_slots(source_frames() if samples is None else samples))
    end = start + len(expected)
    for i, (actual, wanted) in enumerate(zip(words[start:end], expected)):
        check(actual == wanted,
              f"FLAC frame {i // 2}, channel {i % 2}: TX {actual:#010x}, expected {wanted:#010x}")
    check(len(words) >= end + 32, f"FLAC PCM or teardown was truncated at word {len(words)}")
    # The output can release the final sample for up to 64 frames after EOF.
    check(not any(words[end + 128:]) and not any(words[-32:]), "unexpected audio after FLAC EOF")


def open_track(board, path, *, files=False, grouped=False):
    board.cpu.mem_map(FLAC_ARENA, FLAC_ARENA_END - FLAC_ARENA, UC_PROT_READ | UC_PROT_WRITE)
    board.sd.disk, last_lba = flac_fixture(path)
    board.wait(lambda: board.menu_started, "muted boot", steps=1, instructions=16_000_000)
    board.enumerate()
    board.wait(lambda: board.panel.acks_read == 1, "OLED startup")
    live = Live(board, dac_id=DAC_ID, audio=True)
    wait_player_home(live, grouped=grouped)
    if files:
        live.input(SELECT)
        wait_frame(live, "Folders", lambda frame: frame.library_tile("FOLDERS"))
        live.input(b"\x01" + struct.pack("<i", 1))
        wait_frame(live, "Files", lambda frame: frame.library_tile("FILES"))
        live.input(SELECT)
    else:
        open_sd_folders(live)

    def track_row(frame):
        return library_rows(frame, ("PULSE",))

    wait_frame(live, f"PULSE.FLAC in {'Files' if files else 'Folders'}", track_row)
    check(0 in board.sd.sectors and ROOT_LBA in board.sd.sectors, "missing FAT32 boot or root read")
    before_play = len(board.sd.sectors)
    board.play_requested = True
    live.input(PLAY)
    board.wait(lambda: board.playback is not None and board.playback.first_pcm is not None,
               "first nonzero FLAC PCM", steps=12000, instructions=8192)
    model = board.playback
    return live, track_row, model, before_play, last_lba


def verify(image, *, grouped=False):
    board = WavBoard(image)
    live, track_row, model, before_play, last_lba = open_track(board, ENCODED, grouped=grouped)
    before_refill = len(board.sd.sectors)
    check(last_lba not in board.sd.sectors[before_play:before_refill],
          "fixture was fully read before output began")
    board.wait(lambda: model.done,
               "FLAC playback through natural EOF and codec remute",
               steps=50000, instructions=8192)
    verify_pcm(model.tx_words, model.first_pcm)
    reads = board.sd.sectors[before_play:]
    check(last_lba in board.sd.sectors[before_refill:], "SD refill did not reach the final FLAC sector")
    wait_frame(live, "PULSE.FLAC restored after EOF", track_row)

    live.input(BACK)
    wait_frame(live, "SD Card source", lambda frame: frame.library_tile("SD CARD"))
    live.input(BACK)
    wait_frame(live, "Folders", lambda frame: frame.library_tile("FOLDERS"))
    live.input(b"\x01" + struct.pack("<i", 1))
    wait_frame(live, "Files", lambda frame: frame.library_tile("FILES"))
    live.input(SELECT)
    wait_frame(live, "Vorbis title in Files", lambda frame: library_rows(frame, ("STEREO PULSE",)))
    check(not board.sd.fifo and not board.sd.raw and not board.reset_writes,
          "incomplete SD transfer or unexpected reset")
    watermark = len(board.cpu.mem_read(TOP - PAGE, PAGE).lstrip(b"\xa5"))
    used = max(TOP - board.lowest_sp, watermark)
    check(0 < used < PAGE, f"stack exhausted or watermark missing: {used}/{PAGE}")
    print(f"FLAC: Folders and tagged Files, {FRAMES} exact stereo PCM frames, "
          f"natural EOF, {len(reads)} CMD17 reads after Play, stack={used}/{PAGE} bytes")


class CadenceBoard(WavBoard):
    """Estimate Cortex-M3 cycles between FIFO polls while replaying FLAC.

    The core timing model assumes zero bus wait states and uses fixed costs
    for instruction families with pipeline or operand-dependent timing.
    """

    def __init__(self, image, sd_us, stop):
        super().__init__(image)
        code = image[0]

        @cache
        def block_timing(address, size):
            offsets = []
            cycles = []
            total = 0
            i = 0
            while i < size:
                offsets.append(i)
                cycles.append(total)
                first, = struct.unpack_from("<H", code, address - IMAGE + i)
                second = None
                if first >= 0xe800:
                    second, = struct.unpack_from("<H", code, address - IMAGE + i + 2)
                total += thumb_cycles(first, second)
                i += 4 if second is not None else 2
            return offsets, cycles, total

        self.block_timing = block_timing
        self.count = self.block_start = self.address = 0
        self.steps = self.cycles = []
        self.next_address = None
        self.instructions = 0
        self.ready_at = 0
        self.delay = sd_us * 48
        self.clock_base = None
        self.stop = stop
        self.injected_at = self.out_at = self.ack_at = None
        self.stop_sector = self.ack_sector = None
        self.last_poll = None
        self.last_poll_instructions = None
        self.last_poll_timed = False
        self.fifo_phase = 0
        self.max_gap = self.gap_at = 0
        self.max_instruction_gap = 0
        self.empty_count = 0
        self.first_empty = None
        self.cpu.hook_add(UC_HOOK_BLOCK, self.count_block, begin=IMAGE, end=self.image_end)

    def count_block(self, _cpu, address, size, _user):
        # An executed nonsequential transfer typically takes two refill
        # cycles. Sequential Unicorn block splits carry no branch penalty.
        if self.next_address is not None and address != self.next_address:
            self.count += 2
        self.block_start = self.count
        self.steps, self.cycles, total = self.block_timing(address, size)
        self.count += total
        self.instructions += len(self.steps)
        self.address = address
        self.next_address = address + size

    def cycle(self, cpu):
        index = bisect_left(self.steps, cpu.reg_read(UC_ARM_REG_PC) - self.address)
        return self.block_start + self.cycles[index]

    def access(self, cpu, kind, address, size, value, user):
        model = self.playback
        playing = model is not None and model.active and model.first_pcm is not None
        read = kind == UC_MEM_READ
        fifo_poll = playing and read and address == TX_FIFO and model.codec.index == model.burst_edge
        level = model.level if fifo_poll else None
        if read and address == CURRENT and (playing or self.clock_base is not None):
            # Start the cycle-based SysTick at first PCM and keep it
            # continuous through Stop, natural EOF and codec teardown.
            now = self.cycle(cpu)
            if self.clock_base is None:
                self.clock_base = 19200 * self.ticks - now
            cpu.mem_write(address, struct.pack("<I", (-(self.clock_base + now)) & 0xffffff))
            return

        reads = len(self.sd.sectors)
        if self.last_poll_timed and (read and address == TX_FIFO or not read and address == XFER):
            # The timed model allows partial refills. The route can choose
            # to write fewer pairs than the available capacity.
            model.expected_words = model.service_words
            self.last_poll_timed = False
        super().access(cpu, kind, address, size, value, user)
        if playing and not read and address == CMD and len(self.sd.sectors) > reads:
            now = self.cycle(cpu)
            self.ready_at = now + self.delay
            if self.stop and self.injected_at is None and self.sd.sectors[-1] >= FIRST_AUDIO_LBA:
                self.usb.setup(struct.pack("<BBHHH", 0x21, 9, 0x0300, 0, 64))
                self.injected_at = now
                self.stop_sector = len(self.sd.sectors)
        if read and address in (RAW, STATUS) and self.ready_at > self.cycle(cpu):
            # CMD17 response is immediate. Delay data availability and DTO
            # together, so firmware really executes its SD polling loop.
            word = self.sd.raw & ~(DTO | RX_REQUEST) if address == RAW else 1 << 2
            cpu.mem_write(address, struct.pack("<I", word))

        if fifo_poll:
            pc = cpu.reg_read(UC_ARM_REG_PC)
            index = bisect_left(self.steps, pc - self.address)
            now = self.block_start + self.cycles[index]
            instructions = self.instructions - len(self.steps) + index
            if self.last_poll is not None:
                gap = now - self.last_poll
                self.max_instruction_gap = max(
                    self.max_instruction_gap, instructions - self.last_poll_instructions)
                if gap > self.max_gap:
                    self.max_gap, self.gap_at = gap, self.sd.sectors[-1]
                elapsed_frames, self.fifo_phase = divmod(self.fifo_phase + gap, FRAME_CYCLES)
                remaining = level - 2 * elapsed_frames
                self.empty_count += remaining <= 0
                if remaining <= 0 and self.first_empty is None:
                    frames = (len(model.tx_words) - model.first_pcm) // 2
                    self.first_empty = (gap, level, frames, self.sd.sectors[-1], pc)
                # After counting a failure, keep one pair available so the
                # replay still measures the remainder of Stop and teardown.
                model.level = max(2, remaining)
                model.expected_words = (DEPTH - model.level) & ~1
                cpu.mem_write(address, struct.pack("<I", model.level))
            self.last_poll = now
            self.last_poll_instructions = instructions
            self.last_poll_timed = True

        if self.injected_at is not None and self.ack_at is None:
            if self.out_at is None:
                if self.usb.read(DOEPCTL0) & EPENA and self.usb.read(DOEPTSIZ0) & 0x7f == 64:
                    self.usb.out((b"\x01\x02\x71\x09" + BACK).ljust(64, b"\0"))
                    self.out_at = self.cycle(cpu)
            elif self.usb.in_ready():
                check(self.usb.take_in() == b"", "Stop SET_REPORT did not return status ZLP")
                self.ack_at = self.cycle(cpu)
                self.ack_sector = len(self.sd.sectors)


def verify_cadence(image, sd_us, stop, cd, *, grouped=False):
    board = CadenceBoard(image, sd_us, stop)
    live, track_row, model, _, last_lba = open_track(board, CD_AUDIO if cd else CADENCE, files=cd, grouped=grouped)
    board.wait(lambda: model.done, "cadence playback teardown", steps=100_000, instructions=8192)
    watermark = len(board.cpu.mem_read(TOP - PAGE, PAGE).lstrip(b"\xa5"))
    used = max(TOP - board.lowest_sp, watermark)
    print(f"Cadence at {sd_us} us CMD17 data delay: max service gap {board.max_gap} modeled "
          f"cycles ({board.max_gap / 48:.1f} us) at LBA {board.gap_at}, "
          f"max {board.max_instruction_gap} instructions between polls, "
          f"{board.empty_count} FIFO deadline breaches, stack={used}/{PAGE}", flush=True)
    if board.first_empty is not None:
        gap, level, frames, lba, pc = board.first_empty
        print(f"First FIFO deadline breach: {gap} cycles with {level} TX words, "
              f"after {frames} PCM frames at LBA {lba}, PC {pc:#010x}", flush=True)
    words = model.tx_words
    start = model.first_pcm
    samples = cd_output() if cd else ((left >> 8, right >> 8) for left, right in cadence_frames())
    if stop:
        expected = list(expected_slots(samples))
        check(board.out_at is not None and board.ack_at is not None,
              "Stop injected during active refill was not acknowledged")
        status = board.control(0xA1, 1, 0x0300, length=64)
        check(status == b"\x01\x82\x71\x09".ljust(64, b"\0"), "unexpected Live Stop reply")
        first_difference = next((i for i, (word, sample) in enumerate(zip(words[start:], expected))
                                 if word != sample), min(len(words) - start, len(expected)))
        check(0 < first_difference < len(expected) - 128 and last_lba not in board.sd.sectors,
              "Stop did not truncate playback during active refill")
        latency = board.ack_at - board.out_at
        print(f"Stop OUT to EP0 status: {latency} modeled cycles ({latency / 48000:.2f} ms), "
              f"{board.ack_sector - board.stop_sector} later CMD17s, "
              f"{first_difference // 2} exact source frames before release", flush=True)
    pcm = live.exchange(18, 0x92)
    check(pcm[:4] == b"PCM1", "missing PCM diagnostics after cadence run")
    sent, total, minimum, media_error, refill_us, codec_error, pcm_error, timed = struct.unpack_from(
        "<8I", pcm, 4)
    print(f"PCM1: {sent}/{total} frames, minimum {minimum} TX words, "
          f"refill max {refill_us} modeled us, media/codec/PCM errors "
          f"{media_error}/{codec_error}/{pcm_error}, timed shutdown {timed}", flush=True)
    if grouped:
        reserve, low, decode, sector = struct.unpack_from("<HHII", pcm, 48)
        print(f"PCM reserve {reserve} frames, minimum {low}, longest FLAC frame "
              f"{decode} us, longest SD sector {sector} us", flush=True)
    check(0 < board.max_gap < FIFO_CYCLES and not board.empty_count,
          f"modeled FIFO deadline missed ({FIFO_CYCLES} cycles at full capacity)")
    if not stop:
        verify_pcm(words, start, samples)
        frames = (CD_FRAMES * 160 + 146) // 147 if cd else CADENCE_FRAMES
        check(sent == total == frames, "unexpected PCM1 source or output frame count")
        print(f"{frames} exact stereo frames through EOF", flush=True)
    check(not (media_error or codec_error or pcm_error), "cadence run reported an audio fault")
    check(0 < used < PAGE and not board.reset_writes and not board.sd.fifo and not board.sd.raw,
          "cadence replay left an incomplete transfer or exceeded its stack")
    wait_frame(live, "PULSE.FLAC restored after cadence test", track_row)
    if stop:
        check(latency <= 480_000, "Stop report exceeded the 10 ms modeled dispatch budget")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path, help="linked Thumb menu ELF with FLAC support")
    parser.add_argument("--profile", choices=FLAC_PROFILES, default="menu96-flac")
    parser.add_argument("--cadence", action="store_true", help="run the opt-in timing probe")
    parser.add_argument("--cd", action="store_true", help="use sustained compressed 44.1 kHz PCM16")
    parser.add_argument("--stop-during-decode", action="store_true", help="inject EP0 Back during refill")
    parser.add_argument("--sd-us", type=int, default=0, help="CMD17 data delay during the cadence run")
    args = parser.parse_args()
    if args.sd_us < 0 or (args.cd or args.sd_us or args.stop_during_decode) and not args.cadence:
        parser.error("--cd, --sd-us and --stop-during-decode require --cadence and nonnegative delay")
    try:
        image = load_image(args.elf, profile=args.profile)
        grouped = args.profile == PLAYER_PROFILE
        if args.cadence:
            verify_cadence(image, args.sd_us, args.stop_during_decode, args.cd, grouped=grouped)
        else:
            verify(image, grouped=grouped)
    except (ELFError, OSError, ValueError) as error:
        raise SystemExit(f"verification failed: {error}") from error


if __name__ == "__main__":
    main()
