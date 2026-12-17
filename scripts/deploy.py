"""Deploy the muted Live stream menu on the owner's Mac bench."""
import argparse
import fcntl
from hashlib import sha256
import json
import os
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / "target"
OUT = TARGET / "deploy"
SIM = TARGET / "debug/echolab-sim"
GOLD = "4efaf58857de62b28982348be39ec23640078e917b3a5a291a8aa8f497f45931"
PROBE = "09892b672aef8d2c278a9b7858c647301efbfb145e844ca8f6d122e37f4a7df3"
TOOLS = {
    "live_bench": "31387596425d819d2d948d6df7ea42fc1bbf933798126b2be44706d0cfc61069",
    "reference": "48971fa07a4e90cd458fcee8b18325abdb538b1c24d706adb68c925a4b0f707e",
}


def bench():
    folder = TARGET / "usb"
    for name, digest in TOOLS.items():
        if sha256((folder / (name + ".py")).read_bytes()).hexdigest() != digest:
            raise ValueError(f"Unrecognized bench helper {name}")
    sys.path.insert(0, str(folder))
    import live_bench
    return live_bench


def devices(node):
    vid, pid = node.get("idVendor"), node.get("idProduct")
    if vid == 0x2207 or (vid, pid) == (0x1209, 1):
        if vid == 0x2207 and pid == 0x262d:
            mode = "loader"
        elif vid == 0x1209 and node.get("USB Product Name") == "EchoLab Live":
            mode = "live"
        else:
            raise ValueError("Unexpected Rockchip device or shared HID ID")
        yield mode, node["locationID"], node["IORegistryEntryID"]
    for child in node.get("IORegistryEntryChildren", []):
        yield from devices(child)


def current():
    raw = subprocess.check_output(["ioreg", "-a", "-p", "IOUSB", "-l"], timeout=5)
    found = list(devices(plistlib.loads(raw)))
    if len(found) > 1:
        raise ValueError("Ambiguous device selection")
    return found[0] if found else None


def transition(previous, allowed, timeout=15):
    stop = time.monotonic() + timeout
    while time.monotonic() < stop:
        time.sleep(.25)
        seen = current()
        if seen and seen != previous:
            if seen[1] != previous[1] or seen[0] not in allowed or seen[2] == previous[2]:
                raise ValueError(f"Unexpected USB transition {previous} to {seen}")
            time.sleep(.6)
            if current() == seen:
                return seen
    raise TimeoutError(f"No new {allowed} enumeration on original port")


def run(*args, **opts):
    return subprocess.run(args, cwd=ROOT, check=True, **opts)


def swap(b, rk, total, folder, stock, new, allowed):
    # Save the entire preimage before any write, including on an unknown primary.
    b.verify_slot(rk, total, folder, "before", b.SECONDARY, stock)
    before = folder / "before-0.bin"
    b.loader.read_range(rk, b.PRIMARY, b.SLOT_SECTORS, before, total)
    digest = sha256(before.read_bytes()).hexdigest()
    if digest not in allowed:
        raise ValueError(f"Unrecognized primary {digest}. No writes made.")
    old = b.image(before, digest)
    if old != new:
        b.write_primary(rk, old, new)
        b.verify_slot(rk, total, folder, "after", b.PRIMARY, new)
        b.verify_slot(rk, total, folder, "after", b.SECONDARY, stock)
    print("Primary and stock secondary verified", flush=True)


def reset(device):
    # A detached PyUSB handle can hang during interpreter cleanup on macOS.
    # Reconnect in a short-lived process and check identity before each reset.
    run(sys.executable, "-B", "-c",
        "import sys,os;sys.path.insert(0,'scripts');import deploy as d;"
        "rk,_=d.bench().connect();"
        "d.require_device(tuple(d.json.loads(sys.argv[1])));rk.reset();os._exit(0)",
        json.dumps(device), timeout=15)


def require_device(expected):
    if not expected or current() != expected:
        raise ValueError(f"Expected one stable device {expected}")


def health():
    result = run(SIM, "--live-health", timeout=12, stdout=subprocess.PIPE, text=True)
    return json.loads(result.stdout)


def deploy(b, mode, stock, new):
    record = OUT / "verified-primary"
    allowed = {GOLD}
    if record.exists():
        allowed.add(record.read_text().strip())
    device = current()
    if mode == "restore":
        allowed = {PROBE, GOLD}
    if mode == "install" or mode.startswith("install-"):
        if not device or device[0] != "live":
            raise ValueError("Expected EchoLab Live. Close the app or use restore from Loader.")
        print("Before", health(), flush=True)
        require_device(device)
        try:
            run(SIM, "--live-loader", timeout=10)
        except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
            print("Loader acknowledgement missing. Checking enumeration without retry.")
        device = transition(device, {"loader"})
    if not device or device[0] != "loader":
        raise ValueError("Expected Loader on USB")
    folder = Path(tempfile.mkdtemp(prefix="slots-", dir=OUT))
    print("Readbacks", folder, flush=True)
    rk, total = b.connect()
    require_device(device)
    swap(b, rk, total, folder, stock, new, allowed)
    digest = sha256(new).hexdigest()
    (folder / "digest").write_text(digest + "\n")
    (folder / "digest").replace(record)
    # Release the Loader interface before launching the reset helper.
    import usb.util
    usb.util.dispose_resources(rk.io.dev)
    for _ in range(2):
        reset(device)
        device = transition(device, {"loader", "live"})
        if device[0] == "live":
            break
    else:
        raise RuntimeError("Still in Loader after two resets")
    require_device(device)
    if mode == "install-dma64":
        info = check_handoff(device)
    else:
        info = check_startup(bench_screen=mode in ("install-bench", "install-bench64"))
    if mode in ("install-64", "install-bench64", "install-buffer64", "install-matrix64", "install-edit64"):
        require_device(device)
        info["rx64"] = check_size()
    print("After", info, flush=True)
    (folder / "health.json").write_text(json.dumps(info, indent=2) + "\n")
    # Explicit allowlist. Installing a bench variant never arms its experiment.
    if mode in ("install-sustain", "install-gain", "install-observe", "install-stage"):
        exercise_sustain(device, folder, info, observe=mode in ("install-observe", "install-stage"))


# FNV-1a over the upright 512-byte Live mirror. Only the dedicated bench
# image replaces the successful RX proof with the locked-to-gesture editor.
BENCH_READY = 0x994E8564


def check_size(*, scratch=True):
    proof = json.loads(run(SIM, "--live-size", timeout=10, stdout=subprocess.PIPE, text=True).stdout)
    if proof != dict(checksum=0x8DB6112E, code=0x2D144975, ram=0x1D843DC5 if scratch else 0):
        raise RuntimeError(f"64 KiB startup proof failed: {proof}")
    return proof


def handoff_findings(data):
    """Flag inherited state for review. A quiet sample never grants ownership."""
    findings = []
    for block, bit, suffix in (("DMAC1", 6, ""), ("I2S1", 0, "1")):
        for field in ("iser", "ispr", "iabr"):
            if data[field + suffix] & (1 << bit):
                findings.append(f"{block} IRQ {field}")
    if data["gate7"] & 0x2000 or data["reset1"] & 1:
        findings.append("DMAC1 gated or reset")
    else:
        for key in ("cfg", "chen", "raw_tfr", "raw_block", "raw_src", "raw_dst",
                    "raw_err", "mask_tfr", "mask_block", "mask_src", "mask_dst",
                    "mask_err", "status"):
            if data[key]:
                findings.append(f"DMAC1 {key}={data[key]:#x}")
    if data["gate8"] & 4 or data["reset0"] & 16:
        findings.append("I2S1 gated or reset")
    else:
        for key, mask in (("dmacr", 0x01000100), ("intcr", 0x30003),
                          ("intsr", 0x30003), ("xfer", 7)):
            if data[key] & mask:
                findings.append(f"I2S1 {key}={data[key]:#x}")
    return findings


def check_handoff(device):
    require_device(device)
    info = health()
    if info["dac_id"] is not None or info["flags"] & 2 or info["checksum"] != 0xF0E1DF0B:
        raise RuntimeError("Unexpected handoff monitor startup")
    require_device(device)
    info["rx64"] = check_size(scratch=False)
    for _ in range(2):
        require_device(device)
        data = json.loads(run(SIM, "--live-dma", timeout=10, stdout=subprocess.PIPE, text=True).stdout)
        if data != info.setdefault("handoff", data):
            raise RuntimeError("Handoff report changed between reads")
    require_device(device)
    info["review"] = handoff_findings(data)
    return info


def verify_large(candidate, elf):
    # The pinned external bench helper supports only the original menu profile.
    product = "EchoLab Live".encode("utf-16le")
    if bytes([len(product) + 2, 3]) + product not in candidate:
        raise ValueError("missing Live USB identity")
    with tempfile.TemporaryDirectory() as tmp:
        staged = Path(tmp) / "menu64.candidate"
        staged.write_bytes(candidate)
        run(TARGET / "board-venv/bin/python", "-B", ROOT / "board/image/nano.py",
            "verify", staged, elf, "--profile", "menu64")


def check_startup(*, bench_screen=False):
    info = health()
    if (info.get("dac_id") != [0x43, 0x13, 0x10]
            or info.get("checksum") != (BENCH_READY if bench_screen else 0x29C66F8A)
            or info["flags"] & 2):  # FLAG_AUDIO_AVAILABLE must stay clear.
        raise RuntimeError("Live returned but the muted stream startup result differed")
    return info


def exercise_sustain(device, folder, initial, *, observe=False):
    def snapshot(name):
        if observe:
            require_device(device)
            report = json.loads(run(SIM, "--live-wake", timeout=8, text=True, stdout=subprocess.PIPE).stdout)
            (folder / (name + "-wake.json")).write_text(json.dumps(report, indent=2) + "\n")
            print(name, "wake", report, flush=True)

    # Take one exclusive HID session per check. Never retry Start on timeout.
    require_device(device)
    result = run("cargo", "test", "--offline", "--locked", "-p", "echolab-sim",
                 "--test", "live_device", "--", "--ignored", "--nocapture",
                 "nano_live_round_trip", "--exact", timeout=60, text=True,
                 stdout=subprocess.PIPE,
                 env=dict(os.environ, ECHOLAB_LIVE_RX="1", ECHOLAB_LIVE_STOP="1"))
    (folder / "early-stop.log").write_text(result.stdout)
    print(result.stdout, flush=True)
    if "Early stop at " not in result.stdout:
        raise RuntimeError("Hardware stop test did not run")
    snapshot("early")
    require_device(device)
    result = run(SIM, "--live-muted-test", timeout=10, text=True, stdout=subprocess.PIPE)
    proof = json.loads(result.stdout)
    print("Full muted run", proof, flush=True)
    require_device(device)
    snapshot("full")
    final = check_startup()
    if final["uptime_ms"] <= initial["uptime_ms"]:
        raise RuntimeError("Live uptime did not advance across the test")
    (folder / "sustain.json").write_text(json.dumps(
        dict(initial=initial, proof=proof, final=final), indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", nargs="?", default="check",
                        choices=["check", "check-restore", "restore", "install", "recover",
                                 "check-sustain", "install-sustain", "test-sustain",
                                 "check-gain", "install-gain", "check-observe", "install-observe",
                                 "check-stage", "install-stage", "test-observe",
                                 "check-rail", "install-rail", "check-amp", "install-amp",
                                 "check-64", "install-64", "check-bench64", "install-bench64", "check-buffer64", "install-buffer64", "check-matrix64", "install-matrix64", "check-edit64", "install-edit64", "check-dma64", "install-dma64",
                                 "check-tone", "install-tone", "check-bench", "install-bench"])
    mode = parser.parse_args().mode
    OUT.mkdir(exist_ok=True)
    with (OUT / "lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        if mode in ("test-sustain", "test-observe"):
            run("cargo", "build", "--offline", "--locked", "-p", "echolab-sim",
                "--target-dir", TARGET)
            device = current()
            if not device or device[0] != "live":
                raise ValueError("Expected one connected Live Nano")
            folder = Path(tempfile.mkdtemp(prefix="test-", dir=OUT))
            print("Results", folder, flush=True)
            exercise_sustain(device, folder, check_startup(), observe=mode == "test-observe")
            return
        b = bench()
        backup = Path((TARGET / "usb/backup-path").read_text().strip())
        stock = b.image(backup / "slot-0.bin", b.STOCK_SHA)
        b.image(backup / "slot-26624.bin", b.STOCK_SHA)
        run("cargo", "build", "--locked", "--offline", "-p", "echolab-sim",
            "--target-dir", TARGET)
        large = mode in ("check-64", "install-64", "check-bench64", "install-bench64", "check-buffer64", "install-buffer64", "check-matrix64", "install-matrix64", "check-edit64", "install-edit64", "check-dma64", "install-dma64")
        if large:
            profile = mode.split("-", 1)[1]
            variant = "live-" + profile
            opts = ["--" + profile[:-2]] if profile != "64" else []
            with tempfile.TemporaryDirectory(dir=TARGET) as tmp:
                run(ROOT / "scripts/live-size.sh", *opts, env=dict(os.environ, CARGO_TARGET_DIR=tmp))
                built = Path(tmp) / (variant + "-verify") / "thumbv7m-none-eabi/release/menu"
                run(TARGET / "board-venv/bin/python", "-B", ROOT / "scripts/live_package.py",
                    built, "--profile", "menu64")
            image = OUT / "menu64.candidate"
            new = b.image(image, sha256(image.read_bytes()).hexdigest())
            elf = OUT / "menu64.elf"
        elif mode not in ("check-restore", "restore", "recover"):
            opts = ["--" + mode.split("-", 1)[1]] if "-" in mode else []
            run(ROOT / "scripts/live-package.sh", *opts)
            image = OUT / "menu.candidate"
            new = b.image(image, sha256(image.read_bytes()).hexdigest())
            elf = OUT / "menu.elf"
        else:
            new = b.image(TARGET / "live-stream-33532ee2b0ea74ee.candidate", GOLD)
            elf = OUT / "golden.elf"
            if not elf.exists():
                elf = TARGET / "live-stream-feature/thumbv7m-none-eabi/release/menu"
        if large:
            verify_large(new, elf)
        else:
            b.verify_menu(new, elf)
        print("Verified candidate", sha256(new).hexdigest(), flush=True)
        if not mode.startswith("check"):
            deploy(b, mode, stock, new)


if __name__ == "__main__":
    main()
