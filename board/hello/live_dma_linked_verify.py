"""Replay the finite LLP fixture against the exact ARM monitor ELF off device."""

import argparse
from collections import deque
from pathlib import Path
import struct

from elftools.elf.elffile import ELFFile
from unicorn import UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE, UC_MEM_READ

from live_dma_trial_verify import (
    BANK, CH5, CLOCKS, CONFIG, DMAC1, DMACR, ENABLE, FRAC, I2S1, PAGE,
    RAW_ERR, RAW_TFR, ROUTE, TrialBoard, XFER,
)
from live_dma_verify import HostLive, ProbeBoard, ProbeHid
from live_verify import IMAGE, VTOR, Live, check, load_image
from cal_probe import capture, decode as cal_decode

from dma_linked_bench import GAP_CYCLES, OPCODE, RATES, decode, request

LOW = 0x0301a000
DIRECT_LOW = 0x03005000
POOL = LOW + 32
LLP = POOL + 4 * 3840
END = LLP + 4 * 24 + 32
CTL = 0x00909125
LINK = (3 << 27)
COUNTS = (480, 401, 463, 480)
MUX = 0x50010000
BAD_GUARD, BAD_PAYLOAD, BAD_DESCRIPTOR = (1 << 31, 1 << 30, 1 << 29)
RAW_BLOCK = RAW_TFR + 8
FIFO_GATE_CASES = ("disabled_fifo_gate", "fifo_gate_short_tail", "fifo_gate_guard")


def expected_words(slot):
    if slot == 3:
        return [0] * (COUNTS[slot] * 2)
    words = []
    for frame in range(COUNTS[slot]):
        tag = ((slot + 1) << 20) | ((frame + 1) << 8)
        words.extend((tag, tag | 0x80000000))
    return words


class LinkedBoard(TrialBoard):
    peak_stack = 0

    def __init__(self, image, *, fault=None):
        super().__init__(image, fault=fault)
        self.cpu.mem_map(LOW - PAGE, 6 * PAGE)
        self.cpu.mem_write(LOW - PAGE, b"\xa5" * (6 * PAGE))
        self.arm_count = 0
        self.queue = deque()
        self.wire = []
        self.boundaries = []
        self.entries = []
        self.after_start_reads = []
        self.offset = 0
        self.started = 0
        self.terminal_at = None
        self.transport_accesses = 0
        self.cpu.hook_add(UC_HOOK_MEM_WRITE, self.guard_storage, begin=LOW - PAGE,
                          end=LOW + 5 * PAGE - 1)
        if fault == "pre_guard":
            self.cpu.hook_add(UC_HOOK_MEM_READ, self.corrupt_guard, begin=LOW, end=LOW + 3)
        if fault == "payload_alias":
            self.cpu.hook_add(UC_HOOK_MEM_READ, self.alias_word, begin=POOL, end=POOL + 3)

    def stack(self, *args):
        super().stack(*args)
        LinkedBoard.peak_stack = max(LinkedBoard.peak_stack, 0x03004000 - self.min_sp)

    def corrupt_guard(self, cpu, _kind, address, _size, _value, _data):
        cpu.mem_write(address, b"\0" * 4)

    def alias_word(self, cpu, _kind, address, _size, _value, _data):
        cpu.mem_write(address, bytes(cpu.mem_read(address + 4, 4)))

    def guard_storage(self, _cpu, _kind, address, size, _value, _data):
        check(LOW <= address <= END - size, f"bench wrote near arena: {address:#x}")
        check(not self.regs.get(ENABLE), "CPU wrote reachable chain storage")

    def access(self, cpu, kind, address, size, value, data):
        if address == VTOR and kind == UC_MEM_READ:
            cpu.mem_write(VTOR, struct.pack("<I", self.values[VTOR]))
            return
        at_start_cfg = address == BANK + 0x40 and self.cycle == self.started
        if self.started and DMAC1 <= address < DMAC1 + PAGE and not at_start_cfg:
            self.after_start_reads.append(self.cycle - self.started)
        if DMAC1 <= address < DMAC1 + PAGE or I2S1 <= address < I2S1 + PAGE:
            self.transport_accesses += 1
        if (kind == UC_MEM_READ and address == BANK + 0x40
                and self.fault_mode in FIFO_GATE_CASES and self.regs.get(RAW_TFR)):
            cpu.mem_write(address, struct.pack("<I", self.regs[address] & ~(1 << 9)))
            return
        return super().access(cpu, kind, address, size, value, data)

    def fetch(self, address):
        slot = len(self.entries)
        check(slot < 4 and address == LLP + 24 * slot, "wrong LLI pointer")
        words = struct.unpack("<6I", self.cpu.mem_read(address, 24))
        src = POOL + 3840 * slot
        nxt, control = (address + 24, CTL | LINK) if slot < 3 else (0, CTL)
        check(words == (src, I2S1 + 0x24, nxt, control, COUNTS[slot] * 2, 0),
              f"slot {slot}: {words!r}")
        self.regs[BANK + 0x10] = nxt
        self.entries.append(address)
        self.offset = src
        self.remaining = words[4]

    def advance(self):
        if self.regs.get(XFER):
            self.phase += CLOCKS[self.regs[FRAC]] * 2 * 64
            if self.phase >= 48_000_000:
                self.phase -= 48_000_000
                if self.queue:
                    self.wire.append(self.queue.popleft())
                    self.fifo -= 1
                elif self.fault_mode not in FIFO_GATE_CASES:
                    self.underrun = 2
        if self.terminal_at is not None:
            elapsed = self.cycle - self.terminal_at
            if elapsed >= 256:
                self.regs[ENABLE] = 0
            if elapsed >= 512:
                self.regs[BANK + 0x10] = 0
                self.terminal_at = None
            return
        if (self.regs.get(ENABLE) and self.regs.get(DMACR, 0) & 0x100 and self.fifo <= 16
                and not self.regs[BANK + 0x40] & 0x100
                and self.fault_mode not in ("no_request", "stuck") and not self.regs.get(RAW_ERR)):
            count = min(8, self.remaining)
            self.queue.extend(struct.unpack(f"<{count}I", self.cpu.mem_read(self.offset, 4 * count)))
            self.offset += 4 * count
            self.fifo += count
            self.remaining -= count
            if not self.remaining:
                self.boundaries.append(self.cycle - self.started)
                descriptor = self.entries[-1]
                done_count = (1 << 12) | (COUNTS[len(self.entries) - 1] * 2)
                self.cpu.mem_write(descriptor + 16, struct.pack("<I", done_count))
                nxt = self.regs[BANK + 0x10]
                if self.fault_mode in ("error", "error_and_guard"):
                    if self.fault_mode == "error_and_guard":
                        self.cpu.mem_write(END - 4, b"\0" * 4)
                    self.regs[RAW_ERR] = CH5
                elif nxt:
                    self.fetch(nxt)
                else:
                    if self.fault_mode == "payload":
                        self.cpu.mem_write(POOL, b"\0" * 4)
                    if self.fault_mode == "descriptor":
                        self.cpu.mem_write(descriptor + 16, struct.pack("<I", 1 << 13))
                    if self.fault_mode == "descriptor_status":
                        self.cpu.mem_write(descriptor + 20, struct.pack("<I", 1))
                    self.regs[RAW_TFR] = CH5
                    if self.fault_mode in FIFO_GATE_CASES:
                        self.regs[RAW_BLOCK] = CH5
                        self.regs[BANK] = self.offset
                        self.regs[BANK + 0x1C] = (
                            COUNTS[-1] * 2 - (self.fault_mode == "fifo_gate_short_tail")
                        )
                        if self.fault_mode == "fifo_gate_guard":
                            self.cpu.mem_write(END - 4, b"\0" * 4)
                    if self.fault_mode == "terminal_underrun":
                        check(not self.regs.get(I2S1 + 20, 0) & 2, "TXUIE was enabled")
                        self.underrun = 2
                    if self.fault_mode == "staggered_terminal":
                        self.terminal_at = self.cycle
                        self.regs[BANK + 0x10] = descriptor
                    else:
                        self.regs[ENABLE] = 0

    def peripheral_write(self, address, value):
        if address == DMAC1 + 0x338 and self.terminal_at is not None:
            raise ValueError("acknowledged RAW_TFR before CH_EN and LLP retired")
        if address == ENABLE and value & CH5:
            check(value == (CH5 << 8) | CH5 and not self.regs.get(ENABLE), "unexpected arm")
            check(self.regs[CONFIG] == 1 and self.regs[BANK + 0x40] == 0x840
                  and self.regs[BANK + 0x44] == 0x1007, "wrong chain configuration")
            check(self.regs[BANK + 8] == I2S1 + 0x24 and self.regs[BANK] == POOL + 3 * 3840
                  and self.regs[BANK + 0x18] == CTL | LINK
                  and self.regs[BANK + 0x1C] == 2, "wrong initial CTL/DAR/SAR")
            self.fetch(self.regs[BANK + 0x10])
            self.arm_count += 1
            self.regs[ENABLE] = CH5
            return
        if address == XFER and value:
            self.started = self.cycle
        if address == I2S1 + 32:
            self.queue.clear()
        super().peripheral_write(address, value)
        if address == CONFIG and value == 0 and self.fault_mode == "nonquiet_cleanup":
            self.regs[RAW_BLOCK] = 1


class DirectGuardBoard(TrialBoard):
    def advance(self):
        completed = len(self.sent)
        super().advance()
        if len(self.sent) > completed:
            self.cpu.mem_write(DIRECT_LOW, b"\0" * 4)


def report(live, rate):
    payload = live.exchange(OPCODE, 0x96, request(rate))
    return decode(struct.pack("<BBH", 1, 0x96, live.sequence) + payload)


def direct_report(live, rate):
    payload = live.exchange(OPCODE, 0x96, struct.pack("<I", rate))
    check(payload[:4] == b"TXD1", "bad direct magic")
    return struct.unpack_from("<14I", payload, 4)


def snapshots(live):
    # Drive the wire contract directly, independently of the host decoder.
    before = live.board.transport_accesses
    result = []
    for selector, magic in ((0x44, b"TXLD"), (0x48, b"TXLH")):
        payload = live.exchange(OPCODE, 0x96, struct.pack("<IB", 0, selector))
        check(payload[:4] == magic and payload[-8:] == bytes(8), "bad snapshot header/padding")
        result.append(struct.unpack_from("<12I", payload, 4))
    check(live.board.transport_accesses == before, "snapshot query accessed DMA or I2S")
    return tuple(result)


def loader_refused(live):
    check(not any(live.exchange(5, 0xFF, b"EchoLab Loader")), "accepted Loader after quarantine")
    board = live.board
    board.cycle += 10_000_000
    deadline = board.ticks + 40
    board.wait(lambda: board.ticks >= deadline, "quarantine past Loader deadline")
    check(board.reset_at is None and not board.reset_writes, "reset escaped quarantine")


def pending_loader(image):
    for command in (direct_report, report):
        board = LinkedBoard(image, fault="stuck")
        board.enumerate()
        live = Live(board)
        live.exchange(5, 0x85, b"EchoLab Loader")
        result = command(live, RATES[0])
        status = result["status"] if isinstance(result, dict) else result[0]
        check(status == 3, "mutating trial accepted while Loader was pending")
        check(report(live, 0)["status_name"] == "idle" and direct_report(live, 0)[0] == 1,
              "refusal replaced a cached status")
        cal = live.exchange(0x15, 0x95, b"CALB")
        check(cal[:4] == b"CBP1" and struct.unpack_from("<I", cal, 4)[0] == 17,
              "CAL launch accepted while Loader was pending")
        check(not board.starts and not board.regs.get(ENABLE), "transport armed during Loader wait")
        board.cycle += 10_000_000
        board.wait(lambda: board.reset_at is not None, "scheduled Loader reset")
    print("Pending Loader refused both TX starts and CALB, while cached status stayed readable.")


def restored(board):
    check({address: board.regs[address] for address in ROUTE} == ROUTE, "route not restored")
    check(board.regs.get(DMACR) == 0x001F0000 and board.regs.get(ENABLE, 0) == 0
          and board.regs.get(CONFIG, 0) == 0 and board.fifo == 0, "transport not restored")


def cal_exclusion(image):
    # ProbeBoard leaves the TXL2 arena unmapped and bounds the CAL command stack.
    for scenario, cleanup in (("ack", "restored"), ("reset unconfirmed", "reset_unconfirmed")):
        board = ProbeBoard(image, scenario)
        board.enumerate()
        result = cal_decode(capture(HostLive(ProbeHid(board))))
        check(result["outcome"] == "ready" and result["cleanup"] == cleanup
              and board.release_count == 1, str(result))
        if cleanup == "reset_unconfirmed":
            live = Live(board)
            check(report(live, RATES[0])["status_name"] == "blocked"
                  and direct_report(live, RATES[0])[0] == 3
                  and not any(live.exchange(5, 0xff, b"EchoLab Loader")),
                  "unconfirmed CAL reset did not block TX and Loader")
    print("CALB used only its own ranges and unconfirmed reset fenced both TX starts and Loader.")


def replay(image):
    pending_loader(image)
    cal_exclusion(image)
    absent = (0,) * 12
    for rate in RATES:
        board = LinkedBoard(image, fault="staggered_terminal" if rate == 96_000 else None)
        board.enumerate()
        live = Live(board)
        check(report(live, 0)["status_name"] == "idle", "initial status")
        check(snapshots(live) == (absent, absent), "nonempty startup snapshots")
        for selector in (0x44, 0x48):
            check(not any(live.exchange(OPCODE, 0xFF, struct.pack("<IB", rate, selector))),
                  "snapshot selector accepted nonzero rate")
            check(not any(live.exchange(OPCODE, 0xFF, struct.pack("<IBB", 0, selector, 1))),
                  "snapshot selector accepted padding")
        check(not any(live.exchange(OPCODE, 0xFF, request(rate) + b"\x01")), "accepted padding")
        result = report(live, rate)
        check(result["passed"], str(result))
        check(report(live, 0) == result, "cached result")
        check(report(live, rate)["status_name"] == "already_attempted", "repeat accepted")
        check(snapshots(live) == (absent, absent), "success cached a failure snapshot")
        check(board.arm_count == 1 and board.starts == [rate], "multiple arms or starts")
        check(len(board.boundaries) == 4 and board.boundaries[1] < GAP_CYCLES
              <= min(board.after_start_reads), "two LLP boundaries did not run unattended")
        check(board.wire == sum(map(expected_words, range(4)), []), "wire PCM mismatch")
        check(struct.unpack_from("<I", live.exchange(0x15, 0x95, b"CALB"), 4)[0] == 17,
              "accepted CALB after a linked trial")
        restored(board)
        print(f"{rate}: exact 3648 modeled wire words, gaps through two LLP boundaries, "
              f"one arm, route restored, stack used {0x03004000 - board.min_sp} B")

    for fault, name, cleanup in (("no_request", "dma_deadline", 1), ("stuck", "dma_deadline", 2),
                                 ("error", "dma_error", 1)):
        board = LinkedBoard(image, fault=fault)
        board.enumerate()
        live = Live(board)
        result = report(live, RATES[0])
        check((result["status_name"], result["cleanup"]) == (name, cleanup), str(result))
        deadline, halt = snapshots(live)
        if fault in ("no_request", "stuck"):
            check(deadline[:5] == (RATES[0], 0, 0, 0, CH5)
                  and deadline[5] & 0x100 == 0 and deadline[9] == 0,
                  f"deadline snapshot was not captured before abort: {deadline!r}")
        else:
            check(deadline == absent, "DMA error cached as a deadline")
        if cleanup == 1:
            check(halt == absent, "confirmed stop cached as unconfirmed")
            restored(board)
        else:
            check(halt[:5] == deadline[:5] and halt[5] & 0x100 and halt[9] == 1,
                  f"halt snapshot missed the suspended abort state: {halt!r}")
            check(result["detail"] != 0, "missing halt stage")
            check(report(live, RATES[1])["status_name"] == "blocked", "accepted linked after quarantine")
            check(direct_report(live, RATES[0])[0] == 3, "accepted direct after quarantine")
            loader_refused(live)
            check(snapshots(live) == (deadline, halt), "blocked requests changed snapshots")
        if fault == "no_request":
            check(report(live, RATES[0])["status_name"] == "already_attempted"
                  and snapshots(live) == (deadline, absent), "repeat cleared snapshots")
            board.regs[MUX + 0x20] = 1
            check(report(live, RATES[1])["status_name"] == "pads_connected"
                  and snapshots(live) == (absent, absent), "new attempt retained stale snapshots")
        print(f"{fault}: bounded failure, cleanup {cleanup}")

    for rate in RATES:
        board = LinkedBoard(image, fault="disabled_fifo_gate")
        board.enumerate()
        live = Live(board)
        result = report(live, rate)
        check(result["passed"] and result["terminal_events"] == 1 and board.arm_count == 1,
              str(result))
        check(board.wire == [word for slot in range(4) for word in expected_words(slot)],
              "wrong wire stream with FIFO_EMPTY low")
        check(snapshots(live) == (absent, absent), "successful retirement left fault snapshots")
        restored(board)
        print(f"{rate}: complete tail with FIFO_EMPTY low retired once and restored the route.")

    board = LinkedBoard(image, fault="fifo_gate_short_tail")
    board.enumerate()
    live = Live(board)
    result = report(live, RATES[0])
    check((result["status_name"], result["cleanup"], result["detail"], result["flags"])
          == ("dma_deadline", 2, 3, 3), str(result))
    expected = (RATES[0], CH5, CH5, 0, 0, 0x840, 0,
                POOL + 4 * 3840, 959, 1, board.regs[DMACR], 0)
    check(snapshots(live) == (expected, expected), "lost incomplete silent-tail evidence")
    loader_refused(live)
    print("Incomplete tail count with FIFO_EMPTY low preserved terminal evidence and quarantine.")

    board = LinkedBoard(image, fault="nonquiet_cleanup")
    board.enumerate()
    live = Live(board)
    result = report(live, RATES[0])
    check(result["cleanup"] == 2 and not result["passed"], str(result))
    deadline, halt = snapshots(live)
    check(deadline == absent and halt[:5] == (RATES[0], 0, 1, 0, 0),
          "failed quiet check omitted halt snapshot")
    loader_refused(live)

    board = TrialBoard(image, fault="stuck")
    board.enumerate()
    live = Live(board)
    check(direct_report(live, RATES[0])[:2] == (23, 2), "direct stuck was not quarantined")
    check(report(live, RATES[0])["status_name"] == "blocked", "direct quarantine accepted linked")
    loader_refused(live)

    board = DirectGuardBoard(image)
    board.enumerate()
    live = Live(board)
    direct = direct_report(live, RATES[0])
    check(direct[:2] == (8, 1) and direct[13] == BAD_GUARD, "direct missed post-transfer guard")
    check(report(live, RATES[0])["status_name"] == "blocked", "direct guard failure accepted linked")
    loader_refused(live)
    restored(board)
    print("Direct post-transfer guard failure quarantined both diagnostics and Loader.")

    board = LinkedBoard(image, fault="terminal_underrun")
    board.enumerate()
    result = report(Live(board), RATES[0])
    check(result["status_name"] == "tx_underrun" and result["tx_status"] & 2
          and result["terminal_events"] == 1 and result["cleanup"] == 1, str(result))
    restored(board)
    print("The modeled terminal underrun remains in the report after TXUI is cleared.")

    for fault, status, cleanup, detail in (
        ("pre_guard", "scratch_readback", 0, BAD_GUARD),
        ("payload_alias", "scratch_readback", 0, BAD_PAYLOAD),
        ("error_and_guard", "dma_error", 1, BAD_GUARD),
        ("payload", "scratch_readback", 1, BAD_PAYLOAD),
        ("descriptor", "scratch_readback", 1, BAD_DESCRIPTOR),
        ("descriptor_status", "scratch_readback", 1, BAD_DESCRIPTOR),
        ("fifo_gate_guard", "scratch_readback", 1, BAD_GUARD),
    ):
        board = LinkedBoard(image, fault=fault)
        board.enumerate()
        live = Live(board)
        result = report(live, RATES[0])
        check((result["status_name"], result["cleanup"]) == (status, cleanup)
              and result["detail"] & detail and not result["flags"] & 4, str(result))
        if cleanup == 0:
            check(board.arm_count == 0, "armed after a bad SRAM preflight")
        check(report(live, RATES[1])["detail"] == detail and direct_report(live, RATES[0])[0] == 3,
              "memory quarantine did not block another start")
        loader_refused(live)
        restored(board)
        print(f"{fault}: reported memory fault and quarantined both diagnostics and Loader")

    board = LinkedBoard(image)
    board.regs[MUX + 0x20] = 1
    board.enumerate()
    check(report(Live(board), RATES[0])["status_name"] == "pads_connected", "accepted routed pads")
    check(board.arm_count == 0, "armed after pad refusal")
    restored(board)

    board = LinkedBoard(image)
    board.enumerate()
    board.values[VTOR] = IMAGE + PAGE
    check(report(Live(board), RATES[0])["status_name"] == "transport_busy",
          "accepted foreign vector ownership")
    check(board.arm_count == 0 and board.cpu.mem_read(LOW, END - LOW) == b"\xa5" * (END - LOW),
          "touched the arena after rejecting vector ownership")


def check_layout(path):
    with path.open("rb") as handle:
        elf = ELFFile(handle)
        symtab = elf.get_section_by_name(".symtab")

        def address(name):
            symbols = symtab.get_symbol_by_name(name) or []
            check(len(symbols) == 1 and symbols[0]["st_shndx"] != "SHN_UNDEF",
                  f"missing linked symbol {name}")
            return symbols[0]["st_value"]

        sp, = struct.unpack_from("<I", elf.get_section_by_name(".vectors").data())
        check((address("__stack_floor"), sp, address("__scratch")) ==
              (0x03003000, 0x03004000, 0x03004000), "unexpected monitor stack")
        check((address("__txl2_start"), address("__txl2_end")) == (LOW, END),
              "fixture and linked reservation differ")
        check(sp + 16 * 1024 <= 0x03008000 < 0x0300a000 <= address("__usb_work")
              and address("__usb_work") + 2048 <= address("__flac_ring") <= LOW < END
              <= address("__flac_fat") < address("__flac_end") <= 0x0304a000 < IMAGE,
              "arena overlaps monitor, CALB or decoded Loader workspace")
        check(not symtab.get_symbol_by_name("LIVE_FLAC") and
              not symtab.get_symbol_by_name("LIVE_PLAYER"), "codec arena already has an owner")
        loads = list(elf.iter_segments(type="PT_LOAD"))
        check(len(loads) == 1 and
              tuple(loads[0][key] for key in ("p_vaddr", "p_paddr", "p_filesz", "p_memsz", "p_flags"))
              == (IMAGE, IMAGE, 65536, 65536, 5), "expected a sole 64 KiB RX load")
        check(all(section["sh_addr"] >= IMAGE for section in elf.iter_sections()
                  if section["sh_flags"] & 2 and section["sh_size"]),
              "unexpected allocated runtime storage")
        high = elf.get_section_by_name(".high_page")["sh_addr"]
        tail = max(section["sh_addr"] + section["sh_size"] for section in elf.iter_sections()
                   if section["sh_flags"] & 2 and section["sh_addr"] < high)
        print(f"Guarded arena {END - LOW} B, pre-high-page headroom {high - tail} B")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    path = parser.parse_args().elf
    check_layout(path)
    replay(load_image(path, profile="menu64"))
    print(f"Peak monitor stack across TXL2 replay: {LinkedBoard.peak_stack} / 4096 B")
