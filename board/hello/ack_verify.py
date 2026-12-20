"""Verify the Hello address-only codec probe and its OLED report in Unicorn."""

from collections import Counter
import struct

from verify import UC_MEM_READ, check


CODEC_DATA, CODEC_DIR, CODEC_INPUT = 0x50030000, 0x50030004, 0x50030050
CODEC_MUX = 0x50010044
SDA, SCL = 1 << 12, 1 << 13
PINS = SDA | SCL


def waveform():
    """Master direction changes for START, address, ACK clock, and STOP."""
    states = [SDA, PINS]
    address = tuple((0x66 >> shift) & 1 for shift in range(7, -1, -1))
    for bit in (*address, 1, 0):
        drive = 0 if bit else SDA
        for state in (drive | SCL, drive, drive | SCL):
            if state != states[-1]:
                states.append(state)
    return states[:-1] + [0]  # Release SDA while SCL is high for STOP.


class Codec:
    def __init__(self, code, initial):
        self.code = code
        self.values = {
            CODEC_DATA: 0xA7558A55, CODEC_DIR: 0x5BA54AA5, CODEC_MUX: 0xA0A5,
        }
        self.values.update(initial)
        self.initial_dir = self.values[CODEC_DIR]
        self.states = []
        self.samples = Counter()
        self.reads = Counter()
        self.last = None
        self.rises = 0
        self.stops = 0
        self.writes = 0
        self.stuck = initial.get(CODEC_INPUT, 0)
        self.expected = waveform() if code in (0, 1, 5) else []
        if code == 4:
            self.expected = [SDA, PINS, SDA, 0]  # First clock held low until timeout.
        elif code == 6:
            self.expected = [SDA, PINS, SDA, PINS, SCL, 0]  # First released data bit held low.

    def levels(self):
        direction = self.values[CODEC_DIR]
        peer = SDA if self.code != 1 and self.rises == 9 and not direction & SCL else 0
        return ~(direction | self.stuck | peer) & PINS

    def access(self, cpu, kind, address, value):
        if kind == UC_MEM_READ:
            self.reads[address] += 1
            if address == CODEC_INPUT:
                check(self.code != 2, "sampled GPIO2 before checking the preconditions")
                self.samples[len(self.states)] += 1
                value = 0x4805 | self.levels()
            else:
                value = self.values[address]
            cpu.mem_write(address, struct.pack("<I", value))
            self.last = address
            return

        self.writes += 1
        check(address == CODEC_DIR and self.code not in (2, 3), "unexpected GPIO2 write")
        check(self.last == CODEC_DIR, "GPIO2 direction write lacked a fresh read")
        self.last = None
        check((value ^ self.initial_dir) & ~PINS == 0, "unrelated GPIO2 pin changed")
        before = self.values[CODEC_DIR] & PINS
        after = value & PINS
        if before == after:
            return
        index = len(self.states)
        check(index < len(self.expected) and self.expected[index] == after,
              f"unexpected codec direction {after:#06x} at edge {index + 1}")
        if index == 0:
            check(all(self.reads[reg] for reg in (CODEC_DATA, CODEC_DIR, CODEC_MUX))
                  and self.samples[0] >= 2, "START preceded codec idle/precondition checks")
        old_levels = self.levels()
        if before & SCL and not after & SCL:
            self.rises += 1
            if self.code == 4:
                self.stuck = SCL
            elif self.code == 6 and self.rises == 2:
                self.stuck = SDA
        elif before == SDA and after == 0 and self.code == 5:
            self.stuck = SDA
        self.values[CODEC_DIR] = value
        self.states.append(after)
        if old_levels == SCL and self.levels() == PINS:
            self.stops += 1

    def finish(self):
        check(self.states == self.expected, "incomplete codec waveform")
        check(self.stops == int(self.code in (0, 1)), "unexpected codec STOP count")
        if self.code in (2, 3):
            check(not self.writes, "wrote GPIO2 after precondition/idle check failed")
            if self.code == 3:
                check(self.samples[0], "idle was not sampled")
            return

        check(self.values[CODEC_DIR] & PINS == 0, "codec pins still driven")
        rises = [
            index for index, (before, after) in enumerate(zip(self.states, self.states[1:]), 2)
            if before & SCL and not after & SCL
        ]
        for index in rises:
            check(self.samples[index], f"codec SCL not sampled after edge {index}")
        if self.code in (0, 1, 5):
            check(self.samples[rises[8]] >= 2, "codec ACK was not sampled after clock rose")
            check(self.samples[len(self.states)], "codec release was not sampled")
        if self.code == 4:
            check(self.samples[rises[0]] >= 2, "codec clock did not wait for release")
