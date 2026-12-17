# /// script
# requires-python = ">=3.11"
# dependencies = ["pyelftools==0.32", "unicorn==2.1.4"]
# ///
"""Drive the linked Cortex-M3 menu with synthetic inputs and decode the OLED bus.

SysTick advances on reads, so this checks input logic, not hardware latency.
"""

import argparse
from pathlib import Path
import struct
import subprocess
import sys

from elftools.common.exceptions import ELFError
from elftools.elf.elffile import ELFFile
from unicorn import (
    UC_ARCH_ARM, UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE, UC_MEM_READ,
    UC_MODE_MCLASS, UC_MODE_THUMB, UC_PROT_EXEC, UC_PROT_READ, UC_PROT_WRITE,
    Uc, UcError,
)
from unicorn.arm_const import (
    UC_ARM_REG_PC, UC_ARM_REG_PRIMASK, UC_ARM_REG_SP, UC_CPU_ARM_CORTEX_M3,
)

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from hello.verify import (
    DATA, DIR, IMAGE, INPUT, LINES, MUX, PAGE, SCL, TOP, VTOR,
    Registers, check, expected_packets, inspect,
)

GPIO2 = 0x50030050
CTRL, LOAD, CURRENT = 0xE000E010, 0xE000E014, 0xE000E018
MASK = 0xFFFFFF
SETUP = [(CTRL, 0), (LOAD, MASK), (CURRENT, 0), (CTRL, 5)]
ADC, STATUS, CONTROL = 0x400D0000, 0x400D0004, 0x400D0008
CRU, REF = 0x40180000, 0x500100CC
ADC_SETUP = [
    (CRU + 0x2C, 0x00FF0017),
    (REF, 0x000E0006), (REF, 0x00700050), (REF, 0x00010001),
    (CRU + 0x80, 1 << 26), (CRU + 0xA4, 1 << 19), (CONTROL, 0),
]
RELEASED, POWER, PLAY = 0x02, 0x22, 0x00
# A physical detent ends halfway through the quadrature cycle.
RIGHT = [0x8002, 0xC002]
LEFT = [0x8002, RELEASED]
EVENTS = ["right", "left", "right", "select", "right", "back", "left", "play"]
ROCKER_EVENTS = ["back", "right", "right", "left", "select", "next", "previous",
                 "back", "left", "play", "back", "play"]
BOOT = 43  # 27 setup commands and four pages of four transactions each
FLUSH = 16


def references(host, events, fault=False):
    packets = []
    frames = []
    for i in range(len(events) + 1):
        flags = ["adc-fault"] if fault and i else []
        result = subprocess.check_output([host, *flags, *events[:i]], text=True)
        frame = bytes.fromhex(result)
        check(len(frame) == 512 and any(frame), f"invalid host frame {i}")
        frames.append(frame)
        # Wheel-left mounting reverses both page/column order and bits in each byte.
        mounted = bytes(int(f"{b:08b}"[::-1], 2) for b in reversed(frame))
        batch = expected_packets(mounted)
        packets.extend(batch if i == 0 else batch[-FLUSH:])
    (home_music, home_tone, reversed_home, tone_again, tone_440, tone_441,
     tone_back, music_back, music) = frames[:len(EVENTS) + 1]
    if fault:
        check(home_music[:104] == reversed_home[:104]
              and home_music[128:] == reversed_home[128:]
              and home_music[104:128] != reversed_home[104:128],
              "expected ADC fault overlay on restored Home")
    else:
        check(reversed_home == home_music, "wheel reversal must restore Home")
    check(tone_again == home_tone and music_back == reversed_home,
          "expected wheel navigation to restore the Home highlights")
    distinct = {reversed_home, home_tone, tone_440, tone_441, music}
    check(len(distinct) == 5, "expected distinct Home, Tone editor and Music frames")
    if fault:
        # The badge covers the changed digit in the Home header.
        check(tone_back == home_tone and home_music not in distinct,
              "expected the ADC badge on the restored Tone highlight")
    else:
        check(tone_back[128:] == home_tone[128:] and tone_back not in distinct,
              "expected Back to restore the Tone highlight with the edited frequency")
        distinct.add(tone_back)
    if "next" in events:
        (from_music, rocker_tone, rocker_notes, tone_restored, edit_restored,
         next_preset, previous_preset, from_tone, rocker_music, first_play,
         after_play, second_play) = frames[len(EVENTS) + 1:]
        check(from_music == rocker_music == after_play == home_music
              and first_play == second_play == music,
              "expected Play to open Music and Back to restore Home")
        check(rocker_tone == tone_restored == tone_back and from_tone == home_tone
              and rocker_notes not in distinct,
              "expected rocker navigation across Music, Tone and Notes on Home")
        check(edit_restored == tone_441 and previous_preset == tone_440
              and next_preset not in distinct | {rocker_notes},
              "expected preset changes in Tone")
    return packets


def inputs(panel, startup, adc):
    # Advance only on GPIO2 reads. Wait for actual STOPs, independent of
    # instruction counts and how frequently the bus polls during transfers.
    packets = panel.packets

    rest_phase = RELEASED

    def wait_for(target):
        # Bound a missed event even if the main loop keeps reading GPIO2.
        for _ in range(2048):
            if len(packets) >= target:
                return
            yield rest_phase
        raise ValueError(f"timed out waiting for packet {target}")

    def wait_frame(redraws):
        target = BOOT + redraws * FLUSH
        yield from wait_for(target)
        check(len(packets) == target, f"missed frame {redraws}")

    def quiet(count, message):
        check(len(packets) == count and panel.bits is None, message)

    yield from [startup] * 32
    yield from wait_frame(0)
    if adc:
        adc.raw = 1023  # Release the Loader key only after the first frame.
    yield from [RELEASED] * 64
    quiet(BOOT, "unexpected redraw after startup release")
    yield from RIGHT
    rest_phase = RIGHT[-1]
    yield from wait_for(BOOT + 1)
    # Reverse during the first redraw. Both complete frames must still arrive.
    yield from LEFT
    rest_phase = LEFT[-1]
    check(len(packets) < BOOT + FLUSH, "insufficient input polling during redraw")
    yield from wait_frame(2)

    def click(key, redraws, rest=RELEASED):
        # A 9.6 ms glitch must not select. Then press and debounce the release.
        yield from [key] * 24
        yield from [rest] * 32
        yield from [key] * 32
        yield from [rest] * 25
        quiet(BOOT + redraws * FLUSH, "action before debounced release")
        yield rest
        check(panel.bits is not None or len(packets) > BOOT + redraws * FLUSH,
              "no action at 10 ms release")
        yield from wait_frame(redraws + 1)

    yield from RIGHT
    rest_phase = RIGHT[-1]
    yield from wait_frame(3)
    yield from click(POWER | 0xC000, 3, rest_phase)
    yield from [0x4002, RELEASED]  # Continue right from the half-cycle phase.
    rest_phase = RELEASED
    yield from wait_frame(5)

    def hold_back(redraws):
        # 1375 intervals of 400 us span at least one 24-bit wrap. The first
        # sample starts the hold, so Back should redraw on sample 1376.
        key = POWER | rest_phase
        before = BOOT + redraws * FLUSH
        yield from [key] * 1375
        quiet(before, "Back before 550 ms")
        yield key
        check(panel.bits is not None or len(packets) > before, "no Back at 550 ms")
        yield from wait_frame(redraws + 1)
        yield from [rest_phase] * 64
        quiet(before + FLUSH, "extra action on hold release")

    yield from hold_back(5)
    yield from [0x4002, 0xC002]  # Move left from Tone to Music.
    rest_phase = 0xC002
    yield from wait_frame(7)
    if adc:
        adc.raw = 210  # Overlap GPIO Play with the ignored analog alias.
    yield from click(PLAY | 0xC000, 7, rest_phase)
    if adc:
        adc.raw = 1023
    yield from [rest_phase] * 100

    if not adc or adc.stuck:
        return

    def gesture(raw, before):
        adc.raw = raw
        yield from [rest_phase] * 100
        quiet(BOOT + before * FLUSH, f"early action for {raw}")
        adc.raw = 1020
        yield from wait_frame(before + 1)

    yield from hold_back(8)  # Return from Music before moving the Home highlight.
    # A short pulse, a sustained gap and a cross-band change all cancel.
    for raw, ticks in [(12, 20), (1023, 100), (184, 100), (1023, 100),
                       (20, 100), (100, 100), (1023, 100)]:
        adc.raw = raw
        yield from [rest_phase] * ticks
    quiet(BOOT + 9 * FLUSH, "spurious ladder action")
    yield from gesture(0, 9)
    yield from gesture(0, 10)
    yield from gesture(183, 11)
    yield from click(POWER | 0xC000, 12, rest_phase)
    yield from gesture(69, 13)
    yield from gesture(70, 14)
    yield from hold_back(15)
    yield from gesture(121, 16)
    adc.raw = 1023
    yield from click(PLAY | 0xC000, 17, rest_phase)
    yield from hold_back(18)
    yield from click(PLAY | 0xC000, 19, rest_phase)
    yield from [rest_phase] * 64


class Converter:
    """Delay completion, then delay stopped status by one more poll."""

    def __init__(self, stuck, probe, transient):
        self.spacing = 13 if probe else 25
        self.max_failures = 1 if probe else 3
        self.failures = 0
        self.transient = transient
        self.limit = 8192
        self.busy_at_retry = False
        self.ready_at = 3
        self.stuck = stuck
        self.raw = 0
        self.last = -25
        self.phase = "off"
        self.conversions = 0

    def access(self, kind, address, value, tick):
        if kind != UC_MEM_READ:
            check(address == CONTROL, "write outside ADC control")
            if self.phase == "retry":
                check(value == 0x39, "expected explicit channel 1 start")
                self.phase = "poll"
                self.ready_at = 1027
                return
            if self.phase == "off":
                check(value == 0x29 and tick - self.last >= (125 if self.failures else self.spacing), "bad start or scan interval")
                if self.transient:
                    self.stuck = self.conversions in (0, 1, 4, 5)
                self.last = tick
                self.polls = 0
                self.phase = "poll"
            else:
                check(value == 0, "ADC left powered")
                if self.stuck:
                    check(self.phase == "poll" and self.polls == self.limit, f"bad ADC timeout {self.phase} {self.polls}")
                    self.failures += 1
                    self.phase = "disabled" if self.failures >= self.max_failures else "off"
                else:
                    self.failures = 0
                    check(self.phase == "read", "stopped before reading ADC")
                    self.phase = "off"
                self.conversions += 1
                self.ready_at = 3
            return
        check(tick == self.last, "conversion left pending")
        if address == CONTROL:
            check(self.phase == "poll" and self.polls < self.limit, "unexpected ADC poll")
            self.polls += 1
            if self.polls == 1024 and (self.stuck or self.ready_at > 1024):
                self.phase = "check_idle"
                return 0x29
            if self.stuck or self.polls < self.ready_at:
                return 0x29
            self.phase = "status"
            return 0x69
        if address == STATUS:
            if self.phase == "check_idle":
                self.phase = "poll" if self.busy_at_retry else "retry"
                return int(self.busy_at_retry)
            check(self.phase == "status", "status without completion")
            busy = self.polls == self.ready_at
            self.phase = "poll" if busy else "ready"
            return int(busy)
        check(address == ADC and self.phase == "ready", "stale or repeated ADC data read")
        self.phase = "read"
        return self.raw | 0xFFFFFC00


class MenuRegisters(Registers):
    def __init__(self, nack, startup, adc):
        super().__init__(True)
        self.nack = nack
        self.adc = adc
        self.inputs = inputs(self.panel, startup, adc)
        self.sequence = SETUP + (ADC_SETUP if adc else [])
        self.setup = 0
        self.ticks = 0
        self.done = False
        self.sampling = False

    def access(self, cpu, kind, address, size, value, data):
        if address == VTOR:
            return super().access(cpu, kind, address, size, value, data)
        if self.setup < len(self.sequence) or address in (CURRENT, GPIO2, ADC, STATUS, CONTROL):
            check(size == 4 and cpu.reg_read(UC_ARM_REG_PRIMASK) == 1 and VTOR in self.values,
                  f"invalid access at {address:#x}")
            if self.setup < len(self.sequence):
                check(kind != UC_MEM_READ and (address, value) == self.sequence[self.setup],
                      f"unexpected setup step {self.setup} at {address:#x}")
                self.setup += 1
                return
            if address in (ADC, STATUS, CONTROL):
                check(self.adc and not self.sampling, "unexpected ADC access")
                result = self.adc.access(kind, address, value, self.ticks)
                if result is not None:
                    cpu.mem_write(address, struct.pack("<I", result))
                return
            check(kind == UC_MEM_READ, f"unexpected write to {address:#x}")
            if address == CURRENT:
                # Synthetic 48 MHz, one 400 us interval per timer read.
                check(not self.sampling, "missing GPIO2 sample")
                self.sampling = True
                self.ticks += 1
                value = (-19200 * self.ticks) & MASK
            else:
                check(self.sampling, "GPIO2 read without timestamp")
                self.sampling = False
                check(self.panel.bits is None or self.values[DIR] & SCL, "polled during high SCL")
                value = next(self.inputs, None)
                if value is None:
                    self.done = True
                    cpu.emu_stop()
                    return
            cpu.mem_write(address, struct.pack("<I", value))
            return
        if address == INPUT:
            self.panel.ack = self.panel.acks_read + 1 != self.nack
        super().access(cpu, kind, address, size, value, data)


def probe_inputs(panel, adc, readings):
    for i, (raw, pins) in enumerate(readings):
        if raw is None:
            adc.stuck = True
        else:
            adc.raw = raw
        target = BOOT + i * FLUSH
        for _ in range(2400):
            if len(panel.packets) == target:
                break
            yield pins
        else:
            raise ValueError(f"missing probe frame {i}")
    yield from [pins] * 500


def probe_packets(host, readings, stuck):
    packets = []
    for raw, pins in readings:
        result = subprocess.check_output(
            [host, "err41" if stuck or raw is None else str(raw), str(pins)], text=True)
        frame = bytes.fromhex(result)
        check(len(frame) == 512 and any(frame), "invalid probe reference")
        mounted = bytes(int(f"{b:08b}"[::-1], 2) for b in reversed(frame))
        batch = expected_packets(mounted)
        packets.extend(batch[-FLUSH:] if packets else batch)
    return packets


def emulate(image, expected, nack=None, startup=RELEASED, rocker=False, stuck=False, probe=None, retry=False, busy=False, transient=False):
    code, reset, _, fault = image
    cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
    cpu.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M3)
    cpu.mem_map(IMAGE, (len(code) + PAGE - 1) // PAGE * PAGE, UC_PROT_READ | UC_PROT_EXEC)
    cpu.mem_write(IMAGE, code)
    cpu.mem_map(TOP - PAGE, PAGE, UC_PROT_READ | UC_PROT_WRITE)
    adc = Converter(stuck, bool(probe), transient) if rocker else None
    for address in (DATA, MUX, GPIO2, VTOR) + ((ADC, CRU) if adc else ()):
        cpu.mem_map(address & -PAGE, PAGE, UC_PROT_READ | UC_PROT_WRITE)
    io = MenuRegisters(nack, startup, adc)
    if adc and not stuck:
        adc.ready_at = 1100 if retry else 600
        adc.busy_at_retry = busy
    if probe:
        io.inputs = probe_inputs(io.panel, adc, probe)
    cpu.hook_add(UC_HOOK_MEM_READ | UC_HOOK_MEM_WRITE, io.access,
                 begin=IMAGE + len(code), end=0xFFFFFFFF)
    cpu.reg_write(UC_ARM_REG_SP, TOP)
    try:
        cpu.emu_start(reset, fault - 1, count=100_000_000 if rocker else 40_000_000)
        if nack:
            check(cpu.reg_read(UC_ARM_REG_PC) == fault - 1 and not io.done, "fault not reached")
            cpu.emu_start(fault, 0, count=4)
            check(cpu.reg_read(UC_ARM_REG_PC) == fault + 1 and cpu.reg_read(UC_ARM_REG_SP) == TOP,
                  "fault loop or stack mismatch")
        else:
            check(io.done, "did not finish input trace")
    except (UcError, ValueError) as error:
        raise ValueError(f"PC {cpu.reg_read(UC_ARM_REG_PC):#x}, {io.ticks} ticks, "
                         f"{len(io.panel.packets)} packets: {error}") from error

    check(cpu.reg_read(UC_ARM_REG_PRIMASK) == 1, "interrupts enabled")
    check(io.values[DIR] & LINES == 0 and io.panel.bits is None, "bus not released")
    actual = io.panel.packets
    check(len(actual) == len(expected), f"expected {len(expected)} transactions, got {len(actual)}")
    for i, (packet, wanted) in enumerate(zip(actual, expected)):
        check(packet == wanted, f"transaction {i} differs from host reference")
    check(io.panel.acks_read == sum(map(len, expected)), "incorrect ACK sample count")
    if adc:
        stuck = stuck or bool(probe and probe[-1][0] is None)
        check(adc.phase == ("disabled" if stuck else "off"), "ADC not shut down")
        if not nack:
            check(adc.conversions > 0, "missing ADC activity")
            print(f"ADC: {adc.conversions} conversions, timeout={stuck}")
    if nack:
        print(f"NACK at byte {nack}: STOP, released bus, fault loop")
    else:
        print(f"ACK: {len(actual)} transactions, {io.ticks} SysTick reads, "
              f"{1 + (len(actual) - BOOT) // FLUSH} frames match host")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--probe", action="store_true")
    parser.add_argument("--rocker", action="store_true", help="require channel 1 ADC input")
    parser.add_argument("elf", type=Path)
    parser.add_argument("host", type=Path, help="native menu reference executable")
    args = parser.parse_args()
    with args.elf.open("rb") as file:
        image = inspect(ELFFile(file))
    print(f"Cortex-M3 RX {len(image[0])} bytes, SP {TOP:#010x}, Reset {image[1]:#010x}")
    if args.probe:
        good = [(1018, RELEASED), (0, RELEASED), (121, RELEASED), (1023, PLAY),
                (1023, 0xc002)]
        for stuck, readings in [(False, good),
                                (False, [(1023, RELEASED), (None, RELEASED), (None, PLAY)]),
                                (True, [(0, RELEASED), (0, PLAY)])]:
            expected = probe_packets(args.host, readings, stuck)
            emulate(image, expected, rocker=True, stuck=stuck, probe=readings)
        for busy in (True, False):
            emulate(image, probe_packets(args.host, good, False), rocker=True,
                    probe=good, retry=True, busy=busy)
        emulate(image, [b"\x78"], nack=1, rocker=True, probe=good)
        return
    packets = references(args.host, EVENTS + (ROCKER_EVENTS if args.rocker else []))
    emulate(image, packets, rocker=args.rocker, retry=args.rocker)
    if args.rocker:
        emulate(image, packets, rocker=True, transient=True)
        emulate(image, references(args.host, EVENTS, fault=True), rocker=True, stuck=True)
    emulate(image, [b"\x78"], nack=1, rocker=args.rocker)
    # Both keys held at entry must be ignored. Reject a pixel byte on the
    # first wheel redraw, after three page commands.
    page = BOOT + 3
    partial = packets[:page] + [packets[page][:17]]
    emulate(image, partial, nack=sum(map(len, partial)), startup=0x20, rocker=args.rocker)


if __name__ == "__main__":
    try:
        main()
    except (ELFError, OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"verification failed: {error}") from error
