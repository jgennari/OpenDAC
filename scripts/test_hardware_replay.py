"""Offline checks for reuse of completed local hardware replays."""

import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import hardware_replay as replay


class LocalHardwareReplay(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory()))
        self.enterContext(patch.object(replay, "ROOT", self.root))
        self.bundle = self.root / "target/dist"
        self.published = self.bundle / replay.ELF_PATH
        self.published.parent.mkdir(parents=True)
        self.published.write_bytes(b"verified ELF")
        self.pinned = self.root / "pinned.elf"
        self.pinned.write_bytes(self.published.read_bytes())
        self.receipt = self.bundle / replay.RECEIPT_PATH
        self.snapshot = self.root / "snapshot.json"
        self.inputs = {"fixture": "original", "tool": "1.0"}

        def identity(elf):
            return {"elf_sha256": replay.digest(elf), **self.inputs}

        self.enterContext(patch.object(replay, "identity", side_effect=identity))
        self.snapshot.write_text(json.dumps(identity(self.published)))
        replay.publish(self.published, self.snapshot, self.receipt)
        self.manifest = {
            "schema": 1,
            "verification": {"status": "passed", "checks": [
                {"name": check, "status": "passed"} for check in replay.CHECK_NAMES
            ]},
            "artifacts": [
                {"path": path, "sha256": replay.digest(self.bundle / path)}
                for path in (replay.RECEIPT_PATH, replay.ELF_PATH)
            ],
        }
        self.write_manifest()

    def write_manifest(self):
        (self.bundle / "manifest.json").write_text(json.dumps(self.manifest))

    def test_exact_pinned_elf_matches_verified_build(self):
        replay.verify_local_replay(self.pinned)

    def test_stale_identity_and_changed_elf_are_rejected(self):
        for key, changed in (("fixture", "updated"), ("tool", "2.0")):
            with self.subTest(key=key), patch.dict(self.inputs, {key: changed}):
                with self.assertRaisesRegex(ValueError, "identity differs"):
                    replay.verify_local_replay(self.pinned)
        self.pinned.write_bytes(b"other ELF")
        with self.assertRaisesRegex(ValueError, "identity differs"):
            replay.verify_local_replay(self.pinned)

    def test_manifest_must_report_each_reusable_check_once(self):
        verification = self.manifest["verification"]
        verification["status"] = "not-run"
        self.write_manifest()
        with self.assertRaisesRegex(ValueError, "lacks successful verification"):
            replay.verify_local_replay(self.pinned)
        verification["status"] = "passed"
        for check in verification["checks"]:
            with self.subTest(check=check["name"]), patch.dict(check, status="failed"):
                self.write_manifest()
                with self.assertRaisesRegex(ValueError, check["name"]):
                    replay.verify_local_replay(self.pinned)

    def test_both_published_artifacts_must_match_manifest(self):
        for artifact in self.manifest["artifacts"]:
            with self.subTest(artifact=artifact["path"]), patch.dict(artifact, sha256="0" * 64):
                self.write_manifest()
                with self.assertRaisesRegex(ValueError, "artifact differs"):
                    replay.verify_local_replay(self.pinned)

    def test_published_elf_also_must_match_receipt(self):
        self.published.write_bytes(b"different ELF with valid manifest hash")
        self.manifest["artifacts"][1]["sha256"] = replay.digest(self.published)
        self.write_manifest()
        with self.assertRaisesRegex(ValueError, "identity differs"):
            replay.verify_local_replay(self.pinned)

    def test_receipt_cannot_be_redirected_to_an_external_file(self):
        external = self.root / "external-receipt.json"
        self.receipt.rename(external)
        self.receipt.symlink_to(external)
        with self.assertRaisesRegex(ValueError, "Untrusted local build path"):
            replay.verify_local_replay(self.pinned)

    def test_publish_requires_unchanged_inputs(self):
        self.inputs["tool"] = "2.0"
        output = self.root / "stale.json"
        with self.assertRaisesRegex(ValueError, "inputs changed"):
            replay.publish(self.published, self.snapshot, output)
        self.assertFalse(output.exists())


if __name__ == "__main__":
    unittest.main()
