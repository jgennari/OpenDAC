"""Verify DAC ID, state, and mute transactions, wake cleanup, and OLED reports in Unicorn."""

from dataclasses import dataclass, field
import struct
import subprocess

from wake_verify import (
    CODEC_DATA, CODEC_DIR, CODEC_INPUT, CODEC_MUX, MUTE_DIR, POWER, SCL, SDA,
    UC_MEM_READ, WakeRegisters, check, emulate,
)

LINES = SCL | SDA
DELAY = 256
CLOCK_POLLS = 1024
ID_SELECTORS = (0x010000, 0x010001, 0x010002)
STATE_SELECTORS = ID_SELECTORS + (0x020000, 0x090001, 0x090002, 0x090003)
MUTE_SELECTORS = STATE_SELECTORS + (0x090003,) + STATE_SELECTORS[len(ID_SELECTORS):]


@dataclass
class Edge:
    direction: int
    hold: int = 0
    samples: int = 0
    peer_low: int = 0
    fault: str = ""
    idle_fault: int = 0
    reads: list[int] = field(default_factory=list)
    release_checked: bool = False


def waveform(data, nack, fault, selectors=ID_SELECTORS):
    """Encode the expected open-drain edges and the codec response at each clock."""
    edges = [Edge(0)]
    ack_index = 0
    for selector, byte in enumerate(data):
        register = selectors[selector]
        request = (0x66, register >> 16, (register >> 8) & 0xFF, register & 0xFF, 0x01)
        if byte is None:
            transactions = ((*request, 0xAB), ()),  # DAC mute write
        elif isinstance(byte, tuple):
            transactions = ((*request, *byte), ()),
        else:
            transactions = (
                (request, ()),
                ((0x67,), tuple((byte >> shift) & 1 for shift in range(7, -1, -1)) + (1,)),
            )
        for part, (sent, received) in enumerate(transactions):
            idle = edges[-1]
            if fault in (("idle SDA", selector, part), ("idle SCL", selector, part)):
                idle.idle_fault = SDA if fault[0] == "idle SDA" else SCL
                return edges

            bits = []
            stop = False
            for value in sent:
                bits.extend(((value >> shift) & 1, None) for shift in range(7, -1, -1))
                stop = ack_index == nack
                bits.append((1, int(stop)))
                ack_index += 1
                if stop:
                    break
            if not stop:
                bits.extend((1, bit) for bit in received)

            edges.extend((Edge(SDA, hold=DELAY), Edge(LINES)))
            for index, (master, peer) in enumerate((*bits, (0, None))):
                low = 0 if master else SDA
                if edges[-1].direction != (SCL | low):
                    edges.append(Edge(SCL | low))
                edges[-1].hold = DELAY
                edge = Edge(low, hold=DELAY, samples=2 if peer is not None or master else 1,
                            peer_low=SDA if peer == 0 else 0)
                edges.append(edge)
                if fault == ("timeout", selector, part) and index == 0:
                    edge.fault = "timeout"
                    edge.peer_low = SCL
                    edge.samples = CLOCK_POLLS
                    if low:
                        edges.append(Edge(0))
                    return edges
                if fault == ("contention", selector, part) and master and peer is None:
                    edge.fault = "contention"
                    edge.peer_low = SDA
                    return edges
                if index < len(bits):
                    edges.append(Edge(SCL | low))
            release = Edge(0, samples=1, fault="nack" if stop else "")
            edges.append(release)
            if fault == ("release", selector, part):
                release.fault = "release"
                release.peer_low = SDA
                return edges
            if stop:
                return edges
    return edges


class IdCodec:
    def __init__(self, io, data, nack, fault, selectors=ID_SELECTORS):
        self.io = io
        self.edges = waveform(data, nack, fault, selectors)
        self.index = 0
        self.since = None
        self.prechecks = set()

    def validate_edge(self):
        edge = self.edges[self.index]
        check(len(edge.reads) >= edge.samples, f"too few pad samples at codec edge {self.index}")
        if edge.fault == "timeout":
            check(len(edge.reads) == CLOCK_POLLS, "clock timeout exceeded its poll budget")
            check(all(b - a >= DELAY for a, b in zip(edge.reads, edge.reads[1:])),
                  "clock timeout retried without a delay")
        elif edge.samples >= 2:
            check(edge.reads[1] - edge.reads[0] >= DELAY,
                  "codec data or ACK sampled before the clock settled")
        elif edge.direction == 0 and edge.samples:
            check(edge.reads[0] - self.since >= DELAY, "codec STOP sampled before settling")
            if edge.fault != "release":
                check(edge.release_checked, "codec direction was not checked after STOP")

    def access(self, cpu, kind, address, value):
        edge = self.edges[self.index]
        now = self.io.nops
        if kind == UC_MEM_READ:
            if address == CODEC_INPUT:
                peer_low = edge.peer_low
                if edge.idle_fault and len(edge.reads) >= edge.samples + 1:
                    peer_low |= edge.idle_fault
                edge.reads.append(now)
                value = (self.io.values[address] & ~(LINES | POWER)) | (~(edge.direction | peer_low) & LINES)
                value |= self.values[CODEC_DATA] & self.values[CODEC_DIR] & POWER
            else:
                if edge.direction == 0:
                    if address == CODEC_MUX:
                        self.prechecks.clear()
                    elif address == CODEC_DIR and edge.samples and len(edge.reads) == edge.samples:
                        edge.release_checked = True
                    self.prechecks.add(address)
                value = self.values[address]
            cpu.mem_write(address, struct.pack("<I", value))
            return

        check(address == CODEC_DIR, f"unexpected codec write at {address:#x}")
        check((value ^ self.initial_dir) & ~LINES == 0, "unrelated GPIO2 direction changed")
        direction = value & LINES
        if direction == edge.direction:
            check(self.index + 1 < len(self.edges) or edge.fault in ("contention", "nack", "release"),
                  "unexpected codec direction write after the transaction ended")
            return
        self.validate_edge()
        check(not edge.hold or now - self.since >= edge.hold,
              f"codec edge {self.index} held for fewer than {edge.hold} NOPs")
        self.index += 1
        check(self.index < len(self.edges) and direction == self.edges[self.index].direction,
              f"unexpected codec direction {direction:#06x} at edge {self.index}")
        if edge.direction == 0 and direction == SDA:
            check({CODEC_MUX, CODEC_DIR, CODEC_DATA} <= self.prechecks,
                  "START preceded codec register prechecks")
            check(len(edge.reads) >= edge.samples + 2 and edge.reads[-1] - edge.reads[-2] >= DELAY,
                  "START preceded the delayed bus idle recheck")
            self.prechecks.clear()
        self.values[CODEC_DIR] = value
        self.since = now

    def finish(self):
        check(self.index == len(self.edges) - 1, "incomplete codec read waveform")
        self.validate_edge()
        edge = self.edges[self.index]
        if edge.idle_fault:
            check(len(edge.reads) == edge.samples + 2 and edge.reads[-1] - edge.reads[-2] >= DELAY,
                  "idle fault was not sampled after the delayed bus recheck")
        check(self.values[CODEC_DIR] == self.initial_dir and not self.initial_dir & LINES,
              "codec directions did not restore to their initial values")


def verify(image, host, state=False):
    normal = (0x43, 0x13, 0x1B)
    wrong = (0xA5, 0x5A, 0xCF)
    initial = {CODEC_DIR: 0x5BA54AA1, CODEC_DATA: 0xA7558A51, MUTE_DIR: 0xA5A5}
    selectors = STATE_SELECTORS if state else ID_SELECTORS
    if state:
        normal += (0xFE, 0x00, 0xFF, 0x81)
        cases = [
            (0, "HW 1.0.0 wake snapshot", (0x43, 0x13, 0x10, 0xFE, 0x78, 0x78, 0xA8),
             None, None, {}),
            (0, "state", normal, None, None, {}),
            (0, "state with unexpected power", (0x43, 0x13, 0x10, 0x15, 0xA5, 0x5A, 0x3C),
             None, None, initial),
            (10, "unexpected first ID byte", (0x42, 0x13, 0x1B), None, None, {}),
            (10, "unexpected second ID byte", (0x43, 0x12, 0x1B), None, None, {}),
            (10, "unexpected ID high nibble", (0x43, 0x13, 0x0B), None, None, {}),
        ]
    else:
        cases = [
            (0, "ID", normal, None, None, {}),
            (0, "unexpected ID including reserved bits", wrong, None, None, initial),
        ]
    for index in range(6 * len(selectors)):
        cases.append((1, f"NACK on transmitted byte {index + 1}", normal, index, None, {}))
    for code, name, selector, part in (
        (3, "idle SDA", 0, 0),
        (3, "idle SCL", 2, 1),
        (4, "timeout", 0, 0),
        (4, "timeout", 2, 1),
        (5, "release", 2, 1),
        (6, "contention", 1, 0),
    ):
        cases.append((code, name, normal, None, (name, selector, part), {}))

    last = len(selectors) - 1
    if state:
        cases.extend([
            (4, "timeout on final read", normal, None, ("timeout", last, 1), {}),
            (5, "release fault on final read", normal, None, ("release", last, 1), {}),
        ])
    cases.append((9, "wake cleanup fault after timeout", normal, None, ("timeout", last, 1), {}))

    label = "DAC state" if state else "DAC ID"
    verify_cases(image, host, label, cases, selectors)


def verify_mute(image, host):
    dac_id = (0x43, 0x13, 0x10)
    before = (0xFE, 0x78, 0x78, 0xA8)
    after = (0xFE, 0x78, 0x78, 0xAB)
    write_index = len(STATE_SELECTORS)
    normal = dac_id + before + (None,) + after
    cases = [
        (0, "mute", normal, None, None, {}),
        (0, "mute with reserved ID bits set", (0x43, 0x13, 0x1F) + normal[3:], None, None, {}),
    ]
    for status, name, offset, values in (
        (10, "ID", 0, dac_id),
        (11, "state before mute", len(dac_id), before),
        (12, "state after mute", write_index + 1, after),
    ):
        for index, value in enumerate(values, start=offset):
            mismatch = value ^ (0x10 if status == 10 and index == 2 else 1)
            data = normal[:index] + (mismatch,) + normal[index + 1:offset + len(values)]
            cases.append((status, f"unexpected {name} byte {index - offset + 1}", data, None, None, {}))

    for index in range(6 * len(MUTE_SELECTORS)):
        cases.append((1, f"NACK on transmitted byte {index + 1}", normal, index, None, {}))
    for location, selector, part in (
        ("on pre-mute read", write_index - 1, 1),
        ("on mute write", write_index, 0),
        ("on final read", len(MUTE_SELECTORS) - 1, 1),
    ):
        for status, fault in ((4, "timeout"), (5, "release")):
            cases.append((status, f"{fault} {location}", normal, None, (fault, selector, part), {}))

    verify_cases(image, host, "DAC mute", cases, MUTE_SELECTORS, dac_id + after)


def verify_cases(image, host, label, cases, selectors, success_data=None):
    frames = {}
    reverse_bits = bytes(int(f"{byte:08b}"[::-1], 2) for byte in range(256))
    for status, name, data, nack, fault, initial in cases:
        try:
            args = (status,) if status else (status, *(data if success_data is None else success_data))
            if args not in frames:
                frame = bytes.fromhex(subprocess.check_output([host, *map(str, args)], text=True))
                check(len(frame) == 512, "need a 512-byte host frame")
                frames[args] = frame[::-1].translate(reverse_bits)
            io = WakeRegisters(initial, probe=0, cleanup_fault=CODEC_DATA if status == 9 else None)
            io.codec = IdCodec(io, data, nack, fault, selectors)
            emulate(image, frames[args], io)
        except (subprocess.CalledProcessError, ValueError) as error:
            raise ValueError(f"{name} ({status}): {error}") from error
        print(f"{label} {name} ({status}): GPIO sequence and 512 OLED frame bytes verified")
