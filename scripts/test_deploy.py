"""Offline tests using an in-memory Loader and synthetic saved slots."""
from contextlib import redirect_stdout
from hashlib import sha256
import io
from pathlib import Path
import tempfile
from threading import Barrier
from types import ModuleType, SimpleNamespace
import unittest
from unittest.mock import MagicMock, patch

import deploy as d


class Flash:
    def __init__(self, stock, old):
        self.old = bytearray(old)
        self.stock = stock
        self.writes = []
        self.disconnect = False

    def read(self, lba, count):
        assert 0 < count <= 16
        if lba >= 26624:
            offset = (lba - 26624) * 512
            return self.stock[offset:offset + count * 512]
        if self.writes and self.disconnect:
            raise OSError("detached")
        return bytes(self.old[lba * 512:(lba + count) * 512])

    def write(self, lba, data):
        start = lba * 512
        assert 0 < len(data) <= 8192 and start + len(data) <= len(self.old)
        self.writes.append(lba)
        self.old[start:start + len(data)] = data


class Identity(unittest.TestCase):
    def test_usb_registry_accepts_only_exact_live_pairs(self):
        node = {"idVendor": 0x1209, "idProduct": 1, "locationID": 1,
                "IORegistryEntryID": 2}
        for vendor, product in (("OpenDAC", "OpenDAC Live"), ("EchoLab", "EchoLab Live")):
            names = {"USB Vendor Name": vendor, "USB Product Name": product}
            with self.subTest(names=names):
                self.assertEqual(list(d.devices({**node, **names})), [("live", 1, 2)])
        for vendor, product in (("OpenDAC", "EchoLab Live"), ("EchoLab", "OpenDAC Live"),
                                (None, "OpenDAC Live"), ("opendac", "OpenDAC Live")):
            with self.subTest(vendor=vendor, product=product), self.assertRaises(ValueError):
                list(d.devices({**node, "USB Vendor Name": vendor, "USB Product Name": product}))
        loader = {**node, "idVendor": 0x2207, "idProduct": 0x262d}
        self.assertEqual(list(d.devices(loader)), [("loader", 1, 2)])

    @patch("deploy.run")
    def test_slot_verification_preserves_exact_bytes_and_rejects_mixed_pairs(self, run):
        def descriptor(name):
            return bytes((2 + len(name) * 2, 3)) + name.encode("utf-16le")

        def verify(*args):
            self.assertEqual(Path(args[4]).read_bytes(), candidate)
            self.assertEqual(args[6:], ("--profile", profile))

        run.side_effect = verify
        for profile in ("menu", "menu64", d.PLAYER_PROFILE):
            for vendor, product in (("OpenDAC", "OpenDAC Live"), ("EchoLab", "EchoLab Live")):
                candidate = descriptor(vendor) + descriptor(product)
                d.verify_candidate(candidate, Path("menu.elf"), profile)
        self.assertEqual(run.call_count, 6)
        for candidate in (descriptor("OpenDAC") + descriptor("EchoLab Live"),
                          descriptor("EchoLab") + descriptor("OpenDAC Live"),
                          descriptor("OpenDAC Live")):
            with self.assertRaisesRegex(ValueError, "missing Live USB identity"):
                d.verify_candidate(candidate, Path("menu.elf"), "menu64")
        self.assertEqual(run.call_count, 6)


class PlayerPreflight(unittest.TestCase):
    def setUp(self):
        target = Path(self.enterContext(tempfile.TemporaryDirectory()))
        out = target / "deploy"
        readbacks = out / "slots-test"
        backup = target / "backups"
        for directory in (target / "usb", readbacks, backup):
            directory.mkdir(parents=True)
        self.enterContext(patch.object(d, "TARGET", target))
        self.enterContext(patch.object(d, "OUT", out))
        self.enterContext(redirect_stdout(io.StringIO()))
        self.verify = self.enterContext(patch.object(d, "verify_candidate"))
        self.replay_player = d.replay_player
        self.replay = self.enterContext(patch.object(d, "replay_player"))
        self.bench = self.enterContext(patch.object(d, "bench")).return_value
        self.bench.PRIMARY, self.bench.SECONDARY = 0, 26624
        self.bench.read_file.side_effect = lambda path, limit: path.read_bytes()

        def image(path, expected):
            data = path.read_bytes()
            if sha256(data).hexdigest() != expected:
                raise ValueError(f"Wrong digest for {path.name}")
            return data

        self.bench.image.side_effect = image
        self.bench.STOCK_SHA = sha256(b"stock").hexdigest()
        self.enterContext(patch.object(d, "GOLD", sha256(b"golden").hexdigest()))
        for name, data in {
            "usb/backup-path": str(backup).encode(),
            "backups/slot-0.bin": b"stock",
            "backups/slot-26624.bin": b"stock",
            "deploy/verified-primary": sha256(self.previous_primary).hexdigest().encode(),
            "deploy/slots-test/after-0.bin": self.previous_primary,
            "deploy/slots-test/after-26624.bin": b"stock",
            "live-stream-33532ee2b0ea74ee.candidate": b"golden",
            "deploy/golden.elf": b"golden elf",
            "player.candidate": b"player",
            "player.elf": b"player elf",
        }.items():
            (target / name).write_bytes(data)
        self.args = SimpleNamespace(candidate=target / "player.candidate", elf=target / "player.elf",
                                    candidate_sha256=sha256(b"player").hexdigest(),
                                    elf_sha256=sha256(b"player elf").hexdigest(), readbacks=readbacks)

    previous_primary = bytes(0x30) + b"EchoLab menu96-flac".ljust(32, b"\0")

    def argv(self, mode):
        return ["deploy", mode, "--candidate", str(self.args.candidate),
                "--elf", str(self.args.elf), "--candidate-sha256", self.args.candidate_sha256,
                "--elf-sha256", self.args.elf_sha256, "--readbacks", str(self.args.readbacks)]

    def test_checks_pinned_player_and_recovery_profiles_without_deploy_state(self):
        def verify(candidate, elf, profile):
            if profile == d.PLAYER_PROFILE:
                self.assertEqual(candidate, b"player")
                self.assertEqual(elf.read_bytes(), b"player elf")
                self.args.elf.write_bytes(b"changed after verification")
            else:
                self.assertEqual((candidate, elf.read_bytes(), profile), (b"golden", b"golden elf", "menu"))

        self.verify.side_effect = verify
        self.replay.side_effect = lambda elf: self.assertEqual(elf.read_bytes(), b"player elf")
        with (patch("sys.argv", self.argv(d.PLAYER_CHECK)), patch.object(d, "deploy") as deploy,
              patch.object(d, "current") as current, patch.object(d.fcntl, "flock") as flock):
            d.main()
        self.assertEqual([call.args[2] for call in self.verify.call_args_list], ["menu", d.PLAYER_PROFILE])
        self.replay.assert_called_once_with(self.verify.call_args.args[1])
        for mock in (deploy, current, flock, self.bench.connect):
            mock.assert_not_called()
        self.assertFalse((d.OUT / "lock").exists())

    def test_rejects_changed_inputs_before_replay(self):
        for name in ("player.candidate", "player.elf", "backups/slot-0.bin", "backups/slot-26624.bin",
                     "deploy/verified-primary", "deploy/slots-test/after-0.bin",
                     "deploy/slots-test/after-26624.bin", "live-stream-33532ee2b0ea74ee.candidate"):
            path = d.TARGET / name
            original = path.read_bytes()
            with self.subTest(name=name):
                path.write_bytes(b"wrong")
                with self.assertRaises(ValueError):
                    d.player_preflight(self.args)
                path.write_bytes(original)
        self.verify.assert_not_called()
        self.replay.assert_not_called()

    def test_failed_pair_verification_stops_before_replay(self):
        for profile in ("menu", d.PLAYER_PROFILE):
            def verify(candidate, elf, actual):
                if actual == profile:
                    raise ValueError("mismatched pair")

            with self.subTest(profile=profile), self.assertRaisesRegex(ValueError, "mismatched pair"):
                self.verify.side_effect = verify
                d.player_preflight(self.args)
        self.replay.assert_not_called()

    def test_incomplete_or_physical_player_mode_rejected_during_parsing(self):
        for argv in ([d.PLAYER_CHECK], ["install-menu152-player"], ["install-player"],
                     ["install", "--candidate", "player.candidate"],
                     [d.PLAYER_CHECK, "--elf-sha256", "bad"]):
            with (self.subTest(argv=argv), patch("sys.argv", ["deploy", *argv]),
                  patch("sys.stderr", io.StringIO()), self.assertRaises(SystemExit) as error):
                d.main()
            self.assertEqual(error.exception.code, 2)
        self.bench.image.assert_not_called()
        self.assertFalse((d.OUT / "lock").exists())

    def test_install_passes_only_preflighted_candidate_and_pinned_session(self):
        primary = sha256(self.previous_primary).hexdigest()
        install = self.argv(d.PLAYER_INSTALL) + ["--location-id", "0x10", "--registry-id", "30"]
        with patch.object(d, "deploy") as deploy:
            with patch("sys.argv", [*install, "--primary-sha256", primary, "--expect-audio-lockout"]):
                d.main()
            deploy.assert_called_once_with(self.bench, d.PLAYER_INSTALL, b"stock", b"player",
                                           expected_live=("live", 16, 30), expected_primary=primary,
                                           previous_profile="menu96-flac", expect_audio_lockout=True)
            deploy.reset_mock()
            with (patch("sys.argv", [*install, "--primary-sha256", "0" * 64]),
                  patch("sys.stderr", io.StringIO()), self.assertRaises(SystemExit) as error):
                d.main()
            self.assertEqual(error.exception.code, 1)
            deploy.assert_not_called()

    def test_install_preflight_failure_never_enters_device_path(self):
        argv = self.argv(d.PLAYER_INSTALL) + ["--primary-sha256", sha256(self.previous_primary).hexdigest(),
                                            "--location-id", "16", "--registry-id", "30"]
        with (patch("sys.argv", argv), patch.object(d, "deploy") as deploy,
              patch("sys.stderr", io.StringIO()), self.assertRaises(SystemExit) as error):
            self.replay.side_effect = ValueError("replay failure")
            d.main()
        self.assertEqual(error.exception.code, 1)
        deploy.assert_not_called()

    def test_replay_uses_memory_audit_and_the_same_elf(self):
        ref = d.TARGET / "ref"
        ref.mkdir()
        raw = ref / "NANO_test.img.raw"
        raw.touch()
        with patch.object(d, "run") as run:
            self.replay_player(self.args.elf)
        commands = [call.args for call in run.call_args_list]
        self.assertEqual(commands[0][2:], (d.ROOT / "scripts/verify-player-memory.py", self.args.elf))
        self.assertEqual(commands[1][2:], (d.ROOT / "board/image/loader_check.py", raw, self.args.elf,
                                           "--profile", d.PLAYER_PROFILE))
        self.assertEqual(len(commands), 11)
        self.assertIn((d.ROOT / "board/hello/live_stop_verify.py", self.args.elf, "--tracks", "32"),
                      [command[2:] for command in commands])
        self.assertEqual([cmd[-1] for cmd in commands if "--cd" in cmd], ["1100", "2100", "3200"])
        self.assertTrue(all(call.kwargs.get("timeout", 0) > 0 for call in run.call_args_list))
        self.assertTrue(all(self.args.elf in command for command in commands))


    def diagnostic_argv(self, mode):
        primary = sha256(self.args.readbacks.joinpath("after-0.bin").read_bytes()).hexdigest()
        argv = self.argv(mode) + ["--primary-sha256", primary]
        if mode in (d.DMA_CHECK, d.DMA_INSTALL):
            host = d.TARGET / "renderer"
            host.write_bytes(b"native renderer")
            argv += ["--host-menu", str(host), "--host-menu-sha256", sha256(host.read_bytes()).hexdigest()]
        if mode in (d.DMA_INSTALL, d.PLAYER_RESTORE):
            argv += ["--location-id", "16", "--registry-id", "30"]
        return argv

    def make_monitor_readbacks(self):
        monitor = bytes(0x30) + b"EchoLab menu64".ljust(32, b"\0")
        (d.OUT / "verified-primary").write_text(sha256(monitor).hexdigest())
        for name, data in (("after-0.bin", monitor), ("before-0.bin", b"player"),
                           ("before-26624.bin", b"stock")):
            (self.args.readbacks / name).write_bytes(data)

    def test_dma_replay_gates_install_and_pins_original_bytes(self):
        player = bytes(0x30) + b"EchoLab menu152-player".ljust(32, b"\0")
        (d.OUT / "verified-primary").write_text(sha256(player).hexdigest())
        (self.args.readbacks / "after-0.bin").write_bytes(player)
        with (patch.object(d, "replay_loader") as loader, patch.object(d, "run") as run,
              patch.object(d, "DMA_HOME", 0x4D7705C5),
              patch.object(d, "deploy") as deploy, patch.object(d, "current") as current):
            def verify(*args, **kwargs):
                if len(args) == 1:
                    self.assertEqual(args[0].read_bytes(), b"native renderer")
                    return SimpleNamespace(stdout="00" * 512)
                elf, renderer = args[-2:]
                self.assertEqual(elf.read_bytes(), b"player elf")
                self.assertEqual(renderer.read_bytes(), b"native renderer")

            run.side_effect = verify
            with patch("sys.argv", self.diagnostic_argv(d.DMA_CHECK)):
                d.main()
            deploy.assert_not_called()
            current.assert_not_called()
            self.assertFalse((d.OUT / "lock").exists())
            self.assertEqual(loader.call_args.args[1], "menu64")
            self.replay.assert_not_called()
            with patch("sys.argv", self.diagnostic_argv(d.DMA_INSTALL)):
                d.main()
            self.assertEqual(deploy.call_args.args[1:], (d.DMA_INSTALL, b"stock", b"player"))
            self.assertEqual(deploy.call_args.kwargs["previous_profile"], d.PLAYER_PROFILE)
            deploy.reset_mock()
            run.side_effect = RuntimeError("monitor replay failed")
            with (patch("sys.argv", self.diagnostic_argv(d.DMA_INSTALL)),
                  patch("sys.stderr", io.StringIO()), self.assertRaises(SystemExit) as error):
                d.main()
            self.assertEqual(error.exception.code, 1)
            deploy.assert_not_called()

    def test_restore_requires_the_exact_preimage_and_both_stock_readbacks(self):
        self.make_monitor_readbacks()
        with patch.object(d, "deploy") as deploy, patch.object(d, "current") as current:
            with patch("sys.argv", self.diagnostic_argv(d.PLAYER_RESTORE_CHECK)):
                d.main()
            deploy.assert_not_called()
            current.assert_not_called()
            with patch("sys.argv", self.diagnostic_argv(d.PLAYER_RESTORE)):
                d.main()
            self.assertEqual(deploy.call_args.args[1:], (d.PLAYER_RESTORE, b"stock", b"player"))
            self.assertEqual(deploy.call_args.kwargs["previous_profile"], "menu64")
            deploy.reset_mock()
            for name in ("before-0.bin", "before-26624.bin", "after-26624.bin"):
                path = self.args.readbacks / name
                original = path.read_bytes()
                with self.subTest(name=name):
                    path.write_bytes(b"wrong")
                    with (patch("sys.argv", self.diagnostic_argv(d.PLAYER_RESTORE)),
                          patch("sys.stderr", io.StringIO()), self.assertRaises(SystemExit) as error):
                        d.main()
                    self.assertEqual(error.exception.code, 1)
                    path.write_bytes(original)
            deploy.assert_not_called()


class ChainPreflight(unittest.TestCase):
    previous_primary = b"\0" * 0x30 + b"EchoLab menu64".ljust(32, b"\0")
    argv = PlayerPreflight.argv

    def setUp(self):
        PlayerPreflight.setUp(self)
        self.baseline = bytes(0x30) + b"EchoLab menu152-player".ljust(32, b"\0")
        self.updated = self.previous_primary + b"updated"
        self.native = self.baseline + b"native"
        self.hardware = bytes(0x30) + b"EchoLab menu192-native".ljust(32, b"\0")
        self.root = self.args.readbacks
        self.args.rollback_readbacks = self.root
        self.args.primary_sha256 = sha256(self.previous_primary).hexdigest()
        self.args.host_menu = d.TARGET / "host-menu"
        self.args.host_menu.write_bytes(b"renderer")
        self.args.host_menu_sha256 = sha256(b"renderer").hexdigest()
        self.baseline_elf = b"baseline ELF"
        for attr, name, data in (("BASELINE_SHA", "candidate", self.baseline),
                                 ("BASELINE_ELF_SHA", "elf", self.baseline_elf)):
            (d.TARGET / f"{d.BASELINE}.{name}").write_bytes(data)
            self.enterContext(patch.object(d, attr, sha256(data).hexdigest()))
        (self.root / "before-0.bin").write_bytes(self.baseline)
        (self.root / "before-26624.bin").write_bytes(b"stock")
        self.loader = self.enterContext(patch.object(d, "replay_loader"))
        self.run = self.enterContext(patch.object(d, "run", return_value=SimpleNamespace(
            stdout=bytes(512).hex())))
        self.replay_native = self.enterContext(patch.object(d, "run_native_boot_replay"))
        self.replay_native.return_value = dict(kind="native", checksum=0x81234567, status=[0] * 14)

    def set_destination(self, candidate, elf):
        self.args.candidate.write_bytes(candidate)
        self.args.elf.write_bytes(elf)
        self.args.candidate_sha256 = sha256(candidate).hexdigest()
        self.args.elf_sha256 = sha256(elf).hexdigest()

    def save_transition(self, name, before, after, chain, *, legacy=False):
        folder = d.OUT / name
        folder.mkdir()
        source, destination = (sha256(image).hexdigest() for image in (before, after))
        for phase, image in (("before", before), ("after", after)):
            (folder / f"{phase}-0.bin").write_bytes(image)
            (folder / f"{phase}-26624.bin").write_bytes(b"stock")
        receipt = dict(parent=str(chain["parent"]), source=source,
                       destination=destination, boot=chain["destination_boot"])
        if not legacy:
            receipt.update(parent_chain=chain["source_seal"], artifacts=chain["artifacts"])
        (folder / "deployment.json").write_text(d.json.dumps(receipt))
        (d.OUT / "verified-primary").write_text(destination)
        self.args.readbacks = folder
        self.args.primary_sha256 = destination
        return folder

    def test_chained_monitor_update_native_install_and_exact_restore(self):
        self.set_destination(self.updated, b"updated ELF")
        *_, chain = d.chain_preflight(self.args, "check-monitor")
        self.assertEqual(chain["source_boot"], dict(kind="monitor", checksum=d.DMA_HOME))
        self.assertEqual(chain["destination_boot"],
                         dict(kind="monitor", checksum=d.frame_checksum(bytes(512))))
        self.save_transition("slots-updated", self.previous_primary, self.updated, chain)
        self.set_destination(self.native, b"native ELF")
        *_, chain = d.chain_preflight(self.args, "check-native-player")
        self.assertEqual(chain["source_boot"]["checksum"], d.frame_checksum(bytes(512)))
        self.assertEqual(chain["destination_boot"], self.replay_native.return_value)
        self.replay_native.assert_called_once()
        self.save_transition("slots-native", self.updated, self.native, chain)
        self.set_destination(self.baseline, self.baseline_elf)
        *_, chain = d.chain_preflight(self.args, "check-restore-native-player")
        self.assertEqual(chain["source_boot"], self.replay_native.return_value)
        self.assertEqual(chain["destination_boot"], dict(kind="baseline", checksum=d.PLAYER_HOME[0]))
        self.replay.assert_called_once()
        self.assertEqual([call.args[1] for call in self.loader.call_args_list],
                         [d.DMA_PROFILE, d.PLAYER_PROFILE])
        self.bench.connect.assert_not_called()

    def test_iterates_native_native_monitor_and_rejects_changed_chain_pins(self):
        self.set_destination(self.native, b"native ELF")
        *_, first = d.chain_preflight(self.args, "check-native-player")
        # The first native install can predate sealed receipts.
        first_folder = self.save_transition("slots-native", self.previous_primary,
                                            self.native, first, legacy=True)
        second_image = self.native + b"updated"
        self.set_destination(second_image, b"updated native ELF")
        with self.assertRaisesRegex(ValueError, "requires --source-chain-sha256"):
            d.chain_preflight(self.args, d.NATIVE_INSTALL)
        *_, second = d.chain_preflight(self.args, "check-native-player")
        self.args.source_chain_sha256 = second["source_seal"]
        *_, install = d.chain_preflight(self.args, d.NATIVE_INSTALL)
        self.assertEqual(install, second)
        self.assertEqual(install["source_boot"], first["destination_boot"])
        second_folder = self.save_transition("slots-native-updated", self.native, second_image, second)
        self.set_destination(self.updated, b"monitor ELF")
        with self.assertRaisesRegex(ValueError, "Source chain SHA-256 differs"):
            d.chain_preflight(self.args, "check-monitor")
        self.args.source_chain_sha256 = None
        *_, third = d.chain_preflight(self.args, "check-monitor")
        self.args.source_chain_sha256 = third["source_seal"]
        *_, install = d.chain_preflight(self.args, d.MONITOR_INSTALL)
        self.assertEqual(install, third)
        self.assertEqual(install["source_boot"]["kind"], "native")
        self.assertEqual(install["destination_boot"]["kind"], "monitor")
        self.bench.connect.assert_not_called()

        receipt_path = first_folder / "deployment.json"
        original = receipt_path.read_text()
        receipt = d.json.loads(original)
        receipt["boot"]["checksum"] ^= 1
        receipt_path.write_text(d.json.dumps(receipt))
        with self.assertRaisesRegex(ValueError, "parent chain seal differs"):
            d.chain_preflight(self.args, "check-monitor")
        receipt_path.write_text(original)

        receipt_path = second_folder / "deployment.json"
        original = receipt_path.read_text()
        receipt = d.json.loads(original)
        receipt["boot"]["checksum"] ^= 1
        receipt_path.write_text(d.json.dumps(receipt))
        with self.assertRaisesRegex(ValueError, "Source chain SHA-256 differs"):
            d.chain_preflight(self.args, "check-monitor")
        del receipt["parent_chain"]
        receipt_path.write_text(d.json.dumps(receipt))
        with self.assertRaisesRegex(ValueError, "unsealed chained install must originate at a monitor"):
            d.chain_preflight(self.args, "check-monitor")

    def test_restore_preserves_exact_baseline_after_multiple_native_installs(self):
        for index, before in enumerate((self.previous_primary, self.native)):
            after = self.native if index == 0 else self.native + b"updated"
            self.set_destination(after, b"native ELF")
            *_, chain = d.chain_preflight(self.args, "check-native-player")
            self.save_transition(f"slots-native-{index}", before, after, chain)
        self.set_destination(self.baseline, self.baseline_elf)
        *_, restore = d.chain_preflight(self.args, "check-restore-native-player")
        self.assertEqual(restore["source_boot"]["kind"], "native")
        self.assertEqual(restore["destination_boot"]["kind"], "baseline")

    def test_every_rollback_pair_is_required_before_any_replay(self):
        self.set_destination(self.native, b"native ELF")
        *_, chain = d.chain_preflight(self.args, "check-native-player")
        child = self.save_transition("slots-native", self.previous_primary, self.native, chain)
        self.set_destination(self.baseline, self.baseline_elf)
        self.verify.reset_mock()
        for folder in (self.root, child):
            for phase in ("before", "after"):
                for slot in (0, 26624):
                    path = folder / f"{phase}-{slot}.bin"
                    value = path.read_bytes()
                    path.write_bytes(b"wrong")
                    with self.subTest(path=path), self.assertRaises(ValueError):
                        d.chain_preflight(self.args, "check-restore-native-player")
                    path.write_bytes(value)
        self.set_destination(self.baseline, b"other ELF")
        with self.assertRaisesRegex(ValueError, "exact saved baseline"):
            d.chain_preflight(self.args, "check-restore-native-player")
        self.verify.assert_not_called()
        self.bench.connect.assert_not_called()

    def test_engine_replays_verified_elf_and_preserves_native_recovery(self):
        elf_bytes = b"engine ELF"
        self.set_destination(self.native, elf_bytes)
        self.args.engine = True
        self.args.source_chain_sha256 = d.rollback_seal(
            self.bench, self.root.resolve(), d.BASELINE_SHA, self.args.primary_sha256)
        expected_scripts = ["verify-player-memory.py", "verify-engine-pcm.py", "live_engine_verify.py",
                            "live_engine_play_verify.py"]
        invoked = []

        def run(*args, **kwargs):
            script, staged = args[2:4]
            self.assertEqual(staged.read_bytes(), elf_bytes)
            self.assertNotEqual(staged, self.args.elf)
            invoked.append((script.name, staged))

        self.run.side_effect = run
        *_, chain = d.chain_preflight(self.args, "check-native-player")
        staged = self.loader.call_args.args[0]
        self.assertEqual(invoked, [(name, staged) for name in expected_scripts])
        self.verify.assert_any_call(self.native, staged, d.PLAYER_PROFILE)
        self.replay_native.assert_called_once_with(staged, d.PLAYER_PROFILE,
                                                   expected_output_route=d.DIGITAL_OUTPUT)
        self.assertEqual(chain["artifacts"], dict(elf=self.args.elf_sha256, engine=True))
        folder = self.save_transition("slots-engine", self.previous_primary, self.native, chain)
        self.args.source_chain_sha256 = d.rollback_seal(
            self.bench, folder.resolve(), sha256(self.previous_primary).hexdigest(),
            self.args.primary_sha256, chain["source_seal"], (folder / "deployment.json").read_bytes())
        self.args.engine = False
        self.set_destination(self.baseline, self.baseline_elf)
        *_, restore = d.chain_preflight(self.args, "check-restore-native-player")
        self.assertEqual(restore["source_boot"], chain["destination_boot"])
        self.replay.assert_called_once()
        self.bench.connect.assert_not_called()

    def test_output_irq_replays_the_pinned_destination_with_chained_source_seal(self):
        self.set_destination(self.hardware, b"IRQ ELF")
        self.args.output_irq = True
        self.replay_native.return_value["profile"] = d.HARDWARE_PROFILE
        self.replay_native.return_value["output_route"] = d.CODEC_IRQ_OUTPUT
        self.args.source_chain_sha256 = d.rollback_seal(
            self.bench, self.root.resolve(), d.BASELINE_SHA, self.args.primary_sha256)
        invoked = []
        concurrent = Barrier(5, timeout=5)

        def run(*args, **kwargs):
            self.assertEqual(args[3].read_bytes(), b"IRQ ELF")
            invoked.append((args[2].name, args[3], args[4:]))
            if args[2].name == "live_engine_irq_verify.py" and args[4:][-1] not in (
                    "gain-readback", "gain-bus-nack"):
                concurrent.wait()

        self.run.side_effect = run
        *_, chain = d.chain_preflight(self.args, "check-native-player")
        staged = self.loader.call_args.args[0]
        profile_args = ("--profile", d.HARDWARE_PROFILE)
        self.verify.assert_any_call(self.hardware, staged, d.HARDWARE_PROFILE)
        self.loader.assert_called_once_with(staged, d.HARDWARE_PROFILE)
        self.replay_native.assert_called_once_with(staged, d.HARDWARE_PROFILE,
                                                   expected_output_route=d.CODEC_IRQ_OUTPUT)
        self.assertEqual(chain["destination_boot"]["profile"], d.HARDWARE_PROFILE)
        self.assertEqual(chain["destination_boot"]["output_route"], d.CODEC_IRQ_OUTPUT)
        self.assertEqual(invoked[:2], [("verify-player-memory.py", staged, profile_args),
                                      ("live_output_profile_verify.py", staged, profile_args)])
        self.assertCountEqual(invoked[2:], [
            ("live_engine_irq_verify.py", staged, profile_args + options)
            for options in (("--codec-irq", "--restart"), ("--volume-lifecycle",),
                            ("--codec-irq", "--fault", "unmute"),
                            ("--codec-irq", "--fault", "stuck"), ("--fault", "irq-readback"),
                            ("--fault", "gain-readback"), ("--fault", "gain-bus-nack"))
        ])
        self.assertEqual(chain["artifacts"], dict(elf=self.args.elf_sha256, engine=True))
        self.bench.connect.assert_not_called()

    def test_explicit_local_reuse_preserves_fresh_install_checks(self):
        self.set_destination(self.hardware, b"IRQ ELF")
        self.args.output_irq = self.args.reuse_hardware_replay = True
        self.args.source_chain_sha256 = d.rollback_seal(
            self.bench, self.root.resolve(), d.BASELINE_SHA, self.args.primary_sha256)
        self.replay_native.return_value.update(profile=d.HARDWARE_PROFILE, output_route=d.CODEC_IRQ_OUTPUT)
        for eligible in (True, False):
            with self.subTest(eligible=eligible), patch.object(
                    d, "reuse_local_hardware_replay", return_value=eligible) as reuse:
                self.run.reset_mock()
                self.loader.reset_mock()
                self.replay_native.reset_mock()
                d.chain_preflight(self.args, d.NATIVE_INSTALL)
                staged = self.loader.call_args.args[0]
                self.verify.assert_any_call(self.hardware, staged, d.HARDWARE_PROFILE)
                self.loader.assert_called_once_with(staged, d.HARDWARE_PROFILE)
                self.replay_native.assert_called_once_with(
                    staged, d.HARDWARE_PROFILE, expected_output_route=d.CODEC_IRQ_OUTPUT)
                reuse.assert_called_once_with(staged)
                invoked = [(call.args[2].name, call.args[6:]) for call in self.run.call_args_list]
                expected = [
                    ("verify-player-memory.py", ()),
                    ("live_engine_irq_verify.py", ("--volume-lifecycle",)),
                    ("live_engine_irq_verify.py", ("--fault", "irq-readback")),
                    ("live_engine_irq_verify.py", ("--fault", "gain-readback")),
                    ("live_engine_irq_verify.py", ("--fault", "gain-bus-nack")),
                ]
                if not eligible:
                    expected += [
                        ("live_output_profile_verify.py", ()),
                        ("live_engine_irq_verify.py", ("--codec-irq", "--restart")),
                        ("live_engine_irq_verify.py", ("--codec-irq", "--fault", "unmute")),
                        ("live_engine_irq_verify.py", ("--codec-irq", "--fault", "stuck")),
                    ]
                self.assertCountEqual(invoked, expected)
        self.bench.connect.assert_not_called()

    def test_hardware_replay_must_prove_192_before_irq_scenarios(self):
        self.set_destination(self.hardware, b"IRQ ELF")
        self.args.output_irq = True
        self.args.source_chain_sha256 = d.rollback_seal(
            self.bench, self.root.resolve(), d.BASELINE_SHA, self.args.primary_sha256)
        with (patch.object(d, "replay_output_irq") as replay_irq,
              self.assertRaisesRegex(ValueError, "boot proof differs from destination profile")):
            d.chain_preflight(self.args, "check-native-player")
        replay_irq.assert_not_called()
        self.bench.connect.assert_not_called()

    def test_standard_irq_rejects_legacy_route_before_playback_replays(self):
        self.set_destination(self.hardware, b"legacy IRQ ELF")
        self.args.output_irq = True
        self.args.source_chain_sha256 = d.rollback_seal(
            self.bench, self.root.resolve(), d.BASELINE_SHA, self.args.primary_sha256)
        self.replay_native.return_value.update(profile=d.HARDWARE_PROFILE, output_route=d.DIGITAL_OUTPUT)
        with (patch.object(d, "replay_output_irq") as replay_irq,
              self.assertRaisesRegex(ValueError, "destination output route 2")):
            d.chain_preflight(self.args, "check-native-player")
        replay_irq.assert_not_called()
        self.bench.connect.assert_not_called()

    def test_bench_gain_replays_all_scenarios_concurrently_before_install(self):
        self.set_destination(self.hardware, b"bench gain ELF")
        self.replay_native.return_value["profile"] = d.HARDWARE_PROFILE
        source = d.rollback_seal(
            self.bench, self.root.resolve(), d.BASELINE_SHA, self.args.primary_sha256)
        pins = ["--primary-sha256", self.args.primary_sha256,
                "--rollback-readbacks", str(self.root), "--source-chain-sha256", source,
                "--output-irq", "--bench-gain"]
        expected = {
            ("--bench-gain", "--restart"), ("--bench-gain", "--fault", "unmute"),
            ("--bench-gain", "--fault", "stuck"),
            ("--bench-gain", "--fault", "irq-readback"), ("--bench-gain",),
        }
        failed = {("--bench-gain", "--fault", "irq-readback"), ("--bench-gain",)}
        for mode in ("check-native-player", d.NATIVE_INSTALL):
            with self.subTest(mode=mode):
                barrier = Barrier(len(expected), timeout=5)
                invoked = []
                verified = []

                def run(*args, **kwargs):
                    self.assertEqual(args[3].read_bytes(), b"bench gain ELF")
                    self.assertEqual(args[4:6], ("--profile", d.HARDWARE_PROFILE))
                    if args[2].name == "live_output_profile_verify.py":
                        self.assertEqual(args[6:], ("--bench-gain",))
                        verified.append(args[3])
                    if args[2].name == "live_engine_irq_verify.py":
                        self.assertEqual(verified, [args[3]])
                        invoked.append(args[6:])
                        barrier.wait()
                        if mode == d.NATIVE_INSTALL and args[6:] in failed:
                            raise RuntimeError("simulated replay failure")

                self.run.side_effect = run
                usb = ["--location-id", "16", "--registry-id", "30"] if mode == d.NATIVE_INSTALL else []
                with (patch("sys.argv", self.argv(mode) + pins + usb),
                      patch.object(d, "deploy") as deploy,
                      patch("sys.stderr", new_callable=io.StringIO) as stderr):
                    if mode == d.NATIVE_INSTALL:
                        with self.assertRaises(SystemExit) as error:
                            d.main()
                        self.assertEqual(error.exception.code, 1)
                        for options in failed:
                            self.assertIn(" ".join(options) + " failed", stderr.getvalue())
                    else:
                        d.main()
                    deploy.assert_not_called()
                self.assertCountEqual(invoked, expected)
        self.bench.connect.assert_not_called()

    def test_bench_gain_cli_requires_native_output_irq(self):
        for mode, flags in (("check-native-player", []), ("check-monitor", ["--output-irq"])):
            with (self.subTest(mode=mode), patch("sys.argv", self.argv(mode) + flags + ["--bench-gain"]),
                  patch("sys.stderr", new_callable=io.StringIO) as stderr,
                  patch.object(d, "chain_preflight") as preflight):
                with self.assertRaises(SystemExit) as error:
                    d.main()
                self.assertEqual(error.exception.code, 2)
                self.assertIn("--bench-gain requires --output-irq", stderr.getvalue())
                preflight.assert_not_called()

    def test_chain_preserves_legacy_receipt_and_checks_hardware_profile_on_restore(self):
        self.set_destination(self.native, b"legacy ELF")
        *_, legacy = d.chain_preflight(self.args, "check-native-player")
        legacy_folder = self.save_transition("slots-legacy", self.previous_primary,
                                             self.native, legacy, legacy=True)
        bench_hardware = self.hardware + b"bench"
        self.set_destination(bench_hardware, b"bench ELF")
        self.args.output_irq = True
        self.args.bench_gain = True
        self.args.source_chain_sha256 = d.rollback_seal(
            self.bench, legacy_folder.resolve(), sha256(self.previous_primary).hexdigest(),
            self.args.primary_sha256, legacy["source_seal"],
            (legacy_folder / "deployment.json").read_bytes())
        self.replay_native.return_value = {**legacy["destination_boot"], "profile": d.HARDWARE_PROFILE}
        *_, bench = d.chain_preflight(self.args, "check-native-player")
        self.assertNotIn("profile", bench["source_boot"])
        self.assertEqual(d.receipt_profile(bench["source_boot"]), d.PLAYER_PROFILE)
        bench_folder = self.save_transition("slots-bench", self.native, bench_hardware, bench)

        self.set_destination(self.hardware, b"IRQ ELF")
        self.args.bench_gain = False
        self.args.source_chain_sha256 = d.rollback_seal(
            self.bench, bench_folder.resolve(), sha256(self.native).hexdigest(),
            self.args.primary_sha256, bench["source_seal"],
            (bench_folder / "deployment.json").read_bytes())
        self.replay_native.return_value = {**bench["destination_boot"], "output_route": d.CODEC_IRQ_OUTPUT}
        *_, hardware = d.chain_preflight(self.args, "check-native-player")
        self.assertEqual(hardware["source_boot"], bench["destination_boot"])
        self.assertEqual(hardware["source_boot"].get("output_route", d.DIGITAL_OUTPUT), d.DIGITAL_OUTPUT)
        folder = self.save_transition("slots-hardware", bench_hardware, self.hardware, hardware)

        self.set_destination(self.baseline, self.baseline_elf)
        self.args.output_irq = False
        self.args.source_chain_sha256 = None
        *_, restore = d.chain_preflight(self.args, "check-restore-native-player")
        self.assertEqual(d.receipt_profile(restore["source_boot"]), d.HARDWARE_PROFILE)
        self.assertEqual(restore["source_boot"]["output_route"], d.CODEC_IRQ_OUTPUT)
        self.assertEqual(restore["destination_boot"]["kind"], "baseline")

        pins = ["--primary-sha256", self.args.primary_sha256,
                "--rollback-readbacks", str(self.root), "--location-id", "16", "--registry-id", "30"]
        with (patch("sys.argv", self.argv(d.NATIVE_RESTORE) + pins),
              patch.object(d, "deploy") as deploy):
            d.main()
        self.assertEqual(deploy.call_args.kwargs["previous_profile"], d.HARDWARE_PROFILE)

        path = folder / "deployment.json"
        original = path.read_text()
        for profile in (None, d.PLAYER_PROFILE, "menu184-native"):
            with self.subTest(profile=profile):
                receipt = d.json.loads(original)
                if profile is None:
                    del receipt["boot"]["profile"]
                else:
                    receipt["boot"]["profile"] = profile
                path.write_text(d.json.dumps(receipt))
                with self.assertRaisesRegex(ValueError, "profile"):
                    d.chain_preflight(self.args, "check-restore-native-player")
        self.bench.connect.assert_not_called()

    def test_engine_cli_rejects_missing_seal_and_replay_failure_before_deploy(self):
        self.set_destination(self.native, b"engine ELF")
        seal = d.rollback_seal(self.bench, self.root.resolve(), d.BASELINE_SHA,
                               self.args.primary_sha256)
        pins = ["--engine", "--primary-sha256", self.args.primary_sha256,
                "--rollback-readbacks", str(self.root)]
        ids = ["--location-id", "0x10", "--registry-id", "30"]
        with (patch.object(d, "deploy") as deploy, patch.object(d, "current") as current,
              patch.object(d, "replay_engine", side_effect=ValueError("engine playback failed")) as replay):
            for mode, extra, code, error in (
                ("check-native-player", [], 2, "--engine requires"),
                ("check-monitor", ["--source-chain-sha256", seal], 2, "--engine requires"),
                ("check-native-player", ["--source-chain-sha256", "0" * 64], 1,
                 "Source chain SHA-256 differs"),
                (d.NATIVE_INSTALL, ["--source-chain-sha256", seal] + ids, 1, "engine playback failed"),
            ):
                with (patch("sys.argv", self.argv(mode) + pins + extra),
                      patch("sys.stderr", io.StringIO()) as stderr,
                      self.assertRaises(SystemExit) as raised):
                    d.main()
                self.assertEqual(raised.exception.code, code)
                self.assertIn(error, stderr.getvalue())
            replay.assert_called_once()
            deploy.assert_not_called()
            current.assert_not_called()
            self.bench.connect.assert_not_called()

    def test_offline_and_live_cli_are_distinct(self):
        self.set_destination(self.native, b"native ELF")
        pins = ["--primary-sha256", self.args.primary_sha256,
                "--rollback-readbacks", str(self.root)]
        ids = ["--location-id", "0x10", "--registry-id", "30"]
        with (patch.object(d, "deploy") as deploy, patch.object(d, "current") as current,
              patch.object(d.fcntl, "flock") as lock):
            with patch("sys.argv", self.argv("check-native-player") + pins):
                d.main()
            deploy.assert_not_called()
            current.assert_not_called()
            lock.assert_not_called()
            for incorrect in (self.argv(d.NATIVE_INSTALL) + pins,
                              self.argv(d.NATIVE_INSTALL) + ids,
                              self.argv("check-native-player") + pins + ids):
                with (patch("sys.argv", incorrect), patch("sys.stderr", io.StringIO()),
                      self.assertRaises(SystemExit) as error):
                    d.main()
                self.assertEqual(error.exception.code, 2)
            with patch("sys.argv", self.argv(d.NATIVE_INSTALL) + pins + ids):
                d.main()
            lock.assert_called_once()
            self.assertEqual(deploy.call_args.kwargs["expected_live"], ("live", 16, 30))
            self.assertEqual(deploy.call_args.kwargs["expected_primary"], self.args.primary_sha256)
            self.assertEqual(deploy.call_args.kwargs["chain"]["parent"], self.root.resolve())

    def test_live_native_startup_uses_the_profile_from_the_receipt(self):
        device = ("live", 16, 30)
        sim = Path("sim")
        proof = dict(kind="native", checksum=d.PLAYER_HOME[0], status=[0] * 14)
        native = SimpleNamespace(stdout=d.json.dumps(dict(status=[0] * 14,
                                                          output_route=d.DIGITAL_OUTPUT)))
        with (patch.object(d, "require_device"),
              patch.object(d, "check_startup", return_value={"flags": 2}),
              patch.object(d, "run") as run):
            run.side_effect = [
                SimpleNamespace(stdout=d.json.dumps(d.SIZE_PROOFS[d.PLAYER_PROFILE])),
                native,
            ]
            legacy = d.check_chain_startup(device, sim, proof)
            self.assertEqual(legacy["rx152"], d.SIZE_PROOFS[d.PLAYER_PROFILE])
            self.assertEqual(legacy["native_output_route"], d.DIGITAL_OUTPUT)
            proof["profile"] = d.HARDWARE_PROFILE
            proof["output_route"] = d.CODEC_IRQ_OUTPUT
            irq_native = SimpleNamespace(stdout=d.json.dumps(
                dict(status=[0] * 14, output_route=d.CODEC_IRQ_OUTPUT)))
            run.side_effect = [
                SimpleNamespace(stdout=d.json.dumps(d.SIZE_PROOFS[d.HARDWARE_PROFILE])),
                irq_native,
            ]
            hardware = d.check_chain_startup(device, sim, proof)
            self.assertEqual(hardware[d.HARDWARE_PROFILE], d.SIZE_PROOFS[d.HARDWARE_PROFILE])
            self.assertEqual(hardware["native_output_route"], d.CODEC_IRQ_OUTPUT)
            self.assertEqual(run.call_args.args[-1], str(d.CODEC_IRQ_OUTPUT))
            run.side_effect = [
                SimpleNamespace(stdout=d.json.dumps(d.SIZE_PROOFS[d.HARDWARE_PROFILE])),
                native,
            ]
            with self.assertRaisesRegex(RuntimeError, "route 1, expected 2"):
                d.check_chain_startup(device, sim, proof)
            run.reset_mock()
            run.side_effect = [
                SimpleNamespace(stdout=d.json.dumps(d.SIZE_PROOFS[d.PLAYER_PROFILE])),
            ]
            with self.assertRaisesRegex(RuntimeError, "menu192-native startup proof failed"):
                d.check_chain_startup(device, sim, proof)
            run.assert_called_once()

    def test_live_probe_queries_route_and_status_without_selecting_output(self):
        header = bytes(4)
        idle = header + d.struct.pack("<4s14I", b"NTV1", *([0] * 14))
        digital = header + b"NTC1\x01\x00" + bytes(54)
        codec_irq = header + b"NTC1\x02\x00" + bytes(54)
        with (patch("phase5_verify.HidTransport"),
              patch("phase5_verify.Live") as live):
            exchange = live.return_value.exchange
            exchange.side_effect = [idle, digital, idle, codec_irq, idle, codec_irq]
            self.assertEqual(d.native_status(), dict(status=[0] * 14,
                                                     output_route=d.DIGITAL_OUTPUT))
            self.assertEqual(d.native_status(expected_output_route=d.CODEC_IRQ_OUTPUT),
                             dict(status=[0] * 14, output_route=d.CODEC_IRQ_OUTPUT))
            with self.assertRaisesRegex(ValueError, "expected 1"):
                d.native_status()
            self.assertEqual([call.args for call in exchange.call_args_list],
                             [(0x14, b"", 64), (0x15, b"\xff", 10)] * 3)

    def test_native_receipts_allow_codec_irq_on_the_hardware_profile(self):
        proof = dict(kind="native", checksum=d.PLAYER_HOME[0], status=[0] * 14,
                     profile=d.HARDWARE_PROFILE)
        self.assertEqual(d.receipt_profile(proof), d.HARDWARE_PROFILE)
        proof["output_route"] = d.DIGITAL_OUTPUT
        self.assertEqual(d.receipt_profile(proof), d.HARDWARE_PROFILE)
        proof["output_route"] = d.CODEC_IRQ_OUTPUT
        self.assertEqual(d.receipt_profile(proof), d.HARDWARE_PROFILE)
        with self.assertRaisesRegex(ValueError, "output route"):
            d.receipt_profile(dict(proof, profile=d.PLAYER_PROFILE))
        for route in (0, 3, True, None, "1"):
            with self.subTest(route=route), self.assertRaisesRegex(ValueError, "output route"):
                d.receipt_profile(dict(proof, output_route=route))

    def test_native_status_preserves_idle_and_cleanup_lockouts(self):
        def status(phase, cleanup=0):
            return d.struct.pack("<4s14I", b"NTV1", phase, *([0] * 8), cleanup, *([0] * 4))

        self.assertEqual(d.decode_native_status(status(0)), [0] * 14)
        for phase in (4, 5):
            self.assertEqual(d.decode_native_status(status(phase), allow_finished=True)[0], phase)
            with self.assertRaises(ValueError):
                d.decode_native_status(status(phase))
            with self.assertRaises(ValueError):
                d.decode_native_status(status(phase, 1), allow_finished=True)
        for phase in (1, 2, 3, 6, 7):
            with self.subTest(phase=phase), self.assertRaises(ValueError):
                d.decode_native_status(status(phase), allow_finished=True)
    def test_output_route_requires_expected_selection_and_clean_reply(self):
        digital = b"NTC1\x01\x00" + bytes(54)
        codec_irq = b"NTC1\x02\x00" + bytes(54)
        self.assertEqual(d.verify_output_route(digital), d.DIGITAL_OUTPUT)
        self.assertEqual(d.verify_output_route(codec_irq, expected=d.CODEC_IRQ_OUTPUT),
                         d.CODEC_IRQ_OUTPUT)
        with self.assertRaisesRegex(ValueError, "expected 1"):
            d.verify_output_route(codec_irq)
        with self.assertRaisesRegex(ValueError, "expected 2"):
            d.verify_output_route(digital, expected=d.CODEC_IRQ_OUTPUT)
        for payload in (b"NTC1\x00\x00" + bytes(54), b"NTC1\x01\x01" + bytes(54),
                        b"CAL1\x01\x00" + bytes(54), digital[:-1], digital[:-1] + b"\x01"):
            with self.assertRaises(ValueError):
                d.verify_output_route(payload)


class Deployment(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        slot_bytes = 0xB00000
        sectors = slot_bytes // 512

        def read_range(rk, lba, count, out, total):
            if lba < 0 or count < 1 or lba + count > total:
                raise ValueError("range outside flash")
            with out.open("wb") as stream:
                for offset in range(0, count, 16):
                    stream.write(rk.read(lba + offset, min(16, count - offset)))

        def image(path, digest):
            data = path.read_bytes()
            if len(data) != slot_bytes or data[504:512] != b"RKnanoFW":
                raise ValueError("invalid slot")
            if sha256(data).hexdigest() != digest:
                raise ValueError("unexpected slot digest")
            return data

        def verify_slot(rk, total, directory, stage, lba, expected):
            out = directory / f"{stage}-{lba}.bin"
            read_range(rk, lba, sectors, out, total)
            return image(out, sha256(expected).hexdigest())

        cls.b = SimpleNamespace(
            PRIMARY=0, SECONDARY=26624, SLOT_SECTORS=sectors, HEADER_SECTORS=16, SECTOR=512,
            image=image, verify_slot=verify_slot, connect=None, STOCK_SHA=None,
            loader=SimpleNamespace(read_range=read_range, MAX_PER_CMD=16),
        )
        cls.stock = b'\0' * 504 + b'RKnanoFW' + bytes(slot_bytes - 512)
        cls.old = cls.stock[:8192] + b'o' + cls.stock[8193:]
        cls.new = cls.stock[:8192] + b'n' + cls.stock[8193:]
        cls.allowed = {sha256(cls.old).hexdigest()}

    def setUp(self):
        self.flash = Flash(self.stock, self.old)

    def swap(self, new):
        with tempfile.TemporaryDirectory() as tmp, redirect_stdout(io.StringIO()):
            d.swap(self.b, self.flash, 983040, Path(tmp), self.stock, new, self.allowed)

    def test_only_changed_primary_chunks_and_header_last(self):
        self.swap(self.new)
        self.assertEqual(self.flash.writes, [0, 16, 0])
        self.assertEqual(self.flash.old, self.new)

    def test_identical_no_write(self):
        self.swap(self.old)
        self.assertFalse(self.flash.writes)

    def test_refuse_unknown_slots(self):
        for side in ("stock", "old"):
            self.flash = Flash(self.stock, self.old)
            setattr(self.flash, side, self.new)
            with self.assertRaises(ValueError):
                self.swap(self.new)
            self.assertFalse(self.flash.writes)

    def test_diagnostic_write_rechecks_loader_after_slot_reads(self):
        loader = ("loader", 16, 30)
        with (tempfile.TemporaryDirectory() as tmp, redirect_stdout(io.StringIO()),
              patch.object(d, "current", return_value=("loader", 16, 31)),
              self.assertRaisesRegex(ValueError, "Expected one stable device")):
            folder = Path(tmp)
            d.swap(self.b, self.flash, 983040, folder, self.stock, self.new, self.allowed, device=loader)
        self.assertFalse(self.flash.writes)

    def test_disconnected_stops_without_retry(self):
        self.flash.disconnect = True
        with self.assertRaises(OSError):
            self.swap(self.new)
        self.assertEqual(self.flash.writes, [0])

    def test_recovery_uses_loader_without_live_start_or_experiment(self):
        loader, live = ("loader", 1, 2), ("live", 1, 3)
        bench = MagicMock()
        bench.connect.return_value = (MagicMock(), 983040)
        usb = ModuleType("usb")
        usb.util = ModuleType("usb.util")
        usb.util.dispose_resources = MagicMock()
        for mode, allowed in (("restore", {d.PROBE, d.GOLD}), ("recover", {d.GOLD, "previous"})):
            with (self.subTest(mode=mode), tempfile.TemporaryDirectory() as tmp,
                  redirect_stdout(io.StringIO()),
                  patch.dict(d.sys.modules, {"usb": usb, "usb.util": usb.util}),
                  patch.object(d, "OUT", Path(tmp)), patch.object(d, "current", return_value=loader),
                  patch.object(d, "require_device"), patch.object(d, "health") as health,
                  patch.object(d, "transition", return_value=live),
                  patch.object(d, "swap") as swap, patch.object(d, "reset"),
                  patch.object(d, "run") as run,
                  patch.object(d, "check_startup", return_value={}) as startup):
                (d.OUT / "verified-primary").write_text("previous")
                d.deploy(bench, mode, self.stock, self.new)
                self.assertEqual(swap.call_args.args[-1], allowed)
                health.assert_not_called()
                run.assert_not_called()
                startup.assert_called_once_with()

    @patch("deploy.run")
    def test_large_image_requires_all_three_proofs(self, run):
        proof = dict(checksum=0x8db6112e, code=0x2d144975, ram=0x1d843dc5)
        run.return_value.stdout = d.json.dumps(proof)
        self.assertEqual(d.check_profile_size(d.SIM, d.DMA_PROFILE), proof)
        for key in proof:
            run.return_value.stdout = d.json.dumps({**proof, key: 0})
            with self.assertRaises(RuntimeError):
                d.check_profile_size(d.SIM, d.DMA_PROFILE)

    def test_player_install_requires_explicit_lockout_and_settles_after_disposal(self):
        for profile in ("menu96-flac", d.PLAYER_PROFILE):
            with self.subTest(profile=profile):
                self.check_player_lockout(profile)

    def check_player_lockout(self, profile):
        live, loader, booted = ("live", 1, 2), ("loader", 1, 3), ("live", 1, 4)
        bench = MagicMock()
        bench.connect.return_value = (MagicMock(), 983040)
        usb = ModuleType("usb")
        usb.util = ModuleType("usb.util")
        events = MagicMock()
        usb.util.dispose_resources = events.dispose
        primary = sha256(self.old).hexdigest()
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp)
            out = target / "deploy"
            out.mkdir()
            (out / "verified-primary").write_text(primary)
            sim = target / "release/echolab-sim"
            sim.parent.mkdir()
            sim.touch()
            sim.chmod(0o700)
            with (redirect_stdout(io.StringIO()),
                  patch.dict(d.sys.modules, {"usb": usb, "usb.util": usb.util}),
                  patch.object(d, "TARGET", target), patch.object(d, "OUT", out),
                  patch.object(d, "current", return_value=live),
                  patch.object(d, "require_device"),
                  patch.object(d, "health", return_value=dict(dac_id=[67, 19, 16], flags=0)),
                  patch.object(d, "transition", side_effect=[loader, booted]),
                  patch.object(d, "swap") as swap, patch.object(d, "reset", events.reset),
                  patch.object(d.time, "sleep", events.sleep), patch.object(d, "run", events.run),
                  patch.object(d, "check_startup", return_value={}) as startup,
                  patch.object(d, "check_profile_size") as proof):
                proof.side_effect = lambda sim, profile: d.SIZE_PROOFS[profile]
                pins = dict(expected_live=live, expected_primary=primary, previous_profile=profile)
                with self.assertRaisesRegex(RuntimeError, "Unexpected preinstall Live status"):
                    d.deploy(bench, d.PLAYER_INSTALL, self.stock, self.new, **pins)
                self.assertEqual(events.mock_calls, [])
                bench.connect.assert_not_called()
                d.deploy(bench, d.PLAYER_INSTALL, self.stock, self.new, **pins, expect_audio_lockout=True)
                self.assertEqual([call.args for call in proof.call_args_list],
                                 [(sim, profile), (sim, d.PLAYER_PROFILE)])
                startup.assert_called_once_with(menu_screen=True, sim=sim, checksums=d.PLAYER_HOME)
                self.assertEqual(swap.call_args.args[-1], {primary})
                self.assertEqual([call[0] for call in events.mock_calls],
                                 ["run", "sleep", "dispose", "sleep", "reset", "sleep"])
                self.assertEqual([call.args for call in events.sleep.call_args_list], [(3,), (1,), (4,)])

    def test_diagnostic_installs_rejected_before_usb(self):
        for mode in ("check", "install", "check-64", "check-dma64", "install-64",
                     d.DMA_INSTALL, d.PLAYER_RESTORE, "install-gain", "install-tone"):
            with self.subTest(mode=mode), patch("sys.argv", ["deploy", mode]), \
                    patch("sys.stderr", io.StringIO()), self.assertRaises(SystemExit) as error:
                d.main()
            self.assertEqual(error.exception.code, 2)

    def test_diagnostic_round_trip_and_pinned_source_rejection(self):
        live = ("live", 16, 30)
        loader = ("loader", 16, 31)
        booted = ("live", 16, 32)
        flash = self.flash
        bench = SimpleNamespace(**vars(self.b))
        flash.io = SimpleNamespace(dev=object())
        bench.connect = MagicMock(return_value=(flash, 983040))
        usb = ModuleType("usb")
        usb.util = ModuleType("usb.util")
        usb.util.dispose_resources = MagicMock()
        player = dict(dac_id=[67, 19, 16], flags=2, checksum=d.PLAYER_HOME[0])
        monitor = dict(dac_id=None, flags=0, checksum=d.DMA_HOME)
        dma = dict(gate7=0x2000, gate8=4, reset0=0, reset1=0,
                   iser=0, ispr=0, iabr=0, iser1=0, ispr1=0, iabr1=0)
        for mode, source, dest, source_info, dest_info, profile in (
            (d.DMA_INSTALL, self.old, self.new, player, monitor, d.PLAYER_PROFILE),
            (d.PLAYER_RESTORE, self.new, self.old, monitor, player, d.DMA_PROFILE),
        ):
            primary = sha256(source).hexdigest()
            seen = live

            def transition(previous, allowed):
                nonlocal seen
                self.assertEqual(previous, seen)
                seen = loader if seen == live else booted
                self.assertIn(seen[0], allowed)
                return seen

            def run(*args, **kwargs):
                if args[1] == "--live-loader":
                    return None
                if args[1] == "--live-size":
                    proof = (d.SIZE_PROOFS[d.PLAYER_PROFILE] if health() is player else
                             dict(d.SIZE_PROOFS[d.DMA_PROFILE], ram=0))
                    return SimpleNamespace(stdout=d.json.dumps(proof))
                if args[1] == "--live-dma":
                    return SimpleNamespace(stdout=d.json.dumps(dma))
                self.assertEqual(args[-2:], ("--device", "usb-loader-reset"))
                self.assertEqual(seen, booted)
                return SimpleNamespace(stdout='{"validation":"clock_profile"}')

            def health(sim=None):
                return source_info if seen == live else dest_info

            with tempfile.TemporaryDirectory() as tmp:
                target = Path(tmp)
                out = target / "deploy"
                out.mkdir()
                (out / "verified-primary").write_text(primary)
                sim = target / "release/echolab-sim"
                sim.parent.mkdir()
                sim.touch()
                sim.chmod(0o700)
                pins = dict(expected_primary=primary, previous_profile=profile)
                with (self.subTest(mode=mode), redirect_stdout(io.StringIO()),
                      patch.dict(d.sys.modules, {"usb": usb, "usb.util": usb.util}),
                      patch.object(d, "TARGET", target), patch.object(d, "OUT", out),
                      patch.object(d, "current", side_effect=lambda: seen),
                      patch.object(d, "transition", side_effect=transition),
                      patch.object(d, "require_cal_transport") as cal_transport,
                      patch.object(d, "run", side_effect=run) as commands,
                      patch.object(d, "health", return_value=dest_info),
                      patch.object(d.time, "sleep"), patch.object(d, "reset")):
                    if mode == d.DMA_INSTALL:
                        cal_transport.side_effect = RuntimeError("missing CAL dependency")
                        with self.assertRaisesRegex(RuntimeError, "missing CAL dependency"):
                            d.deploy(bench, mode, self.stock, dest, expected_live=live, **pins)
                        d.current.assert_not_called()
                        cal_transport.side_effect = None
                    with self.assertRaisesRegex(ValueError, "Expected Live device"):
                        d.deploy(bench, mode, self.stock, dest, expected_live=booted, **pins)
                    with self.assertRaises(RuntimeError):
                        d.deploy(bench, mode, self.stock, dest, expected_live=live, **pins)
                    commands.assert_not_called()
                    with patch.object(d, "health", side_effect=lambda sim: dict(health(sim))):
                        d.deploy(bench, mode, self.stock, dest, expected_live=live, **pins)
                self.assertEqual(flash.old, dest)
                self.assertEqual((out / "verified-primary").read_text().strip(), sha256(dest).hexdigest())
                folder, = out.glob("slots-*")
                self.assertEqual((folder / "before-0.bin").read_bytes(), source)
                self.assertEqual((folder / "after-26624.bin").read_bytes(), self.stock)
                info = d.json.loads((folder / "health.json").read_text())
                if mode == d.DMA_INSTALL:
                    self.assertEqual(info["handoff"], dma)
                    self.assertEqual(info["cal"]["validation"], "clock_profile")
                else:
                    self.assertEqual(info["rx152"], d.SIZE_PROOFS[d.PLAYER_PROFILE])

    def test_monitor_transition_publishes_receipt_only_after_verified_slots(self):
        live = ("live", 16, 30)
        loader = ("loader", 16, 31)
        booted = ("live", 16, 32)
        source = sha256(self.old).hexdigest()
        destination = sha256(self.new).hexdigest()
        usb = ModuleType("usb")
        usb.util = ModuleType("usb.util")
        usb.util.dispose_resources = MagicMock()
        self.flash.io = SimpleNamespace(dev=object())
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp)
            out = target / "deploy"
            out.mkdir()
            record = out / "verified-primary"
            record.write_text(source)
            sim = target / "release/echolab-sim"
            sim.parent.mkdir()
            sim.touch()
            sim.chmod(0o700)
            base = dict(kind="monitor", checksum=d.DMA_HOME)
            updated = dict(kind="monitor", checksum=0x12345678)
            parent = out / "prior"
            chain = dict(parent=parent, rollback=parent, baseline=b"baseline", source_seal="a" * 64,
                         source_boot=base, destination_boot=updated, artifacts={"elf": "b" * 64})
            with (redirect_stdout(io.StringIO()),
                  patch.dict(d.sys.modules, {"usb": usb, "usb.util": usb.util}),
                  patch.object(d, "TARGET", target), patch.object(d, "OUT", out),
                  patch.object(d, "current", return_value=live),
                  patch.object(d, "transition", side_effect=[loader, loader, booted]),
                  patch.object(d, "require_device"),
                  patch.object(d, "require_cal_transport"),
                  patch.object(self.b, "STOCK_SHA", sha256(self.stock).hexdigest()),
                  patch.object(d, "verify_rollback_chain", return_value=(base, "a" * 64)),
                  patch.object(d, "check_chain_startup", return_value={}) as startup,
                  patch.object(d, "capture_cal", return_value={"validation": "eligible"}),
                  patch.object(d, "run"), patch.object(d, "reset"), patch.object(d.time, "sleep"),
                  patch.object(self.b, "connect", return_value=(self.flash, 983040))):
                def install():
                    d.deploy(self.b, d.MONITOR_INSTALL, self.stock, self.new,
                             expected_live=live, expected_primary=source,
                             previous_profile=d.DMA_PROFILE, chain=chain)

                self.flash.disconnect = True
                with self.assertRaises(OSError):
                    install()
                self.assertEqual(record.read_text(), source)
                self.assertFalse(list(out.glob("slots-*/deployment.json")))
                self.flash.disconnect = False
                self.flash.writes.clear()
                self.flash.old[:] = self.old
                install()
            receipt, = out.glob("slots-*/deployment.json")
            self.assertEqual(d.json.loads(receipt.read_text()),
                             dict(parent=str(parent), source=source, destination=destination,
                                  boot=updated, parent_chain="a" * 64,
                                  artifacts={"elf": "b" * 64}))
            self.assertEqual(record.read_text().strip(), destination)
            self.assertEqual((receipt.parent / "before-0.bin").read_bytes(), self.old)
            self.assertEqual((receipt.parent / "after-0.bin").read_bytes(), self.new)
            self.assertEqual((receipt.parent / "after-26624.bin").read_bytes(), self.stock)
            for path in (receipt, *receipt.parent.glob("*.bin")):
                self.assertEqual(path.stat().st_mode & 0o222, 0)
            self.assertEqual(startup.call_args.args, (booted, sim, updated))

    def test_menu_and_rx_proof_are_not_interchangeable(self):
        for dedicated, checksum in ((True, 0x584C2F94), (True, 0x45936E29), (True, 0x8E651DA6),
                                    (True, 0xC491B213), (False, 0x29C66F8A)):
            info = dict(dac_id=[67, 19, 16], checksum=checksum, flags=2 if dedicated else 0)
            with self.subTest(dedicated=dedicated, checksum=hex(checksum)), \
                    patch.object(d, "health", return_value=info):
                self.assertEqual(d.check_startup(menu_screen=dedicated), info)
                with self.assertRaises(RuntimeError):
                    d.check_startup(menu_screen=not dedicated)
                info["flags"] ^= 2
                with self.assertRaises(RuntimeError):
                    d.check_startup(menu_screen=dedicated)
                info["flags"] ^= 2
                info["dac_id"] = None
                with self.assertRaises(RuntimeError):
                    d.check_startup(menu_screen=dedicated)

    @patch("deploy.time.sleep")
    def test_transition(self, sleep):
        first = ("live", 1, 2)
        next_device = ("loader", 1, 3)
        with patch("deploy.current", side_effect=[first, None, next_device, next_device]):
            self.assertEqual(d.transition(first, {"loader"}), next_device)
        with patch("deploy.current", return_value=("loader", 2, 3)):
            with self.assertRaises(ValueError):
                d.transition(first, {"loader"})
        with self.assertRaises(TimeoutError):
            d.transition(first, {"loader"}, timeout=0)


class Handoff(unittest.TestCase):
    def test_monitor_rejects_changed_snapshot(self):
        health = dict(dac_id=None, flags=0, checksum=d.DMA_HOME)
        device = ("live", 16, 30)
        proof = dict(d.SIZE_PROOFS[d.DMA_PROFILE], ram=0)
        replies = [SimpleNamespace(stdout=d.json.dumps(data)) for data in (proof, {}, {"gate7": 8})]
        with (patch.object(d, "health", return_value=health), patch.object(d, "current", return_value=device),
              patch.object(d, "run", side_effect=replies),
              self.assertRaisesRegex(RuntimeError, "Handoff report changed between reads")):
            d.check_handoff(device, Path("sim"))

    def test_skipped_registers_are_not_activity(self):
        for gate7, gate8, reset0, reset1 in [(0x2000, 4, 0, 0), (0, 0, 16, 1)]:
            data = dict(gate7=gate7, gate8=gate8, reset0=reset0, reset1=reset1,
                        iser=0, ispr=0, iabr=0, iser1=0, ispr1=0, iabr1=0,
                        chen=0xffffffff, xfer=0xffffffff)
            self.assertEqual(d.handoff_findings(data),
                             ["DMAC1 gated or reset", "I2S1 gated or reset"])

    def test_channel_and_irq_evidence(self):
        from collections import defaultdict
        data = defaultdict(int, iser=1, ispr1=2, dmacr=16, intcr=32)
        self.assertEqual(d.handoff_findings(data), [])
        data.update(iser=64, ispr1=1, mask_err=32, chen=4, dmacr=256)
        self.assertEqual(d.handoff_findings(data),
                         ["DMAC1 IRQ iser", "I2S1 IRQ ispr", "DMAC1 chen=0x4",
                          "DMAC1 mask_err=0x20", "I2S1 dmacr=0x100"])

    def test_probe_never_accepts_scratch_proof_from_another_profile(self):
        with patch("deploy.run") as run:
            run.return_value.stdout = d.json.dumps(dict(checksum=0x8DB6112E, code=0x2D144975, ram=0))
            d.check_profile_size(d.SIM, d.DMA_PROFILE, monitor=True)
            with self.assertRaises(RuntimeError):
                d.check_profile_size(d.SIM, d.DMA_PROFILE)


if __name__ == "__main__":
    unittest.main()
