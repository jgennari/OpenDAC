"""Verify local bench controls and uploaded plans on the Thumb menu under Unicorn."""
import argparse
from pathlib import Path
import struct
import subprocess

import live_amp_verify as amp
from id_verify import IdCodec
from live_rail_verify import RailBoard, RailRegisters, quiet
from live_rx_verify import DAC_ID
from live_verify import GOTGCTL, RESET, Live, PAGE, TOP, load_image, reference, verify_loader
from rx_cases import cases
from wake_verify import check

STATUS = b"BENCH\0"
STOP = b"BENCH\2"
IDLE, PLAYING, COMPLETE, FAULT, REJECTED, MUTED, TIMED = range(7)
WHEEL_RIGHT = b"\x01" + struct.pack("<i", 1)
SELECT, BACK, PLAY = b"\x02", b"\x03", b"\x04"
READY_CHECKSUM = 0x994e8564
TICK_US = 400


def command(live, payload=STATUS):
    data = live.exchange(11, 0x8b, payload)
    check(data[:5] == b"BENCH" and not any(data[16:]), f"bad bench status {data.hex()}")
    return struct.unpack_from("<BBBIHH", data, 5)


def initial(live):
    result = command(live)
    check(result == (IDLE, 0, 0, 0, 0, 0), f"expected initial bench status, got {result}")


def mirrored_frame(live, *, after=None):
    for _ in range(128):
        revision = live.status(False)
        if revision != after:
            break
    else:
        raise ValueError(f"bench mirror did not advance beyond revision {after}")
    pixels = bytearray()
    for index in range(16):
        page = live.exchange(3, 0x83, bytes((index,)))
        check(page[:5] == struct.pack("<IB", revision, index) and not any(page[37:]),
              f"incoherent bench mirror page {index}: {page.hex()}")
        pixels.extend(page[5:37])
    check(live.status(False) == revision, "bench mirror changed during snapshot")
    return revision, bytes(pixels)


def boot(image, rx_host, fixture_host):
    status, transactions, result, fault = next(case[1:] for case in cases() if case[0] == "no flags")
    board = RailBoard(image, status, transactions, fault)
    if len(image[0]) == 65536:
        from live_size_verify import map_scratch
        map_scratch(board)
    else:
        board.cpu.mem_write(TOP - PAGE, b"\xa5" * PAGE)
    board.wait(lambda: board.menu_started, "100 ms RX proof before menu startup",
               steps=1, instructions=16_000_000)
    board.enumerate()
    board.wait(lambda: board.panel.acks_read == 1, "OLED startup")
    live = Live(board, dac_id=DAC_ID)
    revision = live.status(False)
    live.diagnostics(False, revision, 0)
    initial(live)
    request, _ = fixture(fixture_host, "reference")
    check(command(live, request)[0] == REJECTED, "Home accepted a scope upload")
    quiet(board, "scope upload outside the editor")
    initial(live)
    live.input(SELECT)
    revision, _ = mirrored_frame(live, after=revision)
    quiet(board, "Home Select entered the idle bench editor")
    initial(live)
    live.diagnostics(False, revision, 1)
    return live, reference(rx_host, *map(str, (status, *result)))


class BenchRegisters(amp.AmpRegisters):
    def __init__(self, startup, fault):
        super().__init__(startup, fault, bench=True)

    def finish(self):
        # Keep the amp transcript and GPIO/clock checks. The PCM oracle below
        # comes from the simulator instead of the legacy fixed-frequency loop.
        RailRegisters.finish(self)
        check(self.prefill and self.refilled and len(self.tx_words) % 2 == 0,
              "missing stereo TX service")

    def compare(self, expected, frames, *, actual=None):
        if actual is None:
            actual = self.tx_words
        reference = expected[:frames * 2]
        if frames and frames * 2 < len(expected):
            last = [word if word < 2**31 else word - 2**32 for word in reference[-2:]]
            reference.extend(((word >> 6) * scale) & 0xffffffff
                             for scale in reversed(range(min(64, 96000 - frames))) for word in last)
        if not any(reference):
            check(len(actual) >= len(reference) + 64 and not any(actual),
                  "silent plan emitted nonzero PCM or lacked the silent guards")
            return
        start = next((i for i, word in enumerate(actual) if word), -1)
        start -= next(i for i, word in enumerate(reference) if word)
        end = start + len(reference)
        check(start >= 32 and start % 2 == 0 and actual[start:end] == reference,
              f"stereo TX differs from desktop renderer at offset {start} for {frames} frames")
        check(not any(actual[end:]) and len(actual) >= end + 32, "missing zero tail")


class SessionRegisters(BenchRegisters):
    def __init__(self, startup, fault):
        super().__init__(startup, fault)
        # Repeat the guarded playback sequence inside the original power and TX window.
        transactions, _, _, _ = amp.cycle_transcript(fault, bench=True)
        first = transactions.index(amp.write(0x090001, 0x24))
        resume = transactions.index(amp.write(0x010010, 0x99), first)
        playback = transactions[first:resume]
        extra_stops = [edge + self.stops[resume - 1] - self.stops[first - 1]
                       for edge in self.stops[first:resume]]
        self.muted_edges = (self.stops[resume - 1], extra_stops[-1])
        self.second_burst = extra_stops[playback.index((amp.PCM, 0xAC))]
        shift = self.muted_edges[1] - self.muted_edges[0]
        self.sample_end += shift
        self.delays = {(edge + shift if edge > self.muted_edges[0] else edge): delay
                       for edge, delay in self.delays.items()}
        self.stops[resume:] = extra_stops + [edge + shift for edge in self.stops[resume:]]
        transactions[resume:resume] = playback
        selectors, data = zip(*transactions, strict=True)
        initial_dir = self.codec.initial_dir
        self.codec = IdCodec(self, data, None, None, selectors)
        self.codec.values = self.values
        self.codec.initial_dir = initial_dir

    def access(self, cpu, kind, address, size, value, user):
        if self.codec.index >= self.muted_edges[0]:
            self.burst_edge = self.second_burst
        super().access(cpu, kind, address, size, value, user)


def fixture(host, spec):
    blob = subprocess.check_output([host, spec])
    check(blob[:4] == b"\x01\x0b\0\0" and blob[4:10] == b"BENCH\1"
          and 64 < len(blob) <= 64 + 96000 * 8 and len(blob) % 8 == 0, "bad host fixture")
    return blob[4:64], list(struct.unpack_from(f"<{(len(blob)-64)//4}I", blob, 64))


def screen_guards(live):
    board = live.board
    revision, ready = mirrored_frame(live)
    checksum = 0x811c9dc5
    for byte in ready:
        checksum = ((checksum ^ byte) * 0x01000193) & 0xffffffff
    check(checksum == READY_CHECKSUM, "unexpected deploy health checksum")

    def dwell(ticks):
        end = board.ticks + ticks
        board.wait(lambda: board.ticks >= end, "screen dwell", steps=20000, instructions=4096)

    board.wheel_right()
    revision, physical = mirrored_frame(live, after=revision)
    live.input(b"\x01" + struct.pack("<i", -1))
    revision, restored = mirrored_frame(live, after=revision)
    check(physical != ready and restored == ready, "physical and Live wheel disagree")
    for interruption in ("stop", "reset", "disconnect"):
        live.input(SELECT)
        check(mirrored_frame(live)[1] != ready, "expected arm before " + interruption)
        if interruption == "stop":
            command(live, STOP)
        else:
            if interruption == "disconnect":
                read = board.usb.read
                board.usb.read = lambda offset: 0 if offset == GOTGCTL else read(offset)
                dwell(75)
                board.usb.read = read
                live.input(PLAY)
                quiet(board, "reconnect requires enumeration")
            board.usb.interrupts |= RESET
            board.wait(lambda: not board.usb.interrupts & RESET, "USB reset")
            board.enumerate()
        live.input(PLAY)
        quiet(board, "stale arm after " + interruption)
        initial(live)
        check(mirrored_frame(live)[1] == ready, "arm survived " + interruption)

    live.input(b"\x06")  # Previous from frequency selects silent Bench Test.
    dwell(2800)
    live.input(PLAY)
    revision, paused = mirrored_frame(live)
    dwell(3000)
    check(mirrored_frame(live) == (revision, paused), "preview failed to pause")
    live.input(PLAY)
    dwell(3000)
    live.input(PLAY)
    check(mirrored_frame(live)[1] != paused, "preview stage did not advance")
    live.input(b"\x03")
    check(mirrored_frame(live)[1] == ready, "Back did not exit preview")
    initial(live)
    print("Physical wheel, arm cancellation, USB reset, disconnect and silent preview passed", flush=True)


def local_controls(live, host, proof, *, inputs):
    board = live.board
    revision, ready = mirrored_frame(live)
    check(ready != proof, "editor is still showing the RX proof")

    # The Live mirror stores the upright OLED pixels in 128-byte pages.
    # Compare the full frame with just the hundreds digit changed to a one.
    digit_one = bytes((0, 0x42, 0x7f, 0x40, 0))
    digit_zero = bytes((0x3e, 0x41, 0x41, 0x41, 0x3e))
    frequency_pixels = b"\0".join([digit_one] + [digit_zero] * 3)
    check(ready[128:256].count(frequency_pixels) == 1, "bench mirror did not start at 1000 Hz")
    frequency = ready.index(frequency_pixels, 128, 256)
    hundreds = frequency + 6

    def send(event):
        nonlocal inputs
        live.input(event)
        inputs += 1

    send(WHEEL_RIGHT)
    revision, edited = mirrored_frame(live, after=revision)
    check(edited == ready[:hundreds] + digit_one + ready[hundreds + 5:],
          "one wheel detent did not change only 1000 Hz to 1100 Hz in the mirror")

    send(PLAY)
    quiet(board, "unarmed local Play")
    initial(live)
    check(mirrored_frame(live) == (revision, edited), "unarmed Play changed the bench mirror")

    send(SELECT)
    arm_tick = board.ticks
    armed_revision, armed = mirrored_frame(live, after=revision)
    check(armed[:128] != edited[:128] and armed[128:] == edited[128:],
          "Select did not change the bench arm banner")
    board.wait(lambda: board.ticks >= arm_tick + 4_000_000 // TICK_US,
               "armed dwell", steps=12000, instructions=8192)
    check(live.status(False) == armed_revision, "local arm expired early")
    board.wait(lambda: board.ticks >= arm_tick + 5_100_000 // TICK_US,
               "local arm expiry", steps=12000, instructions=8192)
    revision, expired = mirrored_frame(live, after=armed_revision)
    check(expired == edited, "expired arm did not restore the ready bench mirror")
    send(PLAY)
    quiet(board, "expired local Play")
    initial(live)

    _, expected = fixture(host, "wave=sine hz=1100 attenuation=18 route=stereo ms=500")
    total_frames = 24_000
    check(len(expected) == total_frames * 2 and any(expected), "invalid local bench PCM fixture")
    for run_id, stop in enumerate((False, True), 1):
        send(SELECT)
        armed_revision, armed_again = mirrored_frame(live, after=revision)
        check(armed_again == armed, "Select did not rearm the edited bench case")
        model = BenchRegisters(board.rx, False)
        board.pending_rail = model
        send(PLAY)
        queued = command(live)
        check(queued == (PLAYING, 0, 0, 0, 0, run_id), f"local Play did not queue the run {queued}")
        if stop:
            board.wait(lambda: any(model.tx_words[-16:]) or model.done,
                       "first nonzero local PCM", steps=12000, instructions=8192)
            progress = command(live)
            check(progress[0] == PLAYING and 0 < progress[3] < total_frames,
                  f"local run was not playing before Stop {progress}")
            send(PLAY)
        board.wait(lambda: model.done, "local bench teardown", steps=50000, instructions=8192)
        result = command(live)
        state, code, cleanup, frames, underruns, actual_id = result
        check((state, code, cleanup, underruns, actual_id) == (COMPLETE, 0, 0, 0, run_id),
              f"local bench did not complete cleanly {result}")
        check(0 < frames < total_frames if stop else frames == total_frames,
              f"incorrect local bench frame count {result}")
        model.compare(expected, frames)
        revision, completed = mirrored_frame(live, after=armed_revision)
        check(completed == edited, "local teardown did not restore the edited bench mirror")
        print(f"Local 1100 Hz: stop={stop} result={result}", flush=True)

    live.diagnostics(False, revision, inputs)
    print("Local bench: mirrored the wheel edit and arm expiry; unarmed Play remained idle", flush=True)
    return inputs


def cycle(live, host, spec, fault=False, stop=False):
    board = live.board
    payload, expected = fixture(host, spec)
    model = BenchRegisters(board.rx, fault)
    board.pending_rail = model
    queued = command(live, payload)
    check(queued[:5] == (PLAYING, 0, 0, 0, 0), f"run not queued {queued}")
    check(command(live, payload)[0] == REJECTED, "accepted overlapping run")
    if stop:
        board.wait(lambda: any(model.tx_words[-16:]) or model.done,
                   "first nonzero PCM", steps=12000, instructions=8192)
        progress = command(live)
        check(progress[0] == PLAYING and progress[3] > 0, f"missing progress {progress}")
        command(live, STOP)
    board.wait(lambda: model.done, "native bench teardown", steps=50000, instructions=8192)
    result = command(live)
    state, code, cleanup, frames, underruns, run_id = result
    check(run_id == queued[-1] and not underruns, f"bad run identity or TX failure {result}")
    if fault == "timeout":
        check((state, code, cleanup) == (FAULT, 51, 26), f"shutdown fault lost {result}")
        check(command(live, payload)[0] == REJECTED and command(live) == result,
              "fault allowed restart or lost telemetry")
    else:
        check((state, code, cleanup) == (COMPLETE, 0, 0), f"failed playback {result}")
    check(0 < frames < len(expected)//2 if stop else frames == len(expected)//2,
          f"incorrect completion count {result}")
    model.compare(expected, frames)
    stack = board.cpu.mem_read(TOP - PAGE, PAGE)
    touched = len(stack.lstrip(b"\xa5"))
    check(0 < touched < PAGE, "stack watermark absent or exhausted")
    print(f"{spec} stop={stop} fault={fault} result={result} stack={touched}/{PAGE}", flush=True)


def session_cycle(live, host, *, fault=False, expire=False):
    board = live.board
    model = SessionRegisters(board.rx, fault)
    board.pending_rail = model
    start = 0
    run_id = command(live)[-1]
    for spec, muted_edge in zip(("route=left ms=25", "wave=square route=right ms=35"),
                                model.muted_edges, strict=True):
        run, expected = fixture(host, spec)
        # Session command 3 uses the same plan bytes as Run command 1.
        session = run[:5] + b"\3" + run[6:]
        if start:
            # A continuation can only consume the exact muted run.
            check(command(live, session)[0] == REJECTED, "accepted cold start while muted")
            session = run[:5] + b"\4" + run[6:10] + struct.pack("<H", run_id) + run[12:]
        queued = command(live, session)
        check(queued[:5] == (PLAYING, 0, 0, 0, 0) and queued[-1] != run_id,
              f"session plan did not get a new run identity {queued}")
        run_id = queued[-1]
        check(command(live, session)[0] == REJECTED, "accepted overlapping session plan")
        board.wait(lambda: muted_edge in model.stop_at, "powered mute and gain restore",
                   steps=12000, instructions=8192)
        frames = len(expected) // 2
        muted = (MUTED, 0, 0, frames, 0, run_id)
        result = command(live)
        check(result == muted, f"expected powered mute {muted}, got {result}")
        check(command(live, run)[0] == REJECTED, "accepted one-shot Run while powered")
        dwell_start = len(model.tx_words)
        ticks = board.ticks + 50
        board.wait(lambda: board.ticks >= ticks, "powered mute dwell")
        check(command(live) == muted, "powered mute status changed during dwell")
        check(model.codec.index == muted_edge and model.active and len(model.edges) == 4,
              "session left its verified powered mute during dwell")
        end = len(model.tx_words)
        check(end - dwell_start >= 32 and not any(model.tx_words[dwell_start:end]),
              "powered mute did not service TX with digital silence")
        model.compare(expected, frames, actual=model.tx_words[start:end])
        start = end

    if expire:
        # SysTick advances by 400 us per read. Polling cannot renew the lease.
        for _ in range(4):
            target = board.ticks + 3000
            board.wait(lambda: board.ticks >= target, "powered mute idle", steps=12000, instructions=8192)
            check(command(live) == muted, "early idle expiration")
    else:
        stopped = command(live, STOP)
        check(stopped == (PLAYING, *muted[1:]), f"Stop did not begin guarded teardown {stopped}")
    board.wait(lambda: model.done, "session teardown after Stop", steps=50000, instructions=8192)
    result = command(live)
    expected = (FAULT, 51, 26) if fault == "timeout" else (TIMED if fault else COMPLETE, 0, 0)
    check(result == (*expected, frames, 0, run_id), f"incorrect session teardown result {result}")
    check(not any(model.tx_words[start:]), "nonzero PCM during teardown")
    if fault == "timeout":
        for payload in (run, session):
            check(command(live, payload)[0] == REJECTED, "shutdown fault allowed restart")
        quiet(board, "latched session fault")
        check(command(live) == result, "session fault telemetry changed")
    check(command(live, session)[0] == REJECTED, "stale resume started a new cycle")
    print(f"Two-plan session: expiry={expire} fault={fault} result={result}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("elf", "rx_host", "fixture"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--full", action="store_true",
                        help="also compare all 96000 reference frames and check powered session expiry")
    parser.add_argument("--menu64", action="store_true")
    args = parser.parse_args()
    amp.TONE = True
    image = load_image(args.elf, profile="menu64" if args.menu64 else "menu")
    live, proof = boot(image, args.rx_host, args.fixture)
    request, _ = fixture(args.fixture, "reference")
    for i, value in ((0, 0), (6, 7), (16, 17), (59, 1)):
        bad = bytearray(request)
        bad[i] = value
        check(not any(live.exchange(11, 0xff, bytes(bad))), "invalid upload accepted")
    quiet(live.board, "malformed bench uploads")
    initial(live)
    inputs = local_controls(live, args.fixture, proof, inputs=1)
    cycle(live, args.fixture, "gap=30: route=left ms=50 + wave=pink route=right ms=50")
    cycle(live, args.fixture, "wave=silence ms=25")
    if args.full:
        cycle(live, args.fixture, "reference")
    cycle(live, args.fixture, "reference", stop=True)
    cycle(live, args.fixture, "gap=5: wave=linear ms=25 + wave=log ms=25 + "
                              "wave=square ms=25 + wave=triangle ms=25 + "
                              "wave=saw ms=25 + wave=brown ms=25")
    cycle(live, args.fixture, "wave=sine ms=50", fault="timeout")
    revision, _ = mirrored_frame(live)
    verify_loader(live, revision, inputs)
    live, _ = boot(image, args.rx_host, args.fixture)
    screen_guards(live)
    session_cycle(live, args.fixture)
    if args.full:
        session_cycle(live, args.fixture, expire=True)
    session_cycle(live, args.fixture, fault="timed")
    # A fresh session must work after the warning, without a reboot.
    session_cycle(live, args.fixture, fault="timeout")


if __name__ == "__main__":
    main()
