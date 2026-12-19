# /// script
# requires-python = ">=3.11"
# dependencies = ["pyelftools==0.32", "unicorn==2.1.4"]
# ///
"""Enumerate and control the linked Cortex-M3 Live Device menu offline.

The DWC2 model covers polled, slave-mode EP0 transfers. It models FIFO
words and endpoint completion, with synthetic SysTick and no PHY timing.
"""

import argparse
from collections import deque
from pathlib import Path
import struct
import subprocess
import sys

from elftools.common.exceptions import ELFError
from unicorn import (
    UC_ARCH_ARM, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE, UC_MEM_READ,
    UC_MODE_MCLASS, UC_MODE_THUMB, UC_PROT_EXEC, UC_PROT_READ, UC_PROT_WRITE,
    UC_ERR_INSN_INVALID, Uc, UcError,
)
from unicorn.arm_const import (
    UC_ARM_REG_PC, UC_ARM_REG_PRIMASK, UC_ARM_REG_SP, UC_CPU_ARM_CORTEX_M3,
)

sys.path.append(str(Path(__file__).resolve().parents[1]))
from hello.verify import DATA, DIR, IMAGE, INPUT, MUX, PAGE, TOP, VTOR, Registers, check
from image.nano import PLAYER_PROFILE, elf_rx

FLAC_PROFILES = ("menu96-flac", PLAYER_PROFILE)

USB = 0x60080000
GOTGCTL, GRSTCTL, GINTSTS = 0x000, 0x010, 0x014
GRXSTSR, GRXSTSP, GNPTXSTS, GSNPSID = 0x01C, 0x020, 0x02C, 0x040
GHWCFG2, GHWCFG3, GHWCFG4 = 0x048, 0x04C, 0x050
DCFG, DCTL, DSTS = 0x800, 0x804, 0x808
DIEPMSK, DOEPMSK, DAINT, DAINTMSK = 0x810, 0x814, 0x818, 0x81C
DIEPCTL0, DIEPINT0, DIEPTSIZ0, DTXFSTS0 = 0x900, 0x908, 0x910, 0x918
DOEPCTL0, DOEPINT0, DOEPTSIZ0 = 0xB00, 0xB08, 0xB10
FIFO0 = 0x1000
IN_IRQ, OUT_IRQ = 1 << 18, 1 << 19
RESET, ENUM_DONE, RXFLVL = 1 << 12, 1 << 13, 1 << 4
EPENA, EPDIS, SNAK, CNAK, STALL = (1 << bit for bit in (31, 30, 27, 26, 21))
XFRC, STUP = 1, 1 << 3
EP_ACTIVE = 1 << 15
OUT_DATA, OUT_DONE, SETUP_DONE, SETUP_DATA = 2, 3, 4, 6

GPIO2, CURRENT = 0x50030050, 0xE000E018
GRF_BVALID = 0x500100E8
ADC, ADC_STATUS, ADC_CONTROL = 0x400D0000, 0x400D0004, 0x400D0008
REMAP = 0x500100C4
PMU_SYS_REG3, AIRCR = 0x5002004C, 0xE000ED0C
RELEASED, WHEEL_RIGHT = 0x0002, (0x8002, 0xC002)
REVERSE_BITS = bytes(int(f"{byte:08b}"[::-1], 2) for byte in range(256))
REPORT_SIZE = 64


class Controller:
    def __init__(self, dedicated_fifos):
        self.registers = {DCTL: 1 << 1}
        self.dedicated_fifos = dedicated_fifos
        self.interrupts = 0
        self.rx = deque()
        self.rx_words = deque()
        self.tx_bytes = bytearray()
        self.trace = deque(maxlen=25)

    def read(self, offset):
        reg = self.registers
        if offset == GINTSTS:
            active = self.read(DAINT) & reg.get(DAINTMSK, 0)
            summary = RXFLVL if self.rx else 0
            if active & 1 and reg.get(DIEPINT0, 0) & reg.get(DIEPMSK, 0):
                summary |= IN_IRQ
            if active & (1 << 16) and reg.get(DOEPINT0, 0) & reg.get(DOEPMSK, 0):
                summary |= OUT_IRQ
            return self.interrupts | summary
        if offset == DAINT:
            return int(bool(reg.get(DIEPINT0, 0))) | (int(bool(reg.get(DOEPINT0, 0))) << 16)
        if offset in (GRXSTSR, GRXSTSP):
            check(self.rx and not self.rx_words, "unexpected RX status read")
            status, payload = self.rx[0]
            if offset == GRXSTSP:
                self.rx.popleft()
                for index in range(0, len(payload), 4):
                    self.rx_words.append(int.from_bytes(payload[index:index + 4], "little"))
                if status == SETUP_DONE:
                    reg[DOEPINT0] = reg.get(DOEPINT0, 0) | STUP
                elif status == OUT_DONE:
                    reg[DOEPINT0] = reg.get(DOEPINT0, 0) | XFRC
            return status << 17 | len(payload) << 4
        if offset == FIFO0:
            check(self.rx_words, "unexpected FIFO0 read")
            return self.rx_words.popleft()
        if offset == GRSTCTL:
            return 1 << 31  # AHB idle, reset and FIFO flush self-clear
        if offset == GOTGCTL:
            return 1 << 19  # B-session valid
        if offset == DSTS:
            return 3 << 1  # Full speed on 48 MHz PHY
        if offset == GHWCFG2:
            return 1 << 19  # Dynamic FIFO sizing
        if offset == GHWCFG3:
            return 308 << 16  # RKNanoD FIFO RAM in words
        if offset == GHWCFG4:
            return int(self.dedicated_fifos) << 25
        if offset == GSNPSID:
            return 0x4F54280A  # Synopsys core identification
        if offset in (DTXFSTS0, GNPTXSTS):
            words = 64 - len(self.tx_bytes) // 4
            return words | ((1 << 16) if offset == GNPTXSTS else 0)
        return reg.get(offset, 0)

    def write(self, offset, value):
        self.trace.append((f"{offset:03x}", f"{value:08x}"))
        reg = self.registers
        if offset == GINTSTS:
            self.interrupts &= ~value
        elif offset in (DIEPINT0, DOEPINT0):
            reg[offset] = reg.get(offset, 0) & ~value
        elif offset == GRSTCTL:
            if value & (1 << 4):
                self.rx.clear()
                self.rx_words.clear()
            if value & (1 << 5):
                self.tx_bytes.clear()
        elif offset == FIFO0:
            check(reg.get(DIEPCTL0, 0) & EPENA, "FIFO0 write while EP0 IN disabled")
            self.tx_bytes.extend(struct.pack("<I", value))
        elif offset in (DIEPCTL0, DOEPCTL0):
            if value & EPDIS:
                value &= ~EPENA
            reg[offset] = value & ~(EPDIS | SNAK | CNAK)
        else:
            reg[offset] = value

    def setup(self, packet):
        check(not self.rx and not self.rx_words, "new SETUP with pending RX data")
        check(self.setup_ready(), "EP0 not armed for SETUP")
        self.queue_setup(packet)

    def queue_setup(self, packet):
        # Slave-mode SETUP reception ignores the OUT enable and NAK state.
        self.registers[DOEPCTL0] = self.read(DOEPCTL0) & ~(EPENA | STALL)
        self.registers[DIEPCTL0] = self.read(DIEPCTL0) & ~STALL
        self.rx.extend(((SETUP_DATA, packet), (SETUP_DONE, b"")))

    def setup_ready(self):
        return (self.read(DOEPCTL0) & EPENA and self.read(DOEPTSIZ0) & 0x7F >= 8
                and not self.rx and not self.read(DOEPINT0) & XFRC)

    def out(self, payload):
        reg = self.registers
        allocated = reg.get(DOEPTSIZ0, 0) & 0x7F
        check(reg[DOEPCTL0] & EPENA and allocated >= len(payload),
              f"EP0 OUT not armed for {len(payload)} bytes")
        reg[DOEPCTL0] &= ~EPENA
        self.rx.extend(((OUT_DATA, payload), (OUT_DONE, b"")))

    def in_ready(self):
        length = self.read(DIEPTSIZ0) & 0x7F
        return self.read(DIEPCTL0) & EPENA and len(self.tx_bytes) >= (length + 3) // 4 * 4

    def take_in(self):
        length = self.read(DIEPTSIZ0) & 0x7F
        check(self.in_ready() and len(self.tx_bytes) == (length + 3) // 4 * 4,
              "incorrect EP0 IN FIFO fill")
        payload = bytes(self.tx_bytes[:length])
        self.tx_bytes.clear()
        self.registers[DIEPCTL0] &= ~EPENA
        self.registers[DIEPINT0] = self.read(DIEPINT0) | XFRC
        return payload


class Board(Registers):
    def __init__(self, image, oled_healthy):
        super().__init__(oled_healthy)
        code, self.entry, self.fault = image
        self.usb = Controller(dedicated_fifos=oled_healthy)
        self.ticks = 0
        self.pins = RELEASED
        self.pin_reads = 0
        self.adc_control = 0
        self.reset_at = None
        self.reset_writes = []
        self.cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
        self.cpu.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M3)
        self.cpu.mem_map(IMAGE, (len(code) + PAGE - 1) // PAGE * PAGE, UC_PROT_READ | UC_PROT_EXEC)
        self.cpu.mem_write(IMAGE, code)
        self.cpu.mem_map(TOP - PAGE, PAGE, UC_PROT_READ | UC_PROT_WRITE)
        for base in (DATA, MUX, GPIO2, VTOR, ADC, 0x40180000, PMU_SYS_REG3):
            self.cpu.mem_map(base & -PAGE, PAGE)
        self.cpu.mem_map(USB, 4 * PAGE)
        self.cpu.reg_write(UC_ARM_REG_SP, TOP)
        self.cpu.hook_add(UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, self.access,
                          begin=IMAGE + len(code), end=0xFFFFFFFF)

    def access(self, cpu, kind, address, size, value, data):
        check(size == 4 and cpu.reg_read(UC_ARM_REG_PRIMASK) == 1, f"bad MMIO at {address:#x}")
        read = kind == UC_MEM_READ
        if USB <= address < USB + 4 * PAGE:
            offset = address - USB
            if not read:
                self.usb.write(offset, value)
                return
            value = self.usb.read(offset)
        elif address == CURRENT and read:
            self.ticks += 1
            value = (-19200 * self.ticks) & 0xFFFFFF  # 400 us per sample
        elif address == GPIO2 and read:
            self.pin_reads += 1
            value = self.pins
        elif address == GRF_BVALID and read:
            value = 1 << 1
        elif address == ADC_CONTROL:
            if not read:
                self.adc_control = value
                return
            value = self.adc_control | (1 << 6 if self.adc_control else 0)
        elif address in (ADC_STATUS, ADC) and read:
            check(self.adc_control, "ADC sampled while powered off")
            value = 1023 if address == ADC else 0
        elif not read and (address in (PMU_SYS_REG3, AIRCR, REMAP) or
                           address == VTOR and value == 0):
            self.reset_writes.append((address, value, self.ticks))
            if address == AIRCR:
                self.reset_at = self.ticks
                cpu.emu_stop()
            return
        elif address in (DATA, DIR, INPUT, MUX, VTOR):
            super().access(cpu, kind, address, size, value, data)
            if address == INPUT and read:
                # Empty active-low slot unless the SD replay overrides this pin.
                level, = struct.unpack("<I", cpu.mem_read(address, 4))
                cpu.mem_write(address, struct.pack("<I", level | (1 << 11)))
            return
        elif (0xE000E010 <= address <= CURRENT or
              0x40180000 <= address < 0x40181000 or
              0x50010000 <= address < 0x50011000):
            return
        else:
            raise ValueError(f"unmodeled MMIO at {address:#x}")
        cpu.mem_write(address, struct.pack("<I", value))

    def wait(self, condition, description, *, steps=2000, instructions=1024):
        try:
            for _ in range(steps):
                if condition():
                    return
                try:
                    self.cpu.emu_start(self.entry, self.fault - 1, count=instructions)
                except UcError as error:
                    # Unicorn 2.1.4 stops after Thumb YIELD. Cortex-M3 may
                    # ignore this hint. Run subsequent iterations as NOPs.
                    hint = self.cpu.reg_read(UC_ARM_REG_PC) - 2
                    if (error.errno != UC_ERR_INSN_INVALID or hint < IMAGE or
                            self.cpu.mem_read(hint, 2) != b"\x10\xbf"):
                        raise
                    self.cpu.mem_write(hint, b"\x00\xbf")
                    self.cpu.ctl_remove_cache(hint, hint + 2)
                pc = self.cpu.reg_read(UC_ARM_REG_PC)
                check(pc != self.fault - 1, "firmware entered fault handler")
                self.entry = pc | 1
                check(self.reset_at is None or condition(), "unexpected system reset")
            check(condition(), "timed out")
        except (UcError, ValueError) as error:
            pc = self.cpu.reg_read(UC_ARM_REG_PC)
            raise ValueError(f"{description}: {error}, PC {pc:#x}, {self.ticks} ticks, "
                             f"DWC2 writes {list(self.usb.trace)}") from error

    def control(self, kind, op, value=0, index=0, length=0, payload=None):
        label = f"EP0 {kind:02x}/{op:02x} value {value:04x}"
        if payload is not None:
            check(len(payload) == length and not kind & 0x80, f"{label}: invalid host OUT data")
        usb = self.usb
        usb.setup(struct.pack("<BBHHH", kind, op, value, index, length))
        if payload is not None:
            self.wait(lambda: usb.read(DOEPCTL0) & EPENA and
                      (usb.read(DOEPTSIZ0) & 0x7F) == len(payload), f"{label} OUT data arm")
            usb.out(payload)
        self.wait(usb.in_ready, f"{label} IN")
        response = usb.take_in()
        if kind & 0x80:
            check(len(response) <= length, f"{label}: oversized response")
            if len(response) == REPORT_SIZE and len(response) < length:
                self.wait(usb.in_ready, f"{label} IN terminator")
                check(usb.take_in() == b"", f"{label}: missing terminating zero-length packet")
            self.wait(lambda: usb.read(DOEPCTL0) & EPENA and
                      (usb.read(DOEPTSIZ0) & 0x7F) == 0, f"{label} OUT status arm")
            usb.out(b"")
            self.wait(usb.setup_ready, f"{label} OUT status")
        else:
            check(response == b"", f"{label}: nonempty status IN")
            self.wait(lambda: usb.setup_ready() and not usb.read(DIEPINT0) & XFRC,
                      f"{label} IN status")
        return response

    def descriptor(self, kind, index, length, *, interface=False, language=0):
        return self.control(0x81 if interface else 0x80, 6,
                            kind << 8 | index, language, length)

    def enumerate(self):
        usb = self.usb
        self.wait(lambda: not usb.read(DCTL) & 2, "USB attach", steps=8192)
        usb.interrupts |= RESET
        self.wait(lambda: not usb.interrupts & RESET, "USB bus reset")
        usb.interrupts |= ENUM_DONE
        self.wait(lambda: not usb.interrupts & ENUM_DONE, "USB full-speed enumeration")
        device = self.descriptor(1, 0, 8)
        check(device == bytes.fromhex("12 01 00 02 00 00 00 40"), f"invalid first descriptor {device.hex()}")
        self.control(0, 5, 7)
        check((usb.read(DCFG) >> 4) & 0x7F == 7, "device address was not applied")
        device = self.descriptor(1, 0, 18)
        check(len(device) == 18 and device[8:12] == bytes.fromhex("09 12 01 00")
              and device[14] and device[15] and device[17] == 1,
              f"invalid device identity {device.hex()}")
        language = self.descriptor(3, 0, 255)
        check(language == b"\x04\x03\x09\x04", f"invalid language descriptor {language.hex()}")
        for string_index, expected in zip(device[14:16], ("OpenDAC", "OpenDAC Live")):
            string = self.descriptor(3, string_index, 255, language=0x0409)
            check(string == bytes((2 + 2 * len(expected), 3)) + expected.encode("utf-16-le"),
                  f"invalid {expected} USB string")
        header = self.descriptor(2, 0, 9)
        check(len(header) == 9 and header[0:2] == b"\x09\x02" and header[4:6] == b"\x01\x01",
              f"invalid configuration header {header.hex()}")
        config = self.descriptor(2, 0, int.from_bytes(header[2:4], "little"))
        check(len(config) == 34 and config.startswith(header), "expected one HID interface and endpoint")
        check(config[9:18] == bytes.fromhex("09 04 00 00 01 03 00 00 00"),
              "invalid HID interface")
        hid = config[18:27]
        check(hid[:2] == b"\x09\x21" and hid[5:7] == b"\x01\x22", "invalid HID descriptor")
        check(self.descriptor(0x21, 0, len(hid), interface=True) == hid, "standalone HID descriptor")
        endpoint = config[27:]
        check(endpoint[:4] == b"\x07\x05\x81\x03" and
              1 <= int.from_bytes(endpoint[4:6], "little") <= 64 and endpoint[6],
              "invalid interrupt IN endpoint 1")
        report = self.descriptor(0x22, 0, int.from_bytes(hid[7:9], "little"), interface=True)
        check_hid_report(report)
        self.control(0, 9, 1)
        check(self.control(0x80, 8, length=1) == b"\x01", "device did not configure")
        # Live payloads use EP0 exclusively. No ordinary data IN is armed.
        check(usb.read(DIEPCTL0 + 0x20) & (EPENA | EP_ACTIVE) == EP_ACTIVE,
              "interrupt endpoint 1 not configured and idle")
        for value, length in ((0x0301, REPORT_SIZE), (0x0300, REPORT_SIZE + 1)):
            usb.setup(struct.pack("<BBHHH", 0x21, 9, value, 0, length))
            self.wait(lambda: usb.read(DIEPCTL0) & STALL and usb.read(DOEPCTL0) & STALL,
                      f"reject SET_REPORT {value:04x}/{length}")
        check(self.control(0xA1, 1, 0x0300, length=REPORT_SIZE + 1) == bytes(REPORT_SIZE),
              "GET_REPORT did not recover after a malformed control request")

    def wheel_right(self):
        for phase in WHEEL_RIGHT:
            self.pins = phase
            target = self.pin_reads + 1
            self.wait(lambda: self.pin_reads >= target, "physical wheel sample")


class Live:
    def __init__(self, board, *, dac_id=None, audio=False):
        self.audio = audio
        self.board = board
        self.dac_id = dac_id
        self.sequence = 0x25FA

    def exchange(self, operation, reply, payload=b""):
        self.sequence += 1
        sequence = self.sequence.to_bytes(2, "little")
        request = (bytes((1, operation)) + sequence + payload).ljust(REPORT_SIZE, b"\0")
        self.board.control(0x21, 9, 0x0300, length=REPORT_SIZE, payload=request)
        result = self.board.control(0xA1, 1, 0x0300, length=REPORT_SIZE)
        check(len(result) == REPORT_SIZE and result[:4] == bytes((1, reply)) + sequence,
              f"invalid Live reply to opcode {operation} sequence {self.sequence:#x}: {result.hex()}")
        return result[4:]

    def status(self, oled_healthy):
        status = self.exchange(1, 0x81)
        check(status[4] == (int(oled_healthy) | int(self.audio) << 1) and not any(status[5:]),
              f"invalid status flags or padding {status.hex()}")
        return int.from_bytes(status[:4], "little")

    def frame(self, oled_healthy, expected, *, after=None):
        # An input can be acknowledged while the previous OLED redraw is
        # still in flight. Wait for the next revision before snapshotting.
        for _ in range(128):
            revision = self.status(oled_healthy)
            if revision != after:
                break
        else:
            raise ValueError(f"frame did not advance beyond revision {after}")
        chunks = []
        for index in range(16):
            page = self.exchange(3, 0x83, bytes((index,)))
            check(int.from_bytes(page[:4], "little") == revision and page[4] == index
                  and not any(page[37:]), f"incoherent frame page {index}: {page.hex()}")
            chunks.append(page[5:37])
        check(self.status(oled_healthy) == revision, "revision changed during snapshot")
        check(b"".join(chunks) == expected, f"mirrored pixels differ at revision {revision}")
        return revision

    def input(self, event):
        check(not any(self.exchange(2, 0x82, event)), "unexpected input ACK payload")

    def diagnostics(self, oled_healthy, revision, inputs, *, loader=False):
        data = (self.exchange(5, 0x85, b"EchoLab Loader") if loader else
                self.exchange(4, 0x84))
        uptime, actual_inputs, actual_revision, flags = struct.unpack_from("<IIIB", data)
        check(uptime > 0 and actual_inputs == inputs and actual_revision == revision,
              f"unexpected diagnostics {uptime} ms, {actual_inputs} inputs, revision {actual_revision}")
        expected_id = bytes(4) if self.dac_id is None else b"\x01" + self.dac_id
        check(flags == (int(oled_healthy) | int(self.audio) << 1) and data[13:17] == expected_id and not any(data[17:]),
              f"invalid diagnostics flags, DAC ID, or padding: {data[12:].hex()}")
        return uptime


def check_hid_report(report):
    """Check the short items that define the sole application and feature."""
    usage_page = usage = report_size = report_count = None
    collections = features = 0
    cursor = 0
    while cursor < len(report):
        prefix = report[cursor]
        size = (0, 1, 2, 4)[prefix & 3]
        check(prefix != 0xFE and cursor + 1 + size <= len(report), "malformed HID item")
        value = int.from_bytes(report[cursor + 1:cursor + 1 + size], "little")
        cursor += 1 + size
        tag = prefix & 0xFC
        if tag == 0x04:
            usage_page = value
        elif tag == 0x08:
            usage = value
        elif tag == 0x74:
            report_size = value
        elif tag == 0x94:
            report_count = value
        elif tag == 0xA0:
            check((usage_page, usage, value, collections) == (0xFF31, 1, 1, 0),
                  "invalid vendor HID application collection")
            collections += 1
        elif tag == 0xB0:
            check(collections == 1 and cursor < len(report) and report_size == 8
                  and report_count == REPORT_SIZE and value & 0x07 == 0x02,
                  "expected a 64-byte data/variable/absolute feature")
            features += 1
        elif tag in (0x80, 0x90, 0x84, 0xA4, 0xB4):
            raise ValueError("unexpected HID Input, Output, Report ID or global stack item")
    check(collections == features == 1 and report[-1] == 0xC0, "expected one unnumbered feature")


def verify_loader(live, revision, inputs):
    board = live.board
    check(not any(live.exchange(5, 0xFF, b"EchoLab LoadeR")), "bad loader token accepted")
    target = board.ticks + 510
    board.wait(lambda: board.ticks >= target, "malformed Loader request grace period")
    check(not board.reset_writes, "malformed Loader request initiated a reset")
    uptime = live.diagnostics(False, revision, inputs, loader=True)
    check(not board.reset_writes, "Loader acknowledgement was not sent before reset")
    acknowledged = board.ticks
    board.wait(lambda: board.reset_at is not None, "deferred Loader reset")
    expected = [(REMAP, 1 << 24), (VTOR, 0), (PMU_SYS_REG3, 0xFFFF18AF), (AIRCR, 0x05FA0004)]
    check([(address, value) for address, value, _ in board.reset_writes] == expected,
          f"invalid Loader reset writes {board.reset_writes}")
    reset_ms = board.reset_at * 400 // 1000
    check(acknowledged < board.reset_at and 200 <= reset_ms - uptime <= 201,
          f"Loader reset at {reset_ms} ms, request served at {uptime} ms")
    print("Loader: rejected invalid token, returned diagnostics, reset after 200 ms")


def reference(host, *events):
    result = bytes.fromhex(subprocess.check_output([host, *events], text=True))
    check(len(result) == 512 and any(result), "invalid native reference framebuffer")
    return result


def exercise(board, host, *, startup=None, dac_id=None):
    oled_healthy = board.panel.ack
    board.enumerate()
    board.wait(lambda: len(board.panel.packets) >= (43 if oled_healthy else 1), "OLED startup")
    live = Live(board, dac_id=dac_id)
    home, notes, editor = (reference(host, *events) for events in
                           ((), ("right",), ("right", "select")))
    check(len({home, notes, editor}) == 3, "test events must produce distinct frames")
    initial = live.frame(oled_healthy, home if startup is None else startup)
    uptime = live.diagnostics(oled_healthy, initial, 0)
    if startup is not None:
        check(startup != home, "startup reference matches the menu")
        check(not any(live.exchange(2, 0xFF, b"\xff")), "invalid input Error payload")
        target = board.ticks + 510
        board.wait(lambda: board.ticks >= target, "RX startup frame without input")
        check(live.frame(oled_healthy, startup) == initial, "RX startup revision changed without input")
        live.diagnostics(oled_healthy, initial, 0)
    live.input(b"\x01" + struct.pack("<i", 1))
    moved = live.frame(oled_healthy, notes, after=initial)
    check(live.diagnostics(oled_healthy, moved, 1) >= uptime, "diagnostic uptime went backwards")
    live.input(b"\x02")
    selected = live.frame(oled_healthy, editor, after=moved)
    live.input(b"\x03")
    backed = live.frame(oled_healthy, notes, after=selected)
    live.input(b"\x01" + struct.pack("<i", -1))
    returned = live.frame(oled_healthy, home, after=backed)
    live.diagnostics(oled_healthy, returned, 4)
    board.wheel_right()
    final = live.frame(oled_healthy, notes, after=returned)
    if oled_healthy:
        board.wait(lambda: len(board.panel.packets) >= 43 + 5 * 16, "last OLED frame")
        packets = board.panel.packets
        pixels = b"".join(packet[2:] for packet in packets if packet.startswith(b"\x78\x40"))
        check(pixels[-512:] == notes[::-1].translate(REVERSE_BITS), "OLED differs from USB mirror")
    check(not any(live.exchange(3, 0xFF, b"\x10")), "invalid page Error payload")
    check(live.status(oled_healthy) == final, "malformed page changed current revision")
    check(board.reset_at is None, "unexpected system reset")
    print(f"OLED {'ACK' if oled_healthy else 'NACK'}: enumerated HID, mirrored all 512 bytes "
          "per frame, applied remote input and sampled physical wheel")
    if not oled_healthy:
        check(board.panel.packets == [b"\x78"] and board.panel.bits is None
              and board.panel.acks_read == 1, "unexpected OLED traffic after the address NACK")
        verify_loader(live, final, 4)


def load_image(elf, *, profile="menu"):
    code = elf_rx(elf.read_bytes(), profile=profile)
    reset, fault = struct.unpack_from("<II", code, 4)
    print(f"Cortex-M3 RX {len(code)} bytes, SP {TOP:#010x}, Reset {reset:#010x}")
    return code, reset, fault


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path, help="thumbv7m-none-eabi menu ELF")
    parser.add_argument("host", type=Path, help="matching native menu renderer")
    args = parser.parse_args()
    image = load_image(args.elf)
    for oled_healthy in (True, False):
        exercise(Board(image, oled_healthy), args.host)


if __name__ == "__main__":
    try:
        main()
    except (ELFError, OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"verification failed: {error}") from error
