"""Deploy the muted Live menu or preflight the HW 1.0.0 player offline."""
import argparse
import fcntl
from hashlib import sha256
import importlib
import json
import os
from pathlib import Path
import plistlib
import re
import struct
import subprocess
import sys
import tempfile
import time

from live_identity import LIVE_IDENTITIES, has_live_descriptors

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / "target"
OUT = TARGET / "deploy"
SIM = TARGET / "debug/echolab-sim"
GOLD = "4efaf58857de62b28982348be39ec23640078e917b3a5a291a8aa8f497f45931"
PROBE = "09892b672aef8d2c278a9b7858c647301efbfb145e844ca8f6d122e37f4a7df3"
PLAYER_PROFILE = "menu152-player"
PLAYER_CHECK = "check-" + PLAYER_PROFILE
PLAYER_INSTALL = "install-player"
PLAYER_HOME = (0x584C2F94,)
DMA_PROFILE = "menu64"
DMA_CHECK = "check-dma64-pinned"
DMA_INSTALL = "install-dma64"
PLAYER_RESTORE = "restore-player"
PLAYER_RESTORE_CHECK = "check-restore-player"
DIAGNOSTIC_MODES = (DMA_CHECK, DMA_INSTALL, PLAYER_RESTORE, PLAYER_RESTORE_CHECK)
MONITOR_INSTALL = "install-monitor"
NATIVE_INSTALL = "install-native-player"
NATIVE_RESTORE = "restore-native-player"
CHAIN_MODES = {
    MONITOR_INSTALL: MONITOR_INSTALL, "check-monitor": MONITOR_INSTALL,
    NATIVE_INSTALL: NATIVE_INSTALL, "check-native-player": NATIVE_INSTALL,
    NATIVE_RESTORE: NATIVE_RESTORE, "check-restore-native-player": NATIVE_RESTORE,
}
BASELINE = "v02-049f2572372e7c"
BASELINE_SHA = "dfd4da471f107f97b05361520b41e61066e8bb7d79f629d71acd68970db5bdba"
BASELINE_ELF_SHA = "049f2572372e7cc825e446f0192bee229bb570ef0f37f8d718847677648be0d2"
DMA_HOME = 0x08F4A2F9  # Upright CAL-capable monitor framebuffer, verified in replay.
SIZE_PROOFS = {
    "menu64": dict(checksum=0x8DB6112E, code=0x2D144975, ram=0x1D843DC5),
    "menu96-flac": dict(checksum=0x8DB6112E, code=0x2D17C975, ram=0x2BCC3DC5),
    PLAYER_PROFILE: dict(checksum=0x8DB6112E, code=0x2D16E975, ram=0x99187DC5),
}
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
        elif (node.get("USB Vendor Name"), node.get("USB Product Name")) in LIVE_IDENTITIES:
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


def swap(b, rk, total, folder, stock, new, allowed, *, device=None):
    # Save the entire preimage before any write, including on an unknown primary.
    b.verify_slot(rk, total, folder, "before", b.SECONDARY, stock)
    before = folder / "before-0.bin"
    b.loader.read_range(rk, b.PRIMARY, b.SLOT_SECTORS, before, total)
    digest = sha256(before.read_bytes()).hexdigest()
    if digest not in allowed:
        raise ValueError(f"Unrecognized primary {digest}. No writes made.")
    old = b.image(before, digest)
    if old != new:
        if device is not None:
            require_device(device)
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


def health(sim=None):
    result = run(sim or SIM, "--live-health", timeout=12, stdout=subprocess.PIPE, text=True)
    return json.loads(result.stdout)


def require_cal_transport():
    try:
        importlib.import_module("cal_handoff")
        hid = importlib.import_module("hid")
    except ImportError as error:
        raise RuntimeError("CAL1 capture requires scripts/cal_handoff.py and Python hidapi") from error
    if not hasattr(hid, "device") or not hasattr(hid, "enumerate"):
        raise RuntimeError("CAL1 capture requires the Python hidapi package (hid.device)")


def deploy(b, mode, stock, new, *, expected_live=None, expected_primary=None, previous_profile=None,
           expect_audio_lockout=False, chain=None):
    record = OUT / "verified-primary"
    allowed = {GOLD}
    if record.exists():
        allowed.add(record.read_text().strip())
    diagnostic = mode in (DMA_INSTALL, PLAYER_RESTORE) or chain is not None
    pinned = mode == PLAYER_INSTALL or diagnostic
    sim = SIM
    if pinned:
        if not expected_live or not expected_primary or previous_profile not in SIZE_PROOFS:
            raise ValueError("Pinned deploy requires a Live session and previous primary proof")
        if diagnostic and chain is None and (previous_profile != (PLAYER_PROFILE if mode == DMA_INSTALL else DMA_PROFILE)
                           or expect_audio_lockout):
            raise ValueError("Diagnostic deploy requires its exact source profile and handshake")
        if expect_audio_lockout and previous_profile not in ("menu96-flac", PLAYER_PROFILE):
            raise ValueError("Expected audio lockout requires a verified FLAC or integrated player primary")
        if record.read_text().strip() != expected_primary:
            raise ValueError("Verified primary changed after preflight")
        allowed = {expected_primary}
        sim = TARGET / "release/echolab-sim"
        if not sim.is_file() or not os.access(sim, os.X_OK):
            raise ValueError("Missing executable target/release/echolab-sim")
    if mode == DMA_INSTALL or chain is not None:
        require_cal_transport()
    device = current()
    if mode == "restore":
        allowed = {PROBE, GOLD}
    if mode == "install" or mode.startswith("install-") or mode == PLAYER_RESTORE:
        if not device or device[0] != "live":
            raise ValueError("Expected OpenDAC Live or EchoLab Live. Close the app or use restore from Loader.")
        if pinned and device != expected_live:
            raise ValueError(f"Expected Live device {expected_live}, found {device}")
        if chain is not None:
            source_boot, source_seal = verify_rollback_chain(
                b, chain["parent"], chain["rollback"], expected_primary, stock, chain["baseline"])
            if source_seal != chain["source_seal"] or source_boot != chain["source_boot"]:
                raise ValueError("Saved rollback chain changed after preflight")
            before = check_chain_startup(device, sim, source_boot,
                                         allow_finished=source_boot["kind"] == "native")
        elif mode == PLAYER_RESTORE:
            before = check_handoff(device, sim)
        elif mode == DMA_INSTALL:
            before = check_startup(menu_screen=True, sim=sim, checksums=PLAYER_HOME)
            require_device(device)
            before["rx"] = check_profile_size(sim, PLAYER_PROFILE)
        elif mode == PLAYER_INSTALL:
            before = health(sim)
            flags = before["flags"]
            expected_audio = flags == 0 if expect_audio_lockout else bool(flags & 2)
            if before.get("dac_id") != [0x43, 0x13, 0x10] or not expected_audio:
                raise RuntimeError(f"Unexpected preinstall Live status: {before}")
            require_device(device)
            before["rx"] = check_profile_size(sim, previous_profile)
        else:
            before = health()
        print("Before", before, flush=True)
        require_device(device)
        try:
            run(sim, "--live-loader", timeout=10)
        except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
            print("Loader acknowledgement missing. Checking enumeration without retry.")
        if pinned:
            time.sleep(3)
        device = transition(device, {"loader"})
    if not device or device[0] != "loader":
        raise ValueError("Expected Loader on USB")
    folder = Path(tempfile.mkdtemp(prefix="slots-", dir=OUT))
    print("Readbacks", folder, flush=True)
    rk, total = b.connect()
    require_device(device)
    if diagnostic:
        swap(b, rk, total, folder, stock, new, allowed, device=device)
        require_device(device)
    else:
        swap(b, rk, total, folder, stock, new, allowed)
    digest = sha256(new).hexdigest()
    if chain is not None:
        # Keep a recoverable chain once both exact writes have been read back,
        # even if the destination later fails to boot or enumerate.
        if readback_pair(b, folder, "before", expected_primary, stock) == new:
            raise ValueError("Expected distinct preimage in chained deploy")
        if readback_pair(b, folder, "after", digest, stock) != new:
            raise ValueError("Saved destination differs from verified candidate")
        receipt = dict(parent=str(chain["parent"]), source=expected_primary,
                       destination=digest, boot=chain["destination_boot"],
                       parent_chain=chain["source_seal"], artifacts=chain["artifacts"])
        receipt_bytes = (json.dumps(receipt, indent=2) + "\n").encode()
        receipt_path = folder / "deployment.json"
        with receipt_path.open("xb") as saved:
            saved.write(receipt_bytes)
        for phase in ("before", "after"):
            for slot in (b.PRIMARY, b.SECONDARY):
                (folder / f"{phase}-{slot}.bin").chmod(0o400)
        receipt_path.chmod(0o400)
        seal = rollback_seal(b, folder.resolve(), expected_primary, digest,
                             chain["source_seal"], receipt_bytes)
        print(f"Destination chain SHA-256 {seal}", flush=True)
    (folder / "digest").write_text(digest + "\n")
    (folder / "digest").replace(record)
    # Release the Loader interface before launching the reset helper.
    import usb.util
    usb.util.dispose_resources(rk.io.dev)
    if pinned:
        time.sleep(1)
    for _ in range(2):
        reset(device)
        if pinned:
            time.sleep(4)
        device = transition(device, {"loader", "live"})
        if device[0] == "live":
            break
    else:
        raise RuntimeError("Still in Loader after two resets")
    require_device(device)
    if chain is not None:
        info = check_chain_startup(device, sim, chain["destination_boot"])
        if mode == MONITOR_INSTALL:
            info["cal"] = capture_cal()
    elif mode in (PLAYER_INSTALL, PLAYER_RESTORE):
        info = check_startup(menu_screen=True, sim=sim, checksums=PLAYER_HOME)
        require_device(device)
        info["rx152"] = check_profile_size(sim, PLAYER_PROFILE)
    elif mode == DMA_INSTALL:
        info = check_handoff(device, sim)
        info["cal"] = capture_cal()
    else:
        info = check_startup(menu_screen=mode == "install")
    if mode in ("install-64", "install", "install-buffer64", "install-matrix64", "install-edit64"):
        require_device(device)
        info["rx64"] = check_size()
    if diagnostic:
        require_device(device)
    print("After", info, flush=True)
    (folder / "health.json").write_text(json.dumps(info, indent=2) + "\n")
    # Explicit allowlist. Installing a bench variant never arms its experiment.
    if mode in ("install-sustain", "install-gain", "install-observe", "install-stage"):
        exercise_sustain(device, folder, info, observe=mode in ("install-observe", "install-stage"))


# FNV-1a over the upright 512-byte Home mirror, before any input.
MENU_READY = (
    0x584C2F94,  # OpenDAC, Player
    0x45936E29,  # OpenDAC, Browse Library
    0x8E651DA6,  # OpenDAC, Browse Folders
    0xC491B213,  # EchoLab
)


def check_size(*, scratch=True, sim=None):
    proof = json.loads(run(sim or SIM, "--live-size", timeout=10, stdout=subprocess.PIPE, text=True).stdout)
    if proof != dict(checksum=0x8DB6112E, code=0x2D144975, ram=0x1D843DC5 if scratch else 0):
        raise RuntimeError(f"64 KiB startup proof failed: {proof}")
    return proof


def check_profile_size(sim, profile):
    proof = json.loads(run(sim, "--live-size", timeout=10, stdout=subprocess.PIPE, text=True).stdout)
    if proof != SIZE_PROOFS[profile]:
        raise RuntimeError(f"{profile} startup proof failed: {proof}")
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


def capture_cal():
    return json.loads(run(sys.executable, "-B", ROOT / "scripts/cal_handoff.py",
                          "--device", "usb-loader-reset", timeout=15,
                          stdout=subprocess.PIPE, text=True).stdout)


def check_handoff(device, sim, *, checksum=DMA_HOME):
    require_device(device)
    info = health(sim)
    if info["dac_id"] is not None or info["flags"] not in (0, 1) or info["checksum"] != checksum:
        raise RuntimeError("Unexpected handoff monitor startup")
    require_device(device)
    info["rx64"] = check_size(scratch=False, sim=sim)
    for _ in range(2):
        require_device(device)
        data = json.loads(run(sim, "--live-dma", timeout=10, stdout=subprocess.PIPE, text=True).stdout)
        if data != info.setdefault("handoff", data):
            raise RuntimeError("Handoff report changed between reads")
    require_device(device)
    info["review"] = handoff_findings(data)
    return info


def verify_candidate(candidate, elf, profile):
    if not has_live_descriptors(candidate):
        raise ValueError("missing Live USB identity")
    with tempfile.TemporaryDirectory() as tmp:
        staged = Path(tmp) / "live.candidate"
        staged.write_bytes(candidate)
        run(TARGET / "board-venv/bin/python", "-B", ROOT / "board/image/nano.py",
            "verify", staged, elf, "--profile", profile)


def replay_loader(elf, profile):
    fixtures = sorted((TARGET / "ref").glob("NANO_*.img.raw"))
    if not fixtures:
        raise ValueError("Missing local NandBoot2 replay fixture in target/ref")
    for raw in fixtures:
        run(TARGET / "board-venv/bin/python", "-B", ROOT / "board/image/loader_check.py", raw, elf,
            "--profile", profile)


def replay_player(elf):
    python = TARGET / "board-venv/bin/python"
    run(python, "-B", ROOT / "scripts/verify-player-memory.py", elf)
    replay_loader(elf, PLAYER_PROFILE)
    for script, options in (
        ("live_flac_verify.py", ("--profile", PLAYER_PROFILE)),
        ("live_wav_verify.py", ("--profile", PLAYER_PROFILE)),
        ("live_flac_verify.py", ("--profile", PLAYER_PROFILE, "--cadence", "--cd", "--sd-us", "1100")),
        ("live_flac_verify.py", ("--profile", PLAYER_PROFILE, "--cadence", "--cd", "--sd-us", "2100")),
        ("live_flac_verify.py", ("--profile", PLAYER_PROFILE, "--cadence", "--stop-during-decode",
                                "--sd-us", "3150")),
        ("live_stop_verify.py", ("--tracks", "32")),
        ("live_mp3_verify.py", ()),
        ("live_usb_modes_verify.py", ()),
    ):
        run(python, "-B", ROOT / "board/hello" / script, elf, *options)


def frame_checksum(frame):
    if len(frame) != 512:
        raise ValueError("Expected a 512-byte upright Home framebuffer")
    checksum = 0x811C9DC5
    for pixel in frame:
        checksum = ((checksum ^ pixel) * 0x01000193) & 0xFFFFFFFF
    return checksum


def pinned_file(b, path, digest, label):
    data = b.read_file(path, 32 << 20)
    if sha256(data).hexdigest() != digest:
        raise ValueError(f"{label} SHA-256 differs from expected digest")
    return data


def verify_recovery(b):
    recovery = b.image(TARGET / "live-stream-33532ee2b0ea74ee.candidate", GOLD)
    recovery_elf = OUT / "golden.elf"
    if not recovery_elf.exists():
        recovery_elf = TARGET / "live-stream-feature/thumbv7m-none-eabi/release/menu"
    verify_candidate(recovery, recovery_elf, "menu")


def monitor_renderer(b, args, folder):
    host = pinned_file(b, args.host_menu, args.host_menu_sha256, "Host menu")
    renderer = folder / "host-menu"
    renderer.write_bytes(host)
    renderer.chmod(0o700)
    frame = bytes.fromhex(run(renderer, timeout=10, stdout=subprocess.PIPE, text=True).stdout)
    return renderer, frame_checksum(frame)


def decode_native_status(payload, *, allow_finished=False):
    if len(payload) != 60 or payload[:4] != b"NTV1":
        raise ValueError("Expected NTV1 startup status from native player")
    words = struct.unpack_from("<14I", payload, 4)
    # A prior track may have completed or failed cleanly. Refuse all
    # in-flight, cleanup, and quarantined states before entering Loader.
    if any(words) and not (allow_finished and words[0] in (4, 5) and words[9] == 0):
        raise ValueError(f"Native player is not idle or confirmed clean: {words}")
    return list(words)


def verify_digital_only(payload):
    if payload != b"NTC1\x01\x00" + bytes(54):
        raise ValueError("Native player must report digital-only configuration")


def native_status():
    # Invoke in a bounded subprocess, like the other HID checks.
    from phase5_verify import HidTransport, Live
    with HidTransport() as transport:
        live = Live(transport)
        status = decode_native_status(live.exchange(0x14, b"", 64)[4:], allow_finished=True)
        verify_digital_only(live.exchange(0x15, b"\xff", 10)[4:])
        return status


def offline_native_boot(elf):
    """Replay native Home, size, status and Loader ACK with modeled peripherals."""
    from live_buffer_verify import mirror
    from live_engine_verify import EngineBootBoard, engine_thread_bounds
    from live_verify import Live, load_image, verify_loader
    from live_wav_verify import DAC_ID, WavBoard
    from phase5_verify import Frame

    # Deliberately no file selection, playback, or analog enable in this replay.
    image = load_image(elf, profile=PLAYER_PROFILE)
    thread_bounds = engine_thread_bounds(elf)
    board = (EngineBootBoard(image, thread_bounds=thread_bounds)
             if thread_bounds is not None else WavBoard(image))
    board.wait(lambda: board.menu_started, "muted boot", steps=1, instructions=16_000_000)
    board.enumerate()
    board.wait(lambda: board.panel.acks_read == 1, "OLED startup")
    live = Live(board, dac_id=DAC_ID, audio=True)
    revision, frame = mirror(live, False)
    if not Frame(revision, 2, frame).player_home():
        raise ValueError("Expected Player Home in native boot replay")
    live.diagnostics(False, revision, 0)
    proof = live.exchange(0x0C, 0x8C)
    expected = SIZE_PROOFS[PLAYER_PROFILE]
    if proof != struct.pack("<4sIII", b"RX64", expected["checksum"], expected["code"],
                            expected["ram"]).ljust(60, b"\0"):
        raise ValueError("Native boot replay failed the RX152 proof")
    status = decode_native_status(live.exchange(0x14, 0x94))
    verify_digital_only(live.exchange(0x15, 0x95, b"\xff"))
    if thread_bounds is not None:
        board.verify_stack()
    verify_loader(live, revision, 0)
    return dict(kind="native", checksum=frame_checksum(frame), status=status)


def run_native_boot_replay(elf):
    result = run(TARGET / "board-venv/bin/python", "-B", "-c",
                 "import json, sys; from pathlib import Path; "
                 "sys.path[:0] = sys.argv[1:3]; import deploy; "
                 "print(json.dumps(deploy.offline_native_boot(Path(sys.argv[3]))))",
                 Path(__file__).resolve().parent, ROOT / "board/hello", elf,
                 timeout=60, stdout=subprocess.PIPE, text=True)
    return json.loads(result.stdout.splitlines()[-1])


def replay_engine(elf):
    python = TARGET / "board-venv/bin/python"
    for script in ("scripts/verify-engine-pcm.py", "board/hello/live_engine_verify.py",
                   "board/hello/live_engine_play_verify.py"):
        run(python, "-Bu", ROOT / script, elf, timeout=1800)


def check_chain_startup(device, sim, proof, *, allow_finished=False):
    if proof["kind"] == "monitor":
        return check_handoff(device, sim, checksum=proof["checksum"])
    require_device(device)
    info = check_startup(menu_screen=True, sim=sim, checksums=(proof["checksum"],))
    if info["flags"] not in (2, 3):
        raise RuntimeError("Unexpected player startup flags")
    require_device(device)
    info["rx152"] = check_profile_size(sim, PLAYER_PROFILE)
    if proof["kind"] == "native":
        require_device(device)
        result = run(sys.executable, "-B", "-c",
                     "import json, sys; sys.path.insert(0, sys.argv[1]); "
                     "import deploy; print(json.dumps(deploy.native_status()))",
                     Path(__file__).resolve().parent, timeout=12,
                     stdout=subprocess.PIPE, text=True)
        info["native"] = json.loads(result.stdout)
        payload = struct.pack("<4s14I", b"NTV1", *info["native"])
        decode_native_status(payload, allow_finished=allow_finished)
        # Bracket the read-only native probes with the expected Home view.
        require_device(device)
        home = check_startup(menu_screen=True, sim=sim, checksums=(proof["checksum"],))
        if home["flags"] not in (2, 3):
            raise RuntimeError("Unexpected player startup flags after native status")
    require_device(device)
    return info


def readback_pair(b, path, phase, digest, stock):
    primary = b.image(path / f"{phase}-{b.PRIMARY}.bin", digest)
    if b.image(path / f"{phase}-{b.SECONDARY}.bin", b.STOCK_SHA) != stock:
        raise ValueError("Saved secondary differs from stock")
    return primary


def image_profile(image):
    return image[0x30:0x50].rstrip(b"\0")


def check_boot_receipt(proof):
    kind = proof.get("kind") if isinstance(proof, dict) else None
    if kind not in ("monitor", "native"):
        raise ValueError("Invalid deployment receipt boot kind")
    checksum = proof.get("checksum")
    if type(checksum) is not int or not 0 <= checksum <= 0xFFFFFFFF:
        raise ValueError("Invalid deployment receipt framebuffer checksum")
    if kind == "native":
        status = proof.get("status")
        if status != [0] * 14:
            raise ValueError("Invalid deployment receipt native idle proof")
    return kind


def rollback_seal(b, path, source, destination, parent=None, receipt=b""):
    # Domain-separate and frame the hash inputs. The stock SHA applies to
    # both secondary readbacks, already checked byte-for-byte at each step.
    data = ["echolab-rollback-v1", str(path), source, destination, b.STOCK_SHA,
            parent, sha256(receipt).hexdigest()]
    return sha256(json.dumps(data, ensure_ascii=True).encode()).hexdigest()


def verify_rollback_chain(b, readbacks, rollback, primary, stock, baseline):
    """Verify the exact paired slot images and return the source proof and chain seal."""
    path = readbacks.resolve(strict=True)
    rollback = rollback.resolve(strict=True)
    seen = set()
    links = []
    newer_preimage = None
    while path not in seen:
        seen.add(path)
        after = readback_pair(b, path, "after", primary, stock)
        if newer_preimage is not None and after != newer_preimage:
            raise ValueError("Saved slot image differs across deployment receipts")
        if path == rollback:
            before = readback_pair(b, path, "before", BASELINE_SHA, stock)
            if before != baseline or image_profile(after) != b"EchoLab menu64":
                raise ValueError("Rollback must be the original baseline player to monitor transaction")
            seal = rollback_seal(b, path, BASELINE_SHA, primary)
            source_boot = dict(kind="monitor", checksum=DMA_HOME)
            break

        receipt_bytes = b.read_file(path / "deployment.json", 4096)
        receipt = json.loads(receipt_bytes)
        if not isinstance(receipt, dict) or receipt.get("destination") != primary:
            raise ValueError("Receipt does not match saved destination primary")
        boot = receipt.get("boot")
        kind = check_boot_receipt(boot)
        profile = PLAYER_PROFILE if kind == "native" else DMA_PROFILE
        if image_profile(after) != b"EchoLab " + profile.encode("ascii"):
            raise ValueError("Deployment receipt profile differs from saved primary")
        parent, source = receipt.get("parent"), receipt.get("source")
        if (not isinstance(parent, str) or not Path(parent).is_absolute()
                or not isinstance(source, str) or not re.fullmatch(r"[0-9a-f]{64}", source)
                or source in (primary, BASELINE_SHA)):
            raise ValueError("Invalid deployment receipt source")
        parent_seal = receipt.get("parent_chain")
        if "parent_chain" in receipt and (
                not isinstance(parent_seal, str) or not re.fullmatch(r"[0-9a-f]{64}", parent_seal)):
            raise ValueError("Invalid deployment receipt parent chain seal")
        newer_preimage = readback_pair(b, path, "before", source, stock)
        links.append((path, source, primary, parent_seal, receipt_bytes, boot))
        path, primary = Path(parent).resolve(strict=True), source
    else:
        raise ValueError("Deployment rollback chain contains a cycle")

    for path, source, destination, parent_seal, receipt_bytes, boot in reversed(links):
        if parent_seal is None:
            if source_boot["kind"] != "monitor":
                raise ValueError("An unsealed chained install must originate at a monitor")
        elif parent_seal != seal:
            raise ValueError("Deployment receipt parent chain seal differs")
        seal = rollback_seal(b, path, source, destination, seal, receipt_bytes)
        source_boot = boot
    return source_boot, seal


def chain_preflight(args, mode):
    operation = CHAIN_MODES[mode]
    engine = getattr(args, "engine", False)
    source_pin = getattr(args, "source_chain_sha256", None)
    if engine and (operation != NATIVE_INSTALL or source_pin is None):
        raise ValueError("--engine requires a chained native install and --source-chain-sha256")
    b = bench()
    candidate = b.image(args.candidate, args.candidate_sha256)
    elf_bytes = pinned_file(b, args.elf, args.elf_sha256, "ELF")
    baseline = b.image(TARGET / f"{BASELINE}.candidate", BASELINE_SHA)
    baseline_elf = pinned_file(b, TARGET / f"{BASELINE}.elf", BASELINE_ELF_SHA, "Baseline ELF")

    backup = Path(b.read_file(TARGET / "usb/backup-path", 4096).decode().strip())
    if not backup.is_absolute():
        raise ValueError("Expected an absolute stock backup directory")
    stock = b.image(backup / f"slot-{b.PRIMARY}.bin", b.STOCK_SHA)
    if b.image(backup / f"slot-{b.SECONDARY}.bin", b.STOCK_SHA) != stock:
        raise ValueError("Stock backup slots differ")
    primary = b.read_file(OUT / "verified-primary", 128).decode().strip()
    if primary != args.primary_sha256:
        raise ValueError("Expected primary differs from verified saved primary")
    if primary == args.candidate_sha256:
        raise ValueError("Pinned transition requires a different destination primary")
    parent = args.readbacks.resolve(strict=True)
    rollback = args.rollback_readbacks.resolve(strict=True)
    source_boot, source_seal = verify_rollback_chain(b, parent, rollback, primary, stock, baseline)
    if source_pin is not None and source_pin != source_seal:
        raise ValueError("Source chain SHA-256 differs from expected seal")
    print(f"Source chain SHA-256 {source_seal}", flush=True)
    if (mode == operation and source_boot["kind"] == "native" and operation != NATIVE_RESTORE
            and source_pin is None):
        raise ValueError("Native-origin install requires --source-chain-sha256")
    if operation == NATIVE_RESTORE and source_boot["kind"] != "native":
        raise ValueError("Pinned baseline restore requires native source firmware")
    if operation == NATIVE_RESTORE and (candidate != baseline or elf_bytes != baseline_elf):
        raise ValueError("Native restore requires the exact saved baseline candidate and ELF")

    verify_recovery(b)
    with tempfile.TemporaryDirectory(prefix="echolab-deploy-preflight-") as tmp:
        folder = Path(tmp)
        elf = folder / "menu.elf"
        elf.write_bytes(elf_bytes)
        profile = DMA_PROFILE if operation == MONITOR_INSTALL else PLAYER_PROFILE
        verify_candidate(candidate, elf, profile)
        if operation == MONITOR_INSTALL:
            renderer, checksum = monitor_renderer(b, args, folder)
            replay_loader(elf, profile)
            run(TARGET / "board-venv/bin/python", "-B", ROOT / "board/hello/live_dma_verify.py",
                elf, renderer)
            destination = dict(kind="monitor", checksum=checksum)
        elif operation == NATIVE_INSTALL:
            run(TARGET / "board-venv/bin/python", "-B", ROOT / "scripts/verify-player-memory.py", elf)
            replay_loader(elf, profile)
            destination = run_native_boot_replay(elf)
            if check_boot_receipt(destination) != "native":
                raise ValueError("Expected a native boot proof")
            if engine:
                # The engine sends FLAC16 to Core B and WAV through native
                # DMA. Exercise those routes instead of the legacy decoders.
                replay_engine(elf)
            else:
                for script in ("live_wav_verify.py", "live_flac_verify.py"):
                    run(TARGET / "board-venv/bin/python", "-B", ROOT / "board/hello" / script,
                        elf, "--profile", profile)
        else:
            replay_player(elf)
            destination = dict(kind="baseline", checksum=PLAYER_HOME[0])

    print(f"Offline {mode} preflight passed for HW 1.0.0 bench files", flush=True)
    print(f"Source SHA-256 {primary}\nCandidate SHA-256 {args.candidate_sha256}\n"
          f"ELF SHA-256 {args.elf_sha256}\nBaseline SHA-256 {BASELINE_SHA}\n"
          f"Destination startup proof {destination}", flush=True)
    artifacts = dict(elf=args.elf_sha256)
    if operation == MONITOR_INSTALL:
        artifacts["host_menu"] = args.host_menu_sha256
    if engine:
        artifacts["engine"] = True
    return b, stock, candidate, primary, dict(
        parent=parent, rollback=rollback, baseline=baseline, source_seal=source_seal,
        source_boot=source_boot, destination_boot=destination, artifacts=artifacts)


def sha256_arg(value):
    if not re.fullmatch(r"[0-9a-fA-F]{64}", value):
        raise argparse.ArgumentTypeError("expected a 64-digit SHA-256")
    return value.lower()


def player_preflight(args, *, expected_primary=None, mode=PLAYER_CHECK):
    dma = mode in (DMA_CHECK, DMA_INSTALL)
    restoring = mode in (PLAYER_RESTORE_CHECK, PLAYER_RESTORE)
    profile = DMA_PROFILE if dma else PLAYER_PROFILE
    b = bench()
    candidate = b.image(args.candidate, args.candidate_sha256)
    elf_bytes = pinned_file(b, args.elf, args.elf_sha256, "ELF")

    backup = Path(b.read_file(TARGET / "usb/backup-path", 4096).decode().strip())
    if not backup.is_absolute():
        raise ValueError("Expected an absolute stock backup directory")
    stock = b.image(backup / f"slot-{b.PRIMARY}.bin", b.STOCK_SHA)
    b.image(backup / f"slot-{b.SECONDARY}.bin", b.STOCK_SHA)

    primary = b.read_file(OUT / "verified-primary", 128).decode().strip()
    if not re.fullmatch(r"[0-9a-f]{64}", primary):
        raise ValueError("Invalid verified-primary record")
    if expected_primary is not None and primary != expected_primary:
        raise ValueError("Expected primary differs from verified saved primary")
    old = b.image(args.readbacks / f"after-{b.PRIMARY}.bin", primary)
    b.image(args.readbacks / f"after-{b.SECONDARY}.bin", b.STOCK_SHA)
    old_profile = old[0x30:0x50].rstrip(b"\0")
    if dma and old_profile != b"EchoLab " + PLAYER_PROFILE.encode("ascii"):
        raise ValueError("DMA64 requires a saved integrated player primary")
    if restoring:
        if old_profile != b"EchoLab " + DMA_PROFILE.encode("ascii"):
            raise ValueError("Player restore requires a saved DMA64 primary")
        b.image(args.readbacks / f"before-{b.PRIMARY}.bin", args.candidate_sha256)
        b.image(args.readbacks / f"before-{b.SECONDARY}.bin", b.STOCK_SHA)

    verify_recovery(b)

    # Verify and replay the same pinned ELF bytes, even if the source changes.
    with tempfile.TemporaryDirectory(prefix="echolab-deploy-preflight-") as tmp:
        elf = Path(tmp) / "menu.elf"
        elf.write_bytes(elf_bytes)
        verify_candidate(candidate, elf, profile)
        if dma:
            renderer, checksum = monitor_renderer(b, args, Path(tmp))
            if checksum != DMA_HOME:
                raise ValueError("DMA64 Home frame differs from expected startup proof")
            replay_loader(elf, profile)
            run(TARGET / "board-venv/bin/python", "-B", ROOT / "board/hello/live_dma_verify.py",
                elf, renderer)
        else:
            replay_player(elf)

    label = mode if mode in DIAGNOSTIC_MODES else profile
    print(f"Offline {label} preflight passed for HW 1.0.0 bench files", flush=True)
    print(f"Candidate SHA-256 {args.candidate_sha256}\nELF SHA-256 {args.elf_sha256}", flush=True)
    print(f"Saved primary SHA-256 {primary}\nStock slots SHA-256 {b.STOCK_SHA}\n"
          f"Golden Live recovery SHA-256 {GOLD}", flush=True)
    return b, stock, candidate, primary, old_profile


def check_startup(*, menu_screen=False, sim=None, checksums=None):
    info = health(sim) if sim is not None else health()
    expected_checksums = checksums if checksums is not None else (MENU_READY if menu_screen else (0x29C66F8A,))
    if (info.get("dac_id") != [0x43, 0x13, 0x10]
            or info.get("checksum") not in expected_checksums
            or bool(info["flags"] & 2) != menu_screen):
        raise RuntimeError("Live returned but the startup checks differed")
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
                        choices=["check", "install", "check-restore", "restore", "recover",
                                 "check-sustain", "check-gain", "check-observe", "check-stage",
                                 "check-rail", "check-amp", "check-tone", "check-64",
                                 "check-buffer64", "check-matrix64", "check-edit64", "check-dma64",
                                 PLAYER_CHECK, PLAYER_INSTALL, *DIAGNOSTIC_MODES, *CHAIN_MODES])
    parser.add_argument("--candidate", type=Path, help="exact destination candidate")
    parser.add_argument("--elf", type=Path, help="matching destination ELF")
    parser.add_argument("--candidate-sha256", type=sha256_arg)
    parser.add_argument("--elf-sha256", type=sha256_arg)
    parser.add_argument("--readbacks", type=Path, help="saved source slot readback directory")
    parser.add_argument("--rollback-readbacks", type=Path,
                        help="original baseline player to monitor paired readback directory")
    parser.add_argument("--primary-sha256", type=sha256_arg, help="expected current primary SHA-256")
    parser.add_argument("--source-chain-sha256", type=sha256_arg,
                        help="expected rollback chain seal, required for engine and native-origin installs")
    parser.add_argument("--engine", action="store_true",
                        help="admit experimental audio-engine on a chained native player install")
    parser.add_argument("--host-menu", type=Path, help="matching native DMA64 renderer for offline replay")
    parser.add_argument("--host-menu-sha256", type=sha256_arg)
    parser.add_argument("--location-id", type=lambda value: int(value, 0), help="expected Live USB location")
    parser.add_argument("--registry-id", type=lambda value: int(value, 0), help="expected Live USB registry entry")
    parser.add_argument("--expect-audio-lockout", action="store_true",
                        help="expect flags zero on a verified FLAC or integrated player primary")
    args = parser.parse_args()
    mode = args.mode
    pinned_inputs = (args.candidate, args.elf, args.candidate_sha256, args.elf_sha256, args.readbacks)
    usb_inputs = (args.location_id, args.registry_id)
    operation = CHAIN_MODES.get(mode)
    dma = mode in (DMA_CHECK, DMA_INSTALL) or operation == MONITOR_INSTALL
    writes = mode in (PLAYER_INSTALL, DMA_INSTALL, PLAYER_RESTORE) or mode == operation
    diagnostic = mode in DIAGNOSTIC_MODES
    if args.engine and (operation != NATIVE_INSTALL or args.source_chain_sha256 is None):
        parser.error("--engine requires check-native-player or install-native-player "
                     "and --source-chain-sha256")
    if args.source_chain_sha256 is not None and not operation:
        parser.error("--source-chain-sha256 requires a chained monitor or native mode")
    if bool(args.rollback_readbacks) != bool(operation):
        parser.error("--rollback-readbacks is required only for chained monitor and native modes")
    if not writes and any(value is not None for value in usb_inputs):
        parser.error("USB session arguments require a pinned install or restore")
    if args.expect_audio_lockout and mode != PLAYER_INSTALL:
        parser.error("audio lockout argument requires install-player")
    if args.primary_sha256 is not None and mode != PLAYER_INSTALL and not (diagnostic or operation):
        parser.error("primary digest requires install-player or a pinned diagnostic mode")
    if dma:
        if args.host_menu is None or args.host_menu_sha256 is None:
            parser.error(f"{mode} requires --host-menu and --host-menu-sha256")
    elif args.host_menu is not None or args.host_menu_sha256 is not None:
        parser.error("host menu arguments require a pinned DMA64 mode")
    if mode in (PLAYER_CHECK, PLAYER_INSTALL) or diagnostic or operation:
        if not all(pinned_inputs):
            parser.error(f"{mode} requires --candidate, --elf, --candidate-sha256, "
                         "--elf-sha256 and --readbacks")
        if (writes or diagnostic or operation) and not args.primary_sha256:
            parser.error(f"{mode} requires --primary-sha256")
        if writes and any((value or 0) <= 0 for value in usb_inputs):
            parser.error(f"{mode} requires positive --location-id and --registry-id")
        try:
            if operation and not writes:
                chain_preflight(args, mode)
            elif not writes:
                player_preflight(args, expected_primary=args.primary_sha256, mode=mode)
            else:
                with (OUT / "lock").open("a") as lock:
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    if operation:
                        b, stock, candidate, primary, chain = chain_preflight(args, mode)
                        source_profile = (PLAYER_PROFILE if chain["source_boot"]["kind"] == "native"
                                          else DMA_PROFILE)
                        deploy(b, mode, stock, candidate,
                               expected_live=("live", args.location_id, args.registry_id),
                               expected_primary=primary, previous_profile=source_profile,
                               chain=chain)
                        return
                    b, stock, candidate, primary, old_profile = player_preflight(
                        args, expected_primary=args.primary_sha256, mode=mode)
                    previous_profile = next((profile for profile in SIZE_PROOFS
                                             if old_profile == b"EchoLab " + profile.encode("ascii")), None)
                    if previous_profile is None:
                        raise ValueError("Saved primary has no supported startup proof profile")
                    deploy(b, mode, stock, candidate,
                           expected_live=("live", args.location_id, args.registry_id),
                           expected_primary=primary, previous_profile=previous_profile,
                           expect_audio_lockout=args.expect_audio_lockout)
        except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
            parser.exit(1, f"{mode} failed: {error}\n")
        return
    if any(pinned_inputs):
        parser.error(f"player arguments require {PLAYER_CHECK}")
    OUT.mkdir(exist_ok=True)
    with (OUT / "lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        b = bench()
        backup = Path((TARGET / "usb/backup-path").read_text().strip())
        stock = b.image(backup / "slot-0.bin", b.STOCK_SHA)
        b.image(backup / "slot-26624.bin", b.STOCK_SHA)
        run("cargo", "build", "--locked", "--offline", "-p", "echolab-sim",
            "--target-dir", TARGET)
        large = mode in ("check-64", "check", "install", "check-buffer64",
                         "check-matrix64", "check-edit64", "check-dma64")
        if large:
            profile = "menu64" if mode in ("check", "install") else mode.split("-", 1)[1]
            variant = "live-menu" if profile == "menu64" else "live-" + profile
            opts = ["--" + profile[:-2]] if profile != "64" else []
            with tempfile.TemporaryDirectory(dir=TARGET) as tmp:
                # The menu check refreshes the native release outside this firmware directory.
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
        verify_candidate(new, elf, "menu64" if large else "menu")
        print("Verified candidate", sha256(new).hexdigest(), flush=True)
        if not mode.startswith("check"):
            deploy(b, mode, stock, new)


if __name__ == "__main__":
    main()
