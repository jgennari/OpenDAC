"""Check tagged archive names and compatibility with older player archives."""

from hashlib import sha256
import json
from pathlib import Path
import runpy
import tarfile
import tempfile
import unittest
from unittest.mock import Mock, patch
from zipfile import ZipFile

SCRIPTS = Path(__file__).resolve().parent
VERSION = "v0.2.5"
COMMIT = "a" * 40
PLAYER = f"opendac-player-{VERSION}"
RX = b"\xaa" * (152 * 1024)


class ReleasePackagingTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.dist = self.root / "dist"
        self.web = self.root / "web"
        self.public = self.root / "site"

    def assert_checksum(self, archive):
        sidecar = self.dist / (archive.name + ".sha256")
        self.assertEqual(sidecar.read_text(), f"{sha256(archive.read_bytes()).hexdigest()}  {archive.name}\n")

    def test_player_and_legacy_staging(self):
        player = runpy.run_path(str(SCRIPTS / "package-player.py"))
        staging = runpy.run_path(str(SCRIPTS / "stage-release.py"))
        elf = self.root / "menu"
        elf.write_bytes(b"ELF fixture")
        with (
            patch.object(player["nano"], "elf_rx", return_value=RX) as extract,
            patch.object(player["subprocess"], "check_output", return_value=COMMIT + "\n"),
        ):
            player["package"](VERSION, elf, self.dist)
        extract.assert_called_once_with(b"ELF fixture", player["nano"].PLAYER_PROFILE)

        archive = self.dist / (PLAYER + ".zip")
        self.assert_checksum(archive)
        with ZipFile(archive) as bundle:
            files = {name: bundle.read(name) for name in bundle.namelist()}
        self.assertEqual(files[PLAYER + ".bin"], RX)
        self.assertNotIn("player.bin", files)
        self.assertIn((PLAYER + ".bin").encode(), files["README.txt"])
        for name in staging["ASSETS"]:
            asset = self.web / name
            asset.parent.mkdir(parents=True, exist_ok=True)
            asset.write_bytes({
                "index.html": staging["MARKER"].encode(),
                "THIRD_PARTY_NOTICES.txt": files["THIRD_PARTY_NOTICES.md"],
            }.get(name, b"web fixture"))

        stage = staging["stage"]
        stage(VERSION, COMMIT, self.web, self.dist, self.public)
        self.assertEqual((self.public / "firmware/player.bin").read_bytes(), RX)
        self.assertEqual((self.public / "firmware/latest.json").read_bytes(), files["latest.json"])
        self.assertIn(f'content="{VERSION}"', (self.public / "index.html").read_text())

        archive.with_suffix(".zip.sha256").write_text("invalid\n")
        with self.assertRaisesRegex(ValueError, "checksum"):
            stage(VERSION, COMMIT, self.web, self.dist, self.root / "invalid")
        archive.with_suffix(".zip.sha256").unlink()
        archive.unlink()

        legacy = self.dist / f"OpenDAC-player-{VERSION}.zip"
        for member in ("player.bin", "opendac-player.bin"):
            with self.subTest(member=member):
                with ZipFile(legacy, "w") as bundle:
                    for name, data in files.items():
                        bundle.writestr(member if name == PLAYER + ".bin" else name, data)
                legacy.with_suffix(".zip.sha256").write_text(
                    f"{sha256(legacy.read_bytes()).hexdigest()}  {legacy.name}\n"
                )
                public = self.root / member
                stage(VERSION, COMMIT, self.web, self.dist, public)
                self.assertEqual((public / "firmware/player.bin").read_bytes(), RX)

    def test_linux_and_windows_simulator_names(self):
        simulator = runpy.run_path(str(SCRIPTS / "package-simulator.py"))
        release = self.root / "cargo/release"
        release.mkdir(parents=True)
        for system, machine, suffix, extension in (
            ("Linux", "x86_64", "", ".tar.gz"),
            ("Windows", "AMD64", ".exe", ".zip"),
        ):
            with self.subTest(system=system):
                fixture = release / ("echolab-sim" + suffix)
                fixture.write_bytes(b"simulator fixture")
                fixture.chmod(0o755)
                run = Mock()
                with (
                    patch.object(simulator["platform"], "system", return_value=system),
                    patch.object(simulator["platform"], "machine", return_value=machine),
                    patch.dict(simulator["os"].environ, {"CARGO_TARGET_DIR": str(release.parent)}),
                    patch.dict(simulator["package"].__globals__, {"run": run}),
                ):
                    simulator["package"](VERSION, self.dist)
                    self.assertEqual(run.call_args.args[0].name,
                                     f"opendac-simulator-{system.lower()}-x86_64-{VERSION}{suffix}")
                    self.assertEqual(run.call_args.args[1], "--help")

                stem = f"opendac-simulator-{system.lower()}-x86_64-{VERSION}"
                archive = self.dist / (stem + extension)
                self.assert_checksum(archive)
                if system == "Linux":
                    with tarfile.open(archive) as bundle:
                        member = bundle.getmember(f"{stem}/{stem}")
                        self.assertTrue(member.mode & 0o111)
                        self.assertEqual(bundle.extractfile(member).read(), fixture.read_bytes())
                else:
                    with ZipFile(archive) as bundle:
                        self.assertEqual(bundle.read(f"{stem}/{stem}.exe"), fixture.read_bytes())

    def test_local_dist_manifest(self):
        manifest_module = runpy.run_path(str(SCRIPTS / "dist_manifest.py"))
        tree = self.root / "bundle"
        (tree / "firmware").mkdir(parents=True)
        (tree / "firmware/player.bin").write_bytes(RX)
        (tree / "web/pkg").mkdir(parents=True)
        (tree / "web/pkg/app.wasm").write_bytes(b"wasm fixture")
        steps = self.root / "steps.tsv"
        steps.write_text(
            "web\tpassed\t2.5\n"
            "hardware-candidate\tskipped\t0\tlocal reference files unavailable\n"
        )
        checks = self.root / "checks.tsv"
        checks.write_text("hardware-memory\tpassed\t4\n")

        manifest = manifest_module["write_manifest"](
            tree,
            version="v0.0.0",
            commit=COMMIT,
            dirty=True,
            started=1_700_000_000.0,
            finished=1_700_000_012.5,
            steps_file=steps,
            checks_file=checks,
            verification_status="passed",
        )
        disk = json.loads((tree / "manifest.json").read_text())
        self.assertEqual(disk, manifest)
        self.assertEqual(disk["schema"], 1)
        self.assertEqual(disk["version"], "v0.0.0")
        self.assertEqual(disk["commit"], COMMIT)
        self.assertTrue(disk["dirty"])
        self.assertEqual(disk["duration_seconds"], 12.5)
        self.assertEqual(disk["verification"], {
            "status": "passed",
            "checks": [{"name": "hardware-memory", "status": "passed", "duration_seconds": 4.0}],
        })
        self.assertEqual(disk["steps"], [
            {"name": "web", "status": "passed", "duration_seconds": 2.5},
            {"name": "hardware-candidate", "status": "skipped", "duration_seconds": 0.0,
             "note": "local reference files unavailable"},
        ])
        self.assertEqual(disk["artifacts"], [
            {"path": "firmware/player.bin", "bytes": len(RX),
             "sha256": sha256(RX).hexdigest()},
            {"path": "web/pkg/app.wasm", "bytes": len(b"wasm fixture"),
             "sha256": sha256(b"wasm fixture").hexdigest()},
        ])
