"""Opt-in hardware checks for the two files from scope_wavs.py. Emits tones."""
import argparse
import struct
import time

from phase5_verify import HidTransport, Live, VerificationError, elapsed_ms


def require(ok, message):
    if not ok:
        raise VerificationError(message)


def check(live, continuous):
    def mirror(label):
        for _ in range(5):
            frame = live.frame(live.status())
            if frame and frame.selected_library_row(label, "WAV"):
                return
        raise VerificationError(f"Expected Library with {label} selected")

    def send(action, n=0):
        start = time.monotonic()
        live.input(action, n)
        print(action, n, "ack ms", round(elapsed_ms(start), 1), flush=True)
        return start

    def pcm(raw=None):
        if raw is None:
            raw = live.exchange(18, b"", 64)
        require(raw[4:8] == b"PCM1", "Missing PCM1")
        sent, total, low, media, refill, codec, fifo, shutdown = struct.unpack_from("<8I", raw, 8)
        print(round(elapsed_ms(start)), sent, total, low, media, refill, codec, fifo, shutdown,
              flush=True)
        require(not (media or codec or fifo), "Playback fault")
        return sent, total, shutdown

    def wait(predicate, seconds=3):
        until = time.monotonic() + seconds
        while time.monotonic() < until:
            status = pcm()
            if predicate(*status):
                return status[0]
            time.sleep(.03)
        raise VerificationError("Unexpected playback state")

    mirror("ECHO01")
    diag = live.diagnostics()
    require(diag.dac_id == "431310" and diag.flags & 2, "Unexpected DAC or display setup")
    print("elapsed_ms frames total min_words media refill_us codec fifo shutdown", flush=True)
    start = send("play")
    first = wait(lambda sent, total, end: sent > 0 and total == 2880000 and not end)
    if continuous:
        advanced = False
        coherent = 0
        missed = 0
        while elapsed_ms(start) < 85000:
            try:
                report = live.exchange(18, b"", 64)
            except (VerificationError, OSError) as error:
                print("Telemetry interrupted", error, flush=True)
                missed += 1
                time.sleep(.1)
                continue
            sent, total, end = pcm(report)
            if total == 720000 and sent > 0:
                require(not end or advanced, "Missed active second track")
                advanced = True
            if end and advanced:
                require(sent == total == 720000, "Incomplete second track")
                require(coherent > 0, "No coherent Live frames")
                print("Coherent Live frames", coherent)
                mirror("ECHO02")
                require(missed == 0, f"{missed} interrupted Live transfers")
                return
            try:
                coherent += live.frame(live.status()) is not None
            except (VerificationError, OSError) as error:
                print("Mirror interrupted", error, flush=True)
                missed += 1
            time.sleep(.10)
        raise VerificationError("Missing automatic advance or final shutdown")

    send("play")
    time.sleep(.15)
    paused = pcm()[0]
    time.sleep(.3)
    require(paused >= first and pcm()[0] == paused, "Pause failed")
    send("rotate", -1)
    send("play")
    wait(lambda sent, total, end: sent > paused)
    send("select")
    send("rotate", 1)
    mirror("ECHO02")
    sent, total, _ = pcm()
    require(sent > paused and total == 2880000, "Browsing changed playback")
    send("play")
    send("next")
    wait(lambda sent, total, end: sent > 0 and total == 720000 and not end)
    send("previous")
    wait(lambda sent, total, end: sent > 0 and total == 2880000 and not end)
    stop = send("back")
    wait(lambda sent, total, end: end)
    print("Stop to shutdown observed ms", round(elapsed_ms(stop), 1))
    mirror("ECHO01")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--scope-only", action="store_true", required=True,
                        help="Confirm scope connected without headphones or speakers")
    parser.add_argument("--continuous", action="store_true")
    args = parser.parse_args()
    try:
        with HidTransport() as transport:
            check(Live(transport), args.continuous)
    except (VerificationError, OSError) as error:
        raise SystemExit(f"{error}. Check Live before further inputs. Playback may still be active.") from error
