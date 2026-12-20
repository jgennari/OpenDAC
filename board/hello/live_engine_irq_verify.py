"""Exercise the linked engine, CAL and polled USB with paced DMA IRQ delivery."""
import argparse
from collections import deque
from hashlib import sha256
from pathlib import Path
import re
import struct
import subprocess
from tempfile import TemporaryDirectory

from elftools.elf.elffile import ELFFile
from unicorn import UC_ERR_INSN_INVALID, UC_HOOK_BLOCK, UC_HOOK_CODE, UC_MEM_READ, UC_PROT_EXEC, UC_PROT_READ, UcError
from unicorn.arm_const import (
    UC_ARM_REG_CONTROL, UC_ARM_REG_IPSR, UC_ARM_REG_LR, UC_ARM_REG_MSP,
    UC_ARM_REG_PC, UC_ARM_REG_PRIMASK, UC_ARM_REG_PSP, UC_ARM_REG_R0, UC_ARM_REG_R1,
    UC_ARM_REG_R2, UC_ARM_REG_R3, UC_ARM_REG_R12, UC_ARM_REG_SP, UC_ARM_REG_XPSR,
)

from ack_verify import CODEC_DATA, PINS, SDA
from live_dma_verify import (
    BANK, CH5, CLR, CONFIG, CTL, DMAC1, DMACR, ENABLE, FIFO, INTSR, LINK, RAW_BLOCK, RAW_ERR, XFER,
)
from live_engine_play_verify import Codec, MUTE_DATA, MUTE_DIR, PlaybackBoard
from live_engine_verify import ROUTE_GATES, SAVED_ROUTE, EngineBoard, EngineSd, browse
from live_flac_verify import lfn_slot
from live_native_verify import (
    CAL_BIT, CAL_CLOCKS, CAL_RESET, DIGITAL, GRF_INTER, HIGH, HIGH_SIZE, IDLE_CLOCKS,
    INITIAL_GRF_INTER, Cal, linked_mirror, status, synthesize,
)
from live_sd_verify import DTO, FAT_LBA, READ_SINGLE, RX_REQUEST, fixture, library_rows, wait_frame
from live_verify import CURRENT, IMAGE, PAGE, PLAYER_PROFILE, TOP, check, load_image, nano
from live_wav_verify import BACK, PLAY

IRQ = 1 << 6
VECTOR = 22
ISER, ICER, ISPR, ICPR, IABR = 0xE000E100, 0xE000E180, 0xE000E200, 0xE000E280, 0xE000E300
MASK_TFR, MASK_ERR = DMAC1 + 0x310, DMAC1 + 0x330
RAW_TFR = DMAC1 + 0x2C0
CH_CFG = BANK + 0x40
SUSPEND, FIFO_EMPTY = 1 << 8, 1 << 9
RETURN = 0x0fff0000  # Hooked exception-return sentinel; no firmware executes here.
FRAME = 480
HZ = 48_000_000
ITSTATE = 0x0600FC00
CAL_STATUS = 0x500100E4
CODEC_IRQ = b"NTC1\x02\x00" + bytes(54)
POWER, MUTE = 0x020000, 0x090003


class OutputCodec(Codec):
    def __init__(self, board, fault):
        super().__init__()
        self.board = board
        self.fault = fault
        self.events = []

    def edge(self, old, new):
        # Observe accepted register writes at STOP, including repeated mute.
        write = self.active and old & PINS == SDA and new & PINS == 0
        register = int.from_bytes(self.packet[1:4], "big") if write and len(self.packet) == 6 else None
        bad_read = (self.fault == "unmute" and self.selected == MUTE
                    and self.registers[MUTE] == 0xac and self.packet[:1] == b"\x67")
        if bad_read:
            self.registers[MUTE] = 0xad
        super().edge(old, new)
        if bad_read:
            self.registers[MUTE] = 0xac
        if register is None:
            return
        value = self.registers[register]
        board = self.board
        self.events.append((register, value, board.cycle, len(board.wire), len(board.arms)))
        if register == MUTE and value == 0xac:
            check(board.running and not board.ever_underrun and not any(board.wire)
                  and not any(board.queue), "codec unmuted without continuous startup silence")
            check(board.gpio[MUTE_DATA] & board.gpio[MUTE_DIR] & 16
                  and self.registers[POWER] == 0xa6
                  and self.registers[0x090001] == self.registers[0x090002] == 0x24,
                  "codec unmuted before HP and checked gain setup")

    def verify_shutdown(self, failed_unmute):
        events = self.events
        unmute = next(i for i, e in enumerate(events) if e[:2] == (MUTE, 0xac))
        mute = next(i for i in range(unmute + 1, len(events)) if events[i][:2] == (MUTE, 0xab))
        hp_down = next(e for e in events[mute:] if e[:2] == (POWER, 0xb6))
        asp_down = next(e for e in events[mute:] if e[:2] == (POWER, 0xf6))
        stop = next(e for e in events[unmute:] if e[:2] == (0x080046, 0x21))
        guard_mute = next(e for e in events[mute:] if e[:2] == (MUTE, 0xab) and e[2] >= stop[2])
        check(hp_down[2] - guard_mute[2] >= HZ * 150 // 1000
              and asp_down[2] - hp_down[2] >= HZ // 10,
              "codec shutdown skipped a required guard")
        check(not any(self.board.wire[guard_mute[3]:asp_down[3]])
              and asp_down[4] > hp_down[4] > guard_mute[4],
              "IRQ did not sustain silence throughout HP shutdown")
        check(self.registers[POWER] == 0xfe and self.registers[MUTE] == 0xab
              and not self.board.gpio[MUTE_DATA] & 16, "codec released without mute and rail low")
        if failed_unmute:
            check(not any(self.board.wire) and events[mute][2] - events[unmute][2] < HZ // 50,
                  "failed unmute did not promptly return to silence and mute")

CAL_TICKS_PER_CORE_A_TICK = 4
CAL_SLICE_CORE_A_TICKS = 2400


def witness_split(elf):
    """Find the linked BPL guarding the DMACR request bit and RAW_BLOCK load."""
    with elf.open("rb") as source:
        symbols = ELFFile(source).get_section_by_name(".symtab")
        symbol, = (sym.name for sym in symbols.iter_symbols() if "14rolling_retire" in sym.name)
    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
    objdump, = sysroot.glob("lib/rustlib/*/bin/llvm-objdump")
    text = subprocess.check_output(
        [objdump, "-d", f"--disassemble-symbols={symbol}", elf], text=True)
    instructions = re.findall(r"^\s*([0-9a-f]+):.*?\t([a-z.]+)\t([^\n]+)", text, re.MULTILINE)
    slots = 0
    splits = []
    for i, (address, mnemonic, operands) in enumerate(instructions):
        if mnemonic in ("bpl", "bpl.w") and i and i + 2 < len(instructions):
            prev, load, check_block = instructions[i - 1], instructions[i + 1], instructions[i + 2]
            if (prev[1] == "lsls" and prev[2].endswith("#0x17")
                    and load[1] == "ldr.w" and load[2].endswith("#0x110]")
                    and check_block[1] == "lsls" and check_block[2].endswith("#0x1a")):
                check(slots == 0, "DMACR branch unexpectedly inside an IT block")
                splits.append(int(address, 16))
        if re.fullmatch(r"it[te]{0,3}", mnemonic):
            slots = len(mnemonic) - 1
        elif slots:
            slots -= 1
    split, = splits
    return split


def disk_for(path, name):
    audio = path.read_bytes()
    count = (len(audio) + 511) // 512
    fat_sectors = max(512, (count + 3 + 127) // 128)
    root = FAT_LBA + fat_sectors
    disk = fixture()
    boot = bytearray(disk[0])
    struct.pack_into("<II", boot, 32, root + max(65_525, count + 1), fat_sectors)
    disk[0] = bytes(boot)
    alias = b"PULSE~1 FLA"
    record = lfn_slot(f"{name}.FLAC", alias)
    record += struct.pack("<11sB14xHI", alias, 0x20, 3, len(audio))
    disk[root] = record.ljust(512, b"\0")
    fat = disk[FAT_LBA][:12] + struct.pack(f"<{count}I", *range(4, count + 3), 0x0fffffff)
    for i in range(0, len(fat), 512):
        disk[FAT_LBA + i // 512] = fat[i:i + 512].ljust(512, b"\0")
    for sector, i in enumerate(range(0, len(audio), 512)):
        disk[root + 1 + sector] = audio[i:i + 512].ljust(512, b"\0")
    header, = struct.unpack_from(">Q", audio, 18)
    return disk, header >> 44, header & ((1 << 36) - 1)


class PacedSd(EngineSd):
    def __init__(self, startup, board):
        super().__init__(startup)
        self.board = board
        self.pending = deque()
        self.word_at = 0

    def reset_transfer(self):
        super().reset_transfer()
        self.pending.clear()
        self.word_at = 0

    def command(self, value):
        check(not self.pending, "new command before preceding SD payload")
        super().command(value)
        if value == READ_SINGLE and self.clock_updates[-1:] == [(1, 0)]:
            self.pending.extend(self.fifo)
            self.fifo.clear()
            self.raw &= ~(DTO | RX_REQUEST)
            # One-bit SDMMC data at 24 MHz; allow 64 card clocks for
            # response/start, then one 32-bit FIFO word per 64 Core A ticks.
            self.word_at = self.board.cycle + 128 + 64

    def read(self, address):
        now = self.board.cycle
        while self.pending and len(self.fifo) < 32 and now >= self.word_at:
            self.fifo.append(self.pending.popleft())
            self.word_at += 64
        if self.pending and len(self.fifo) == 32:
            self.word_at = max(self.word_at, now + 64)
        if self.fifo:
            self.raw |= RX_REQUEST
        if not self.pending and self.word_at:
            self.raw |= DTO
            self.word_at = 0
        return super().read(address)


class PacedCal(Cal):
    def __init__(self, image, arm, mirror, board):
        super().__init__(image, arm, mirror)
        self.board = board
        self.last = None
        self.sliced_core_a_ticks = 0
        self.stall_slices = 0

    def pace(self, arm):
        now = self.board.cycle
        if self.last is None:
            self.last = now
            return
        elapsed = now - self.last
        if elapsed < CAL_SLICE_CORE_A_TICKS:
            return
        # Core A and TX share the 48 MHz timeline. The 192 MHz CAL
        # schedule assumes two CAL cycles per Thumb halfword. Keep this
        # clock running during virtual foreground stalls and IRQ service.
        self.last = now
        self.sliced_core_a_ticks += elapsed
        self.stall_slices += self.board.stall_until > now
        quantum = elapsed * CAL_TICKS_PER_CORE_A_TICK // self.board.cal_cpi
        self.cpu.mem_write(HIGH, bytes(arm.mem_read(HIGH, HIGH_SIZE)))
        self.cpu.emu_start(self.entry, self.fault, count=quantum)
        pc = self.cpu.reg_read(UC_ARM_REG_PC)
        check(pc != self.fault, "CAL entered its fault handler")
        self.entry = pc | 1
        arm.mem_write(HIGH, bytes(self.cpu.mem_read(HIGH, HIGH_SIZE)))


class IrqBoard(PlaybackBoard):
    def __init__(self, image, mirror, path, name, fault, thread_bounds, split, cal_cpi, paced_sd,
                 stop_fifo_low=False, codec_irq=False):
        # Reuse the linked CAL, SD and GPIO-I²C models. Supply the whole FAT
        # image directly because 01 Here exceeds the small fixture geometry.
        super().__init__(image, mirror)
        self.sd.disk, self.rate, self.total = disk_for(path, name)
        if paced_sd:
            self.sd = PacedSd(self.sd, self)
        self.cal_cpi = cal_cpi
        self.regs.update(dict.fromkeys((ISER, ICPR, ISPR, IABR, MASK_TFR, MASK_ERR, 0xE000E004), 0))
        self.wire = []
        self.queue = deque()
        self.arms = []
        self.acceptance = []
        self.terminal_to_arm = []
        self.rearm_fifo = []
        self.entry_latency = []
        self.rearm_latency = []
        self.beat_latency = []
        self.demand_latency = []
        self.fifo_margins = []
        self.rearm_sample = None
        self.demand_at = None
        self.irq_entered = None
        self.terminal = None
        self.words_announced = 0
        self.descriptors = 0
        self.arm_words = 0
        self.tick_phase = 0
        self.offset = 0
        self.link = None
        self.saved = None
        self.delivery = None
        self.running = False
        self.cal_paced = False
        self.cycle = 0
        self.fault_mode = fault
        self.loss_cycle = None
        self.loss_arms = None
        if codec_irq:
            self.codec = OutputCodec(self, fault)
        self.stop_fifo_low = stop_fifo_low
        self.stop_active_words = None
        self.stop_suspended = False
        self.stop_terminal = False
        self.stalls = 0
        self.stall_until = 0
        self.ever_underrun = False
        self.irq_peak = 0
        self.psp_peak = 0
        self.thread_bottom, self.thread_top = thread_bounds
        self.psp_selected = False
        self.first_witness = []
        self.stack.thread_stack = self.stack_bounds
        self.cpu.mem_map(self.thread_bottom, self.thread_top - self.thread_bottom)
        self.cpu.mem_map(RETURN, PAGE, UC_PROT_READ | UC_PROT_EXEC)
        self.cpu.mem_write(RETURN, b"\x00\xbf")
        self.cpu.hook_add(UC_HOOK_CODE, self.pace_and_deliver)
        self.boot_hook = self.cpu.hook_add(UC_HOOK_BLOCK, self.boot_slice)
        self.split = split
        self.split_count = 0
        if split is not None:
            self.cpu.hook_add(UC_HOOK_CODE, self.split_stale_it, begin=split, end=split)

    def split_stale_it(self, cpu, *_):
        if cpu.reg_read(UC_ARM_REG_XPSR) & ITSTATE:
            self.delivery = "split"
            cpu.emu_stop()

    def stack_bounds(self, cpu, sp):
        if not self.psp_selected and sp == self.thread_top:
            check(cpu.reg_read(UC_ARM_REG_CONTROL) == 2
                  and cpu.reg_read(UC_ARM_REG_IPSR) == 0
                  and cpu.reg_read(UC_ARM_REG_MSP) == TOP,
                  "Reset did not select privileged PSP Thread mode")
            self.psp_selected = True
        if self.psp_selected and self.saved is None:
            return "PSP", self.thread_bottom, self.thread_top
        return "MSP", TOP - PAGE, TOP

    def guard_stack(self, cpu, address, size, user):
        self.stack.check_sp(cpu, address, size, user)

    def boot_slice(self, cpu, *_):
        if self.menu_started:
            cpu.hook_del(self.boot_hook)
            cpu.emu_stop()

    def pace_and_deliver(self, cpu, pc, *_):
        if not self.running and self.saved is None:
            return
        if self.saved is not None:
            check(cpu.reg_read(UC_ARM_REG_IPSR) == VECTOR and
                  cpu.reg_read(UC_ARM_REG_PSP) == self.frame_sp, "wrong exception stack")
            self.irq_peak = max(self.irq_peak, TOP - cpu.reg_read(UC_ARM_REG_SP))
        self.cycle += 2
        if self.cycle % 32 == 0:
            self.advance()
        if pc == RETURN and self.saved is not None:
            self.delivery = "return"
            cpu.emu_stop()
            return
        if (self.saved is None and self.stall_until > self.cycle
                and not self.irq_pending()):
            while self.cycle < self.stall_until and not self.irq_pending():
                self.cycle += 32
                self.advance()
        if (self.saved is None and self.irq_pending()
                and not cpu.reg_read(UC_ARM_REG_PRIMASK)
                and cpu.reg_read(UC_ARM_REG_XPSR) & ITSTATE == 0):
            self.delivery = "entry"
            cpu.emu_stop()

    def latch_level(self):
        level = (self.regs.get(RAW_TFR, 0) & self.regs[MASK_TFR]
                 or self.regs.get(RAW_ERR, 0) & self.regs[MASK_ERR])
        if level and not self.regs[IABR]:
            self.regs[ISPR] |= IRQ

    def irq_pending(self):
        self.latch_level()
        if self.fault_mode == "late" and len(self.arms) == 7 and self.fifo >= 8:
            return False
        return bool(self.regs[ISER] & self.regs[ISPR] & IRQ)

    def wait(self, condition, description, *, steps=2000, instructions=2048):
        if isinstance(self.codec, OutputCodec) and description.startswith("EP0"):
            # The existing audible lifecycle services TX during synchronous
            # I²C and the 250 ms HP guards. EP0 is polled after they return.
            steps = max(steps, 8192)
        for _ in range(steps):
            if self.saved is None and condition():
                return
            try:
                self.cpu.emu_start(self.entry, self.fault - 1,
                                   count=2048 if self.saved is not None else instructions)
            except UcError as error:
                hint = self.cpu.reg_read(UC_ARM_REG_PC) - 2
                if (error.errno != UC_ERR_INSN_INVALID or hint < IMAGE
                        or self.cpu.mem_read(hint, 2) != b"\x10\xbf"):
                    raise ValueError(f"{description}: PC {hint + 2:#x}, IRQ {self.delivery}") from error
                self.cpu.mem_write(hint, b"\x00\xbf")
                self.cpu.ctl_remove_cache(hint, hint + 2)
            pc = self.cpu.reg_read(UC_ARM_REG_PC)
            check(pc != self.fault - 1, f"{description}: fault handler")
            if self.saved is not None:
                check(self.delivery in ("return", "split"), f"{description}: IRQ did not return, PC {pc:#x}")
            if self.delivery == "split":
                # Unicorn 2.1.4 carries ITSTATE through a hooked, unconditional
                # branch at a translated block edge. Leave NZCV and IPSR alone,
                # invalidate that translation and restart at the linked BPL.
                check(pc == self.split, f"unexpected translation split at {pc:#x}")
                self.cpu.reg_write(UC_ARM_REG_XPSR, self.cpu.reg_read(UC_ARM_REG_XPSR) & ~ITSTATE)
                self.cpu.ctl_remove_cache(pc, pc + 2)
                self.split_count += 1
                self.entry = pc | 1
            elif self.delivery == "entry":
                self.saved = self.cpu.context_save()
                self.regs[ISPR] &= ~IRQ
                self.regs[IABR] |= IRQ
                self.cycle += 12
                self.irq_entered = self.cycle
                if self.terminal is not None:
                    self.entry_latency.append(self.irq_entered - self.terminal)
                sp = self.cpu.reg_read(UC_ARM_REG_PSP)
                check(self.cpu.reg_read(UC_ARM_REG_CONTROL) == 2
                      and self.cpu.reg_read(UC_ARM_REG_IPSR) == 0
                      and self.cpu.reg_read(UC_ARM_REG_MSP) == TOP
                      and self.cpu.reg_read(UC_ARM_REG_SP) == sp,
                      "IRQ did not interrupt privileged PSP Thread mode")
                # Model the basic Cortex-M3 exception frame with STKALIGN
                # enabled. The handler gets MSP with the frame left on PSP.
                self.frame_sp = (sp & ~7) - 32
                check(self.thread_bottom < self.frame_sp < self.thread_top, "PSP frame overflow")
                self.psp_peak = max(self.psp_peak, self.thread_top - self.frame_sp)
                frame = [self.cpu.reg_read(reg) for reg in (
                    UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3,
                    UC_ARM_REG_R12, UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_XPSR,
                )]
                frame[-1] |= (sp & 4) << 7
                self.frame = struct.pack("<8I", *frame)
                self.cpu.mem_write(self.frame_sp, self.frame)
                self.thread_sp = sp
                self.cpu.reg_write(UC_ARM_REG_PSP, self.frame_sp)
                self.cpu.reg_write(UC_ARM_REG_IPSR, VECTOR)
                self.cpu.reg_write(UC_ARM_REG_LR, RETURN | 1)
                self.entry, = struct.unpack("<I", self.cpu.mem_read(IMAGE + VECTOR * 4, 4))
                check(self.entry & 1 and self.entry != self.fault, "missing real IRQ vector")
            elif self.delivery == "return":
                check(self.cpu.reg_read(UC_ARM_REG_SP) == TOP
                      and self.cpu.mem_read(self.frame_sp, len(self.frame)) == self.frame,
                      "IRQ returned with a damaged stack")
                self.cpu.context_restore(self.saved)
                check(self.cpu.reg_read(UC_ARM_REG_SP) == self.thread_sp
                      and self.cpu.reg_read(UC_ARM_REG_IPSR) == 0,
                      "exception return did not restore Thread PSP")
                self.saved = None
                self.regs[IABR] &= ~IRQ
                self.latch_level()
                self.entry = self.cpu.reg_read(UC_ARM_REG_PC) | 1
            else:
                self.entry = pc | 1
            self.delivery = None
        check(self.saved is None and condition(), f"{description}: timed out at {self.entry:#x}")

    def fetch(self, address):
        check(0x03010000 <= address <= 0x0301798c - 24 and address % 4 == 0,
              f"LLI outside stream scratch: {address:#x}")
        source, dest, link, control, count, done = struct.unpack("<6I", self.cpu.mem_read(address, 24))
        check(dest == XFER + 8 and control == CTL | (LINK if link else 0)
              and 0 < count <= 960 and count % 2 == 0 and done == 0
              and 0x03010000 <= source <= 0x0301798c - 4 * count,
              "invalid LLI at submission")
        self.descriptors += 1
        check(self.descriptors <= 4, "linked loop")
        self.link = address
        self.offset, self.remaining = source, count
        self.arm_words += count
        self.regs[BANK + 0x10] = link
        self.regs[BANK + 0x1C] = count

    def advance(self):
        if self.cal_paced and self.cal is not None and not self.regs[CAL_RESET] & CAL_BIT:
            self.cal.pace(self.cpu)
        if self.running:
            self.tick_phase += self.rate * 2 * 32
            if self.tick_phase >= HZ:
                self.tick_phase -= HZ
                if self.queue:
                    self.wire.append(self.queue.popleft())
                    self.fifo -= 1
                else:
                    self.underrun = 2
                    self.ever_underrun = True
        if (self.fault_mode == "stuck" and self.loss_cycle is None
                and self.regs.get(ENABLE) and self.arm_words == 6 * FRAME
                and self.codec.registers[MUTE] == 0xac and self.wire and self.wire[-1]):
            self.loss_cycle = self.cycle
            self.loss_arms = len(self.arms)
            self.regs[RAW_ERR] = CH5
        if self.loss_cycle is not None:
            return
        if self.terminal is not None and self.fifo <= 16 and self.demand_at is None:
            self.demand_at = self.cycle
        if (not self.regs.get(ENABLE) or not self.regs[DMACR] & 0x100 or self.fifo > 16
                or self.regs[CH_CFG] & SUSPEND):
            return
        if self.terminal is not None:
            self.acceptance.append(self.cycle - self.terminal)
            self.beat_latency.append(self.cycle - self.arms[-1])
            self.demand_latency.append(self.cycle - self.demand_at)
            sample, words = self.rearm_sample
            self.fifo_margins.append((words - 1) * HZ // (2 * self.rate) - (self.cycle - sample))
            self.terminal = None
            self.rearm_sample = None
        count = min(8, self.remaining)
        self.queue.extend(struct.unpack(f"<{count}I", self.cpu.mem_read(self.offset, 4 * count)))
        self.fifo += count
        self.offset += count * 4
        self.remaining -= count
        if self.remaining:
            return
        words = self.regs[BANK + 0x1C]
        self.cpu.mem_write(self.link + 16, struct.pack("<I", words | 1 << 12))
        self.regs[RAW_BLOCK] = CH5
        nxt = self.regs[BANK + 0x10]
        if nxt:
            self.fetch(nxt)
            return
        self.regs[BANK] = self.offset
        self.regs[ENABLE] = 0
        self.regs[RAW_TFR] = CH5
        if self.stop_active_words is not None:
            self.stop_terminal = True
        self.terminal = self.cycle
        self.demand_at = self.cycle if self.fifo <= 16 else None
        self.words_announced += self.arm_words
        if self.fault_mode == "witness" and len(self.arms) == 7:
            self.regs[BANK + 0x1C] -= 2
        if self.arm_words == FRAME * 2 * 3:
            self.stalls += 1
            self.stall_until = self.cycle + 600 * 48

    def peripheral_write(self, address, value):
        if address == ISER:
            check(value == IRQ, "unrelated NVIC enable")
            self.regs[ISER] |= value
        elif address == ICER:
            check(value == IRQ, "unrelated NVIC disable")
            if self.stop_fifo_low and self.running and self.regs[ENABLE] & CH5:
                check(self.regs[BANK + 0x10] == 0
                      and not any(self.cpu.mem_read(self.offset, self.remaining * 4)),
                      "shutdown disarmed an active arm containing source PCM")
                self.stop_active_words = self.remaining
            self.regs[ISER] &= ~value
        elif address == ICPR:
            check(value == IRQ, "unrelated NVIC pending clear")
            self.regs[ISPR] &= ~value
            self.latch_level()
        elif address in (MASK_TFR, MASK_ERR):
            check(value in (CH5 << 8, CH5 << 8 | CH5), "unrelated DMAC mask")
            if self.fault_mode == "irq-readback" and address == MASK_ERR and value & CH5:
                return
            self.regs[address] = value & CH5
        elif address == ENABLE:
            if value & CH5:
                check(value == CH5 << 8 | CH5 and not self.regs.get(ENABLE)
                      and self.regs[CONFIG] == 1 and self.regs[BANK + 0x40] == 0x840
                      and self.regs[BANK + 0x18] == CTL | LINK and self.regs[BANK + 0x1C] == 2,
                      "invalid DMA arm")
                if self.arms:
                    check(self.saved is not None and self.fifo >= 8, "foreground or late rearm")
                    self.rearm_latency.append(self.cycle - self.irq_entered)
                    self.terminal_to_arm.append(self.cycle - self.terminal)
                    self.rearm_fifo.append(self.fifo)
                self.arms.append(self.cycle)
                self.descriptors = self.arm_words = 0
                self.fetch(self.regs[BANK + 0x10])
                self.regs[ENABLE] = CH5
            else:
                check(value == CH5 << 8, "unrelated DMA channel write")
                self.regs[ENABLE] = 0
        elif address == XFER:
            check(not value or self.fifo >= 8, "unprimed TX start")
            self.running = bool(value)
            if self.running:
                self.cal_paced = True
            self.regs[XFER] = value
        elif address == CH_CFG:
            if (self.stop_active_words is not None and self.regs.get(ENABLE, 0) & CH5
                    and value & SUSPEND):
                self.stop_suspended = True
            super().peripheral_write(address, value)
        elif address == CLR:
            self.queue.clear()
            super().peripheral_write(address, value)
        elif address == XFER + 8:
            check(self.fifo < 32 and value == 0, "invalid fault-silence write")
            self.queue.append(0)
            self.fifo += 1
        else:
            super().peripheral_write(address, value)

    def access(self, cpu, kind, address, size, value, user):
        if not self.native:
            return EngineBoard.access(self, cpu, kind, address, size, value, user)
        reading = kind == UC_MEM_READ
        if reading and self.saved is not None and len(self.arms) == 1 and len(self.first_witness) < 128:
            if address in (RAW_TFR, RAW_BLOCK, RAW_ERR, ENABLE, BANK, BANK + 0x10,
                           BANK + 0x1C, BANK + 0x40, DMACR, XFER, FIFO, INTSR):
                self.first_witness.append((hex(address), hex(self.regs.get(address, self.fifo if address == FIFO else 0))))
        if address == CURRENT and reading:
            if self.cycle == 0:
                self.cycle = self.ticks * 19200
            if not self.running:
                self.cycle += 64 if self.arms else 19200
                self.advance()
            self.ticks += 1
            value = -self.cycle & 0xffffff
        elif address in (ISER, ICER, ISPR, ICPR, IABR, 0xE000E004, 0xE000ED04):
            if not reading:
                self.peripheral_write(address, value)
                return
            self.latch_level()
            value = self.regs.get(address, 0)
        elif address == CAL_STATUS and reading and self.cal_paced:
            # Do not advance Core B as a side effect of a foreground poll.
            value = self.regs.get(address, 0)
        elif address == CAL_RESET and not reading:
            before = self.regs[CAL_RESET]
            super().access(cpu, kind, address, size, value, user)
            if before & CAL_BIT and not self.regs[CAL_RESET] & CAL_BIT:
                self.cal = PacedCal(self.image, cpu, self.mirror, self)
            return
        elif DMAC1 <= address < DMAC1 + PAGE or FIFO <= address <= XFER + 8:
            if not reading:
                self.peripheral_write(address, value)
                return
            value = self.regs.get(address, 0)
            if address == FIFO:
                value = self.fifo
                if self.saved is not None and self.terminal is not None:
                    self.rearm_sample = (self.cycle, value)
            elif address == INTSR:
                value = self.underrun
            elif (address == CH_CFG and value & SUSPEND and not self.stop_suspended
                  and self.loss_cycle is None):
                value |= FIFO_EMPTY
        else:
            # The inherited polled fixture asserts PRIMASK only in its
            # Python callback. Keep exception delivery in pace_and_deliver.
            primask = cpu.reg_read(UC_ARM_REG_PRIMASK)
            cpu.reg_write(UC_ARM_REG_PRIMASK, 1)
            try:
                return super().access(cpu, kind, address, size, value, user)
            finally:
                cpu.reg_write(UC_ARM_REG_PRIMASK, primask)
        cpu.mem_write(address, struct.pack("<I", value))


def replay(elf, path, *, stop_frames=0, fault=None, cal_cpi=2, paced_sd=False,
           stop_fifo_low=False, codec_irq=False, restart=False, profile=PLAYER_PROFILE):
    name = "01 Here" if stop_frames and not restart else "PULSE"
    split = witness_split(elf)
    print(f"Linked DMACR branch outside IT at {split:#010x}", flush=True)
    with elf.open("rb") as source:
        symbols = ELFFile(source).get_section_by_name(".symtab")
        thread_bounds = tuple(symbols.get_symbol_by_name(name)[0]["st_value"] for name in
                              ("__engine_psp_floor", "__engine_psp_top"))
    board = IrqBoard(load_image(elf, profile=profile), linked_mirror(elf),
                     path, name, fault, thread_bounds, split, cal_cpi, paced_sd, stop_fifo_low,
                     codec_irq)
    live = browse(board, name.upper(), "FLAC", check_output_modes=codec_irq)
    if codec_irq:
        check(live.exchange(0x15, 0x95, b"\x02") == CODEC_IRQ, "mode 2 opt-in rejected")
    print(f"{name} selected via linked menu", flush=True)
    board.phase = "Play"
    live.input(PLAY)
    print(f"after Play command: {status(live)}, phase={board.phase}", flush=True)

    board.wait(lambda: board.running or board.phase == "cleanup", "TX startup", steps=2048, instructions=4096)
    print(f"TX started={board.running}; phase={board.phase}", flush=True)
    if codec_irq:
        check(live.exchange(0x15, 0x95, b"\x01") == b"NTC1\x02\x01" + bytes(54),
              "active output mode was writable")
    sent_back = False
    for _ in range(96):
        target = board.cycle + (HZ // 100 if restart else HZ // 20)
        board.wait(lambda: board.cycle >= target or board.phase == "cleanup", "paced playback", steps=2048, instructions=4096)
        result = status(live)
        if result[0] in (4, 5, 6):
            break
        if stop_frames and result[2] >= stop_frames:
            check(result[0] == 2 and board.running, "track reached Stop threshold outside playback")
            sent_back = True
            live.input(BACK)
            for _ in range(48 if codec_irq else 16):
                # USB transactions alone do not guarantee time for a DMA
                # bank boundary, the silent tail and storage retirement.
                target = board.cycle + HZ // 100
                board.wait(lambda: not board.running or board.cycle >= target,
                           "paced Stop", steps=2048, instructions=4096)
                result = status(live)
                if result[0] in (4, 5, 6):
                    break
            break
    print(f"{board.rate} NTV1 {result}, arms {len(board.arms)}, stalls {board.stalls}, "
          f"IRQ MSP peak {board.irq_peak}/{PAGE} B, "
          f"PSP incl exception frame {board.psp_peak}/{board.thread_top - board.thread_bottom} B, "
          f"{board.stack.report()}", flush=True)
    if stop_fifo_low:
        # The device reported halt gate 3. Exercise an active silent arm
        # whose FIFO_EMPTY stays low if software suspends it. Unsuspended
        # DMA still progresses to its normal, FIFO_EMPTY-low terminal.
        print(f"Stop: active words at disarm={board.stop_active_words}, "
              f"suspended={board.stop_suspended}, natural terminal={board.stop_terminal}, "
              f"CH_EN={board.regs.get(ENABLE, 0):#x}, "
              f"CFG={board.regs.get(CH_CFG, 0):#x}, RAW_TFR={board.regs.get(RAW_TFR, 0):#x}",
              flush=True)
        check(board.stop_active_words, "Stop coverage missed the active silent arm")
    if fault != "irq-readback":
        check(0 < board.irq_peak < PAGE and
              0 < board.psp_peak < board.thread_top - board.thread_bottom,
              "missing stack measurement or exhausted stack")
    for floor in (TOP - PAGE, board.thread_bottom):
        check(board.cpu.mem_read(floor, 32) == b"\xa5" * 32, "stack paint floor overwritten")
    closed = (not (board.regs[ISER] | board.regs[ISPR] | board.regs[IABR])
              and not (board.regs[MASK_TFR] | board.regs[MASK_ERR])
              and board.cpu.reg_read(UC_ARM_REG_PRIMASK) == 1)
    if fault == "stuck":
        check(board.loss_cycle is not None and result[0] == 6 and result[4] == 24
              and result[9] != 0 and closed and board.running and board.regs[ENABLE] == CH5
              and len(board.arms) == board.loss_arms,
              "stuck audible DMA did not quarantine with ownership retained")
        check(any(e[:2] == (MUTE, 0xab) and 0 < e[2] - board.loss_cycle < HZ // 50
                  for e in board.codec.events) and board.codec.registers[MUTE] == 0xab,
              "transport fault did not promptly attempt mute")
        check(live.exchange(0x15, 0x95, b"\x01") == b"NTC1\x02\x01" + bytes(54),
              "quarantine allowed a mode change")
        return
    if fault == "unmute":
        check(result[0] == 5 and result[2] == 0 and result[4] == 67
              and result[9] == 0 and closed and not board.running and not board.regs[ENABLE],
              "failed unmute did not retire cleanly")
        board.codec.verify_shutdown(failed_unmute=True)
        return
    if fault == "irq-readback":
        check(result[0] == 5 and result[4] == 24 and result[12] == 12
              and len(board.arms) == 1 and not board.irq_peak and closed
              and not board.regs[ENABLE] and not board.running
              and tuple(board.regs[a] for a in CAL_CLOCKS) == IDLE_CLOCKS,
              "partial IRQ enable did not roll back")
        return
    if fault:
        check(result[0] in (5, 6) and result[4] == 24 and len(board.arms) == 7 and closed, str(result))
        if fault == "witness":
            check(result[0] == 6 and board.regs[DMACR] & 0x100 and board.running,
                  "unproved termination released the linked hardware")
        else:
            check(result[0] == 5 and not board.regs[ENABLE] and not board.running,
                  "late IRQ did not retire its proven terminal")
        return
    if result[4]:
        print(f"first terminal bus samples: {board.first_witness}", flush=True)
    check(result[:2] == (4, board.rate) and result[4] == result[6] == result[9] == result[12] == 0,
          str(result))
    if stop_fifo_low:
        check(board.stop_terminal and not board.stop_suspended,
              "Stop did not naturally retire the active silent arm")
    check(result[3] == board.total and (sent_back and stop_frames <= result[2] < board.total
          if stop_frames else result[2] == board.total), "wrong source count")
    check(not board.ever_underrun and board.stalls >= 4 and min(board.fifo_margins) > 0
          and min(board.rearm_fifo) >= 8 and max(board.rearm_latency) <= 25 * 48
          and max(board.demand_latency) <= 25 * 48,
          f"rollover timing: underrun={board.ever_underrun}, "
          f"minimum FIFO margin={min(board.fifo_margins, default=0)} cycles")
    check(board.releases == board.retires == 1 and closed and not board.regs[ENABLE] and not board.running
          and tuple(board.regs[a] for a in CAL_CLOCKS) == IDLE_CLOCKS
          and board.regs[GRF_INTER] == INITIAL_GRF_INTER,
          "cleanup leaked CAL, DMA delivery or clocks")
    restored = {address: board.regs[address] for address in SAVED_ROUTE}
    restored[ROUTE_GATES] &= 0xf
    check(restored == SAVED_ROUTE and board.regs[DMACR] == 0x001f0000
          and not board.fifo and not board.queue, f"TX route or FIFO not restored: {restored!r}")
    if sent_back:
        wait_frame(live, f"{name}.FLAC after Back",
                   lambda frame: library_rows(frame, (name.upper(),)))
    check(not board.sd.fifo and not board.sd.raw and not getattr(board.sd, "pending", ())
          and not board.reset_writes, "cleanup left SD data pending or requested a reset")
    if codec_irq:
        board.codec.verify_shutdown(failed_unmute=False)
        check(result[13] == 1 << 31, "timed HP shutdown was not reported")
    check(live.exchange(0x15, 0x95, b"\xff") == (CODEC_IRQ if codec_irq else DIGITAL)
          and status(live) == result,
          "cleanup left output busy or replaced the terminal report")
    sd = live.exchange(17, 0x91, b"\x01")
    msp, psp = struct.unpack_from("<2I", sd, 52)
    check(sd[:4] == b"SD01" and 0 < msp < PAGE and 0 < psp < board.thread_top - board.thread_bottom,
          f"wrong SD01 stack watermarks: MSP={msp}, PSP={psp}, {sd.hex()}")
    ordinary = live.exchange(17, 0x91)
    check(ordinary[:4] == b"SD01" and struct.unpack_from("<I", ordinary, 40)[0] == 4
          and 0 < struct.unpack_from("<I", ordinary, 56)[0] < board.thread_top - board.thread_bottom,
          "ordinary SD01 mount metrics or foreground watermark changed")
    print(f"SD01 stack high-water: MSP {msp} B, PSP {psp} B", flush=True)
    frames = result[2]
    decoded = subprocess.check_output([
        "ffmpeg", "-v", "error", "-i", str(path), "-af", f"atrim=end_sample={frames}",
        "-f", "s32le", "-acodec", "pcm_s32le", "-",
    ])
    if codec_irq:
        # The menu boots at volume 15. Compare the actual stereo wire words
        # to FFmpeg at that gain with one ramp step per frame starting at zero.
        expected = [(((sample >> 8) * min(i // 2 + 1, 19) >> 7) << 6) & 0xffffffff
                    for i, (sample,) in enumerate(struct.iter_unpack("<i", decoded))]
    else:
        expected = [(sample >> 2) & 0xffffffff for (sample,) in struct.iter_unpack("<i", decoded)]
    begin = next((i for i, w in enumerate(board.wire) if w), len(board.wire)) & ~1
    # The source may initially be digital zero. Find the expected first
    # nonzero and recover the exact stereo start from that offset.
    first = next(i for i, w in enumerate(expected) if w) & ~1
    begin -= first
    end = begin + len(expected)
    check(board.cal.stall_slices > 0, "CAL did not execute during the modeled foreground stalls")
    check(begin >= 0 and board.wire[begin:end] == expected,
          "captured wire words differ from independent FLAC decode")
    check(len(board.wire) >= end + 2 * FRAME and not any(board.wire[end:]),
          "unexpected PCM after reported source credit or too short a silent tail")
    print(f"exact {frames} stereo frames, modeled maxima (µs) "
          f"terminal→entry {max(board.entry_latency) / 48:.2f}, "
          f"terminal→arm {max(board.terminal_to_arm) / 48:.2f}, "
          f"entry→arm {max(board.rearm_latency) / 48:.2f}, "
          f"arm→acceptance {max(board.beat_latency) / 48:.2f}, "
          f"terminal→acceptance {max(board.acceptance) / 48:.2f}, "
          f"request→acceptance {max(board.demand_latency) / 48:.2f}, "
          f"minimum conservative FIFO margin {min(board.fifo_margins) / 48:.2f}; "
          f"{board.split_count} Unicorn translation splits, "
          f"CAL ran {board.cal.stall_slices} slices during foreground stalls", flush=True)
    if restart:
        check_restart(board, live)


def check_restart(board, live):
    # Keep the same CPU, SD, and Live session. The CS43131 returns to
    # reset defaults when WAKE drops. Clear only the replay's capture state.
    check(not board.gpio[CODEC_DATA] & 4, "codec WAKE never dropped before restart")
    board.codec = OutputCodec(board, None)
    board.wire.clear()
    board.arms.clear()
    board.terminal = board.demand_at = board.rearm_sample = None
    board.stop_active_words = None
    board.stop_terminal = board.stop_suspended = board.ever_underrun = board.cal_paced = False
    board.phase = "Play"
    live.input(PLAY)
    board.wait(lambda: board.running, "same-boot TX restart", steps=2048, instructions=4096)
    for _ in range(24):
        target = board.cycle + HZ // 20
        board.wait(lambda: board.cycle >= target or not board.running, "restart playback",
                   steps=2048, instructions=4096)
        result = status(live)
        if result[0] in (4, 5, 6):
            break
    check(result[:5] == (4, board.rate, board.total, board.total, 0)
          and result[6] == result[9] == result[12] == 0
          and result[13] == 1 << 31 and any(board.wire) and not board.ever_underrun
          and board.releases == board.retires == 2 and not board.regs[ENABLE]
          and not board.running and not board.regs[ISER] and not board.regs[ISPR],
          f"same-boot codec IRQ restart did not retire: {result}")
    board.codec.verify_shutdown(failed_unmute=False)
    print(f"same-boot restart passed through EOF: {result}", flush=True)


def add_profile_argument(parser):
    parser.add_argument("--profile", choices=nano.PLAYER_RX_LIMITS, default=PLAYER_PROFILE,
                        help="linked player image profile (default: %(default)s for archived replays)")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    add_profile_argument(parser)
    parser.add_argument("--rate", type=int, choices=(88200, 96000), default=96000)
    parser.add_argument("--here", type=Path)
    parser.add_argument("--stop-frames", type=int, default=20480)
    parser.add_argument("--fault", choices=("witness", "late", "irq-readback", "unmute", "stuck"))
    parser.add_argument("--codec-irq", action="store_true", help="opt in to mode 2 in the offline model")
    parser.add_argument("--restart", action="store_true", help="Back then restart the synthetic clip")
    parser.add_argument("--cal-cpi", type=int, choices=(2, 3), default=2,
                        help="modeled CAL cycles per Thumb halfword")
    parser.add_argument("--paced-sd", action="store_true", help="pace native SD payload at one-bit 24 MHz")
    parser.add_argument("--stop-fifo-low", action="store_true",
                        help="keep FIFO_EMPTY low if shutdown suspends the active silent arm")
    args = parser.parse_args()
    if args.restart and (not args.codec_irq or args.fault or args.here):
        parser.error("--restart requires nominal --codec-irq playback of the synthetic clip")
    if args.fault and args.codec_irq != (args.fault in ("unmute", "stuck")):
        parser.error("unmute and stuck faults require --codec-irq, other faults require digital mode")
    if args.fault and args.stop_fifo_low:
        parser.error("--stop-fifo-low requires the nominal playback path")
    print(f"ELF SHA-256 {sha256(args.elf.read_bytes()).hexdigest()}", flush=True)
    with TemporaryDirectory() as directory:
        path = args.here or synthesize(Path(directory), args.rate)
        stop_frames = args.stop_frames if args.here else 5760 if args.restart else 0
        replay(args.elf, path, stop_frames=stop_frames, fault=args.fault,
               cal_cpi=args.cal_cpi, paced_sd=args.paced_sd, stop_fifo_low=args.stop_fifo_low,
               codec_irq=args.codec_irq, restart=args.restart, profile=args.profile)


if __name__ == "__main__":
    main()
