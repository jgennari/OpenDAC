"""Replay native I²S TX and DMA register traffic through the combined ARM ELF."""

import argparse
from pathlib import Path
import struct
import sys

from unicorn import UC_HOOK_CODE, UC_MEM_READ
from unicorn.arm_const import UC_ARM_REG_SP

from live_dma_verify import CAL_CLOCKS, CAL_POWER, CAL_RESETS, CRU, DMAC1, I2S1, ICSR, MENU_WRITES, NVIC0, NVIC1
from live_rx_verify import AUDIO_MMIO
from live_verify import CURRENT, PAGE, TOP, Board, Live, check, load_image

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scripts"))
from dma_trial import RATES, decode  # noqa: E402

POOL = 0x03005020
POOL_END = 0x03006E20
CH5 = 32
BANK = DMAC1 + 5 * 0x58
CONFIG = DMAC1 + 0x398
ENABLE = DMAC1 + 0x3A0
RAW_TFR = DMAC1 + 0x2C0
RAW_ERR = DMAC1 + 0x2E0
FIFO = I2S1 + 12
DMACR = I2S1 + 16
INTSR = I2S1 + 24
XFER = I2S1 + 28
CLR = I2S1 + 32
CLKSEL = CRU + 0x20
FRAC = CRU + 0x54
GATES = CRU + 0x84
MASKED = {CLKSEL, GATES}
ROUTE = {CLKSEL: 0x0202, FRAC: 0x0003000D, GATES: 0, I2S1: 0x1F, I2S1 + 8: 0x071F1F}
CLOCKS = {0x00930271: 88200, 0x0020007D: 96000}


class TrialBoard(Board):
    def __init__(self, image, *, fault=None):
        super().__init__(image, False)
        for address, length in ((TOP, 4 * PAGE), (DMAC1, PAGE), (I2S1, PAGE)):
            self.cpu.mem_map(address, length)
        self.regs = dict.fromkeys((*CAL_POWER, *NVIC0, *NVIC1, ICSR), 0)
        self.regs.update(ROUTE)
        self.regs.update(zip(CAL_CLOCKS, (0x4020, 0x9501, 1, 1, 0x0330)))
        self.regs.update({CRU + 0x18: 0x0100, CAL_RESETS[2]: 4, DMACR: 0x001F0000})
        self.cycle = 0
        self.phase = 0
        self.fifo = 0
        self.underrun = 0
        self.remaining = 0
        self.starts = []
        self.consumed = 0
        self.sent = []
        self.fault_mode = fault
        self.min_sp = TOP
        self.cpu.hook_add(UC_HOOK_CODE, self.stack)
        self.cpu.mem_write(TOP, b"\xa5" * (4 * PAGE))

    def stack(self, cpu, _address, _size, _user):
        self.min_sp = min(self.min_sp, cpu.reg_read(UC_ARM_REG_SP))
        check(self.min_sp >= TOP - PAGE, "firmware exceeded its 4 KiB stack")

    def advance(self):
        if self.regs.get(XFER):
            rate = CLOCKS[self.regs[FRAC]]
            self.phase += rate * 2 * 64
            if self.phase >= 48_000_000:
                self.phase -= 48_000_000
                if self.fifo:
                    self.fifo -= 1
                    self.consumed += 1
                else:
                    self.underrun = 2

        if (self.regs.get(ENABLE) and self.regs.get(DMACR, 0) & 0x100
                and self.fifo <= 16 and self.fault_mode is None):
            count = min(8, self.remaining)
            self.fifo += count
            self.remaining -= count
            if self.remaining == 0:
                self.regs[ENABLE] = 0
                self.regs[RAW_TFR] = CH5
                self.sent.append(self.regs[BANK])

    def access(self, cpu, kind, address, size, value, data):
        reading = kind == UC_MEM_READ
        if address == CURRENT and reading:
            self.ticks += 1
            self.cycle += 64
            self.advance()
            value = -self.cycle & 0xFFFFFF
        elif not reading and (address, value) in MENU_WRITES:
            mask = value >> 16
            initial = self.regs.get(address, 0)
            self.regs[address] = (initial & ~mask) | (value & mask)
            return
        elif (DMAC1 <= address < DMAC1 + PAGE or I2S1 <= address < I2S1 + PAGE
              or address in self.regs):
            if reading:
                if address == FIFO:
                    value = self.fifo
                elif address == INTSR:
                    value = self.underrun
                elif address == BANK + 0x40:
                    value = self.regs.get(address, 0)
                    if self.fault_mode != "stuck":
                        value |= 1 << 9
                else:
                    value = self.regs.get(address, 0)
            else:
                self.peripheral_write(address, value)
                return
        else:
            check(reading or address not in AUDIO_MMIO, f"unexpected audio write {address:#x}")
            return super().access(cpu, kind, address, size, value, data)
        cpu.mem_write(address, struct.pack("<I", value))

    def peripheral_write(self, address, value):
        if address in MASKED:
            mask = value >> 16
            self.regs[address] = (self.regs[address] & ~mask) | (value & mask)
        elif address == ENABLE:
            check(value in (CH5 << 8, (CH5 << 8) | CH5), "nonlocal DMA channel write")
            if value & CH5:
                check(self.regs[CONFIG] == 1, "DMA channel armed with controller disabled")
                check(self.regs[BANK + 8] == I2S1 + 0x24, "wrong destination")
                check(self.regs[BANK + 0x10] == 0, "unexpected linked list")
                check(self.regs[BANK + 0x18] == 0x00909125, "wrong CTL")
                check(self.regs[BANK + 0x1C] == 960, "wrong block length")
                check(self.regs[BANK + 0x40] == 0x840, "wrong CFG")
                check(self.regs[BANK + 0x44] == 0x1007, "wrong request")
                source = self.regs[BANK]
                check(source in (POOL, POOL + 3840), "source outside reservation")
                check(not any(self.cpu.mem_read(source, 3840)), "DMA source contains audio")
                self.regs[ENABLE] = CH5
                self.remaining = 960
            else:
                self.regs[ENABLE] = 0
                self.remaining = 0
        elif DMAC1 + 0x310 <= address <= DMAC1 + 0x330:
            check(value == CH5 << 8, "nonlocal DMA mask")
        elif DMAC1 + 0x338 <= address <= DMAC1 + 0x358:
            check(value == CH5, "nonlocal DMA acknowledgement")
            self.regs[address - 0x78] = 0
        elif address == CLR:
            check(value == 1 and not self.regs.get(XFER), "TX clear before stop")
            self.fifo = 0
        elif address == I2S1 + 20:
            if value & 4:
                self.underrun = 0
        elif address == XFER:
            if value:
                # The driver may start an isolated serializer to drain the
                # DMA FIFO after a timeout, with its source already suspended.
                abort_drain = (self.fault_mode == "stuck"
                               and bool(self.regs[BANK + 0x40] & 0x100))
                check(value == 1 and (self.fifo >= 8 or abort_drain),
                      "TX started before DMA priming or source suspension")
                self.phase = 0
                self.starts.append(CLOCKS[self.regs[FRAC]])
            self.regs[address] = value
        elif address in (FRAC, DMACR, CONFIG, I2S1, I2S1 + 8,
                         *(BANK + offset for offset in (0, 8, 0x10, 0x18, 0x1C, 0x40, 0x44))):
            self.regs[address] = value
        else:
            raise ValueError(f"unexpected trial register write {address:#x} = {value:#x}")


def report(live, rate):
    payload = live.exchange(0x16, 0x96, struct.pack("<I", rate))
    return decode(struct.pack("<BBH", 1, 0x96, live.sequence) + payload)


def check_restored(board):
    check({address: board.regs[address] for address in ROUTE} == ROUTE, "route was not restored")
    check(board.regs.get(DMACR) == 0x001F0000 and board.regs.get(ENABLE, 0) == 0
          and board.regs.get(CONFIG, 0) == 0 and board.fifo == 0, "transport was not restored")
    check(board.cpu.mem_read(TOP, 0x1000) == b"\xa5" * 0x1000, "scratch below guards was written")
    above = board.cpu.mem_read(POOL_END + 32, 0x03007000 - POOL_END - 32)
    changed = [POOL_END + 32 + index for index, byte in enumerate(above) if byte != 0xA5]
    check(not changed, f"scratch above guards was written at {[hex(addr) for addr in changed[:12]]}")


def replay(image):
    board = TrialBoard(image)
    board.enumerate()
    live = Live(board)
    check(report(live, 0)["status_name"] == "idle", "initial status")
    check(not any(live.exchange(0x16, 0xFF, struct.pack("<IB", 88200, 1))), "bad padding accepted")
    for rate in RATES:
        result = report(live, rate)
        check(result["passed"], f"{rate}: {result}")
        check(report(live, 0) == result, "status lost last result")
        check(report(live, rate)["status_name"] == "already_attempted", "accepted repeat")
        check_restored(board)
    check(board.starts == list(RATES) and board.consumed == 4 * 960, "unexpected TX traffic")
    check(board.sent == [POOL, POOL + 3840] * 2, "wrong DMA block order")
    print(f"Both rates, timing, guards, route rollback and repeats passed. Stack used {TOP - board.min_sp} bytes.")

    for fault, expected_cleanup in (("no_request", 1), ("stuck", 2)):
        board = TrialBoard(image, fault=fault)
        board.enumerate()
        live = Live(board)
        result = report(live, 88200)
        check(result["status_name"] == "dma_deadline" and result["cleanup"] == expected_cleanup,
              f"{fault}: {result}")
        if expected_cleanup == 1:
            check_restored(board)
        else:
            check(report(live, 96000)["status_name"] == "blocked", "quarantine accepted trial")
            check(not any(live.exchange(5, 0xFF, b"EchoLab Loader")), "quarantine accepted Loader")
        print(f"{fault}: bounded deadline and cleanup {expected_cleanup}.")

    board = TrialBoard(image)
    board.regs[CAL_RESETS[2]] = 0
    board.enumerate()
    live = Live(board)
    check(report(live, 88200)["status_name"] == "cal_handoff", "active CAL accepted")
    check_restored(board)
    print("Released CAL refused before touching DMA or the clock route.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path)
    replay(load_image(parser.parse_args().elf, profile="menu64"))
