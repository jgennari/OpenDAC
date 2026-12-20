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
           expect_audio_lockout=False):
    record = OUT / "verified-primary"
    allowed = {GOLD}
    if record.exists():
        allowed.add(record.read_text().strip())
    diagnostic = mode in (DMA_INSTALL, PLAYER_RESTORE)
    pinned = mode == PLAYER_INSTALL or diagnostic
    sim = SIM
    if pinned:
        if not expected_live or not expected_primary or previous_profile not in SIZE_PROOFS:
            raise ValueError("Pinned deploy requires a Live session and previous primary proof")
        if diagnostic and (previous_profile != (PLAYER_PROFILE if mode == DMA_INSTALL else DMA_PROFILE)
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
    if mode == DMA_INSTALL:
        require_cal_transport()
    device = current()
    if mode == "restore":
        allowed = {PROBE, GOLD}
    if mode == "install" or mode.startswith("install-") or mode == PLAYER_RESTORE:
        if not device or device[0] != "live":
            raise ValueError("Expected OpenDAC Live or EchoLab Live. Close the app or use restore from Loader.")
        if pinned and device != expected_live:
            raise ValueError(f"Expected Live device {expected_live}, found {device}")
        if mode == PLAYER_RESTORE:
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
    if mode in (PLAYER_INSTALL, PLAYER_RESTORE):
        info = check_startup(menu_screen=True, sim=sim, checksums=PLAYER_HOME)
        require_device(device)
        info["rx152"] = check_profile_size(sim, PLAYER_PROFILE)
    elif mode == DMA_INSTALL:
        info = check_handoff(device, sim)
        info["cal"] = json.loads(run(sys.executable, "-B", ROOT / "scripts/cal_handoff.py",
                                     "--device", "usb-loader-reset", timeout=15,
                                     stdout=subprocess.PIPE, text=True).stdout)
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


def check_handoff(device, sim):
    require_device(device)
    info = health(sim)
    if info["dac_id"] is not None or info["flags"] not in (0, 1) or info["checksum"] != DMA_HOME:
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
    elf_bytes = b.read_file(args.elf, 32 << 20)
    if sha256(elf_bytes).hexdigest() != args.elf_sha256:
        raise ValueError("ELF SHA-256 differs from expected digest")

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

    recovery = b.image(TARGET / "live-stream-33532ee2b0ea74ee.candidate", GOLD)
    recovery_elf = OUT / "golden.elf"
    if not recovery_elf.exists():
        recovery_elf = TARGET / "live-stream-feature/thumbv7m-none-eabi/release/menu"
    verify_candidate(recovery, recovery_elf, "menu")

    # Verify and replay the same pinned ELF bytes, even if the source changes.
    with tempfile.TemporaryDirectory(prefix="echolab-deploy-preflight-") as tmp:
        elf = Path(tmp) / "menu.elf"
        elf.write_bytes(elf_bytes)
        verify_candidate(candidate, elf, profile)
        if dma:
            host = b.read_file(args.host_menu, 32 << 20)
            if sha256(host).hexdigest() != args.host_menu_sha256:
                raise ValueError("Host menu SHA-256 differs from expected digest")
            renderer = Path(tmp) / "host-menu"
            renderer.write_bytes(host)
            renderer.chmod(0o700)
            frame = bytes.fromhex(run(renderer, timeout=10, stdout=subprocess.PIPE, text=True).stdout)
            checksum = 0x811C9DC5
            for pixel in frame:
                checksum = ((checksum ^ pixel) * 0x01000193) & 0xFFFFFFFF
            if len(frame) != 512 or checksum != DMA_HOME:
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
                                 PLAYER_CHECK, PLAYER_INSTALL, *DIAGNOSTIC_MODES])
    parser.add_argument("--candidate", type=Path, help="exact destination candidate")
    parser.add_argument("--elf", type=Path, help="matching destination ELF")
    parser.add_argument("--candidate-sha256", type=sha256_arg)
    parser.add_argument("--elf-sha256", type=sha256_arg)
    parser.add_argument("--readbacks", type=Path, help="saved source slot readback directory")
    parser.add_argument("--primary-sha256", type=sha256_arg, help="expected current primary SHA-256")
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
    dma = mode in (DMA_CHECK, DMA_INSTALL)
    writes = mode in (PLAYER_INSTALL, DMA_INSTALL, PLAYER_RESTORE)
    diagnostic = mode in DIAGNOSTIC_MODES
    if not writes and any(value is not None for value in usb_inputs):
        parser.error("USB session arguments require a pinned install or restore")
    if args.expect_audio_lockout and mode != PLAYER_INSTALL:
        parser.error("audio lockout argument requires install-player")
    if args.primary_sha256 is not None and mode != PLAYER_INSTALL and not diagnostic:
        parser.error("primary digest requires install-player or a pinned diagnostic mode")
    if dma:
        if args.host_menu is None or args.host_menu_sha256 is None:
            parser.error(f"{mode} requires --host-menu and --host-menu-sha256")
    elif args.host_menu is not None or args.host_menu_sha256 is not None:
        parser.error("host menu arguments require a pinned DMA64 mode")
    if mode in (PLAYER_CHECK, PLAYER_INSTALL) or diagnostic:
        if not all(pinned_inputs):
            parser.error(f"{mode} requires --candidate, --elf, --candidate-sha256, "
                         "--elf-sha256 and --readbacks")
        if (writes or diagnostic) and not args.primary_sha256:
            parser.error(f"{mode} requires --primary-sha256")
        if writes and any((value or 0) <= 0 for value in usb_inputs):
            parser.error(f"{mode} requires positive --location-id and --registry-id")
        try:
            if not writes:
                player_preflight(args, expected_primary=args.primary_sha256, mode=mode)
            else:
                with (OUT / "lock").open("a") as lock:
                    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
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
