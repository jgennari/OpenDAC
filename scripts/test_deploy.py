"""Offline tests using the local bench transport against memory only."""
from contextlib import redirect_stdout
from hashlib import sha256
import io
from pathlib import Path
import tempfile
from types import ModuleType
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
        for profile in ("menu", "menu64"):
            for vendor, product in (("OpenDAC", "OpenDAC Live"), ("EchoLab", "EchoLab Live")):
                candidate = descriptor(vendor) + descriptor(product)
                d.verify_candidate(candidate, Path("menu.elf"), profile)
        self.assertEqual(run.call_count, 4)
        for candidate in (descriptor("OpenDAC") + descriptor("EchoLab Live"),
                          descriptor("EchoLab") + descriptor("OpenDAC Live"),
                          descriptor("OpenDAC Live")):
            with self.assertRaisesRegex(ValueError, "missing Live USB identity"):
                d.verify_candidate(candidate, Path("menu.elf"), "menu64")
        self.assertEqual(run.call_count, 4)


class Deployment(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.b = d.bench()
        cls.stock = b'\0' * 504 + b'RKnanoFW' + bytes(cls.b.SLOT_BYTES - 512)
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

    def test_disconnected_stops_without_retry(self):
        self.flash.disconnect = True
        with self.assertRaises(OSError):
            self.swap(self.new)
        self.assertEqual(self.flash.writes, [0])

    def test_menu_install_only_boots_and_checks_health(self):
        mode = "install"
        live, loader = ("live", 1, 2), ("loader", 1, 3)
        bench = MagicMock()
        bench.connect.return_value = (MagicMock(), 983040)
        usb = ModuleType("usb")
        usb.util = ModuleType("usb.util")
        usb.util.dispose_resources = MagicMock()
        with (tempfile.TemporaryDirectory() as tmp, redirect_stdout(io.StringIO()),
              patch.dict(d.sys.modules, {"usb": usb, "usb.util": usb.util}),
              patch.object(d, "OUT", Path(tmp)), patch.object(d, "current", return_value=live),
              patch.object(d, "require_device"), patch.object(d, "health", return_value={}),
              patch.object(d, "transition", side_effect=[loader, live]),
              patch.object(d, "swap"), patch.object(d, "reset"),
              patch.object(d, "run") as run,
              patch.object(d, "check_startup", return_value={}) as startup,
              patch.object(d, "check_size", return_value={}) as size,
              patch.object(d, "exercise_sustain") as exercise):
            d.deploy(bench, mode, self.stock, self.new)
            run.assert_called_once_with(d.SIM, "--live-loader", timeout=10)
            startup.assert_called_once_with(menu_screen=True)
            size.assert_called_once()
            exercise.assert_not_called()

    @patch("deploy.run")
    def test_large_image_requires_all_three_proofs(self, run):
        proof = dict(checksum=0x8db6112e, code=0x2d144975, ram=0x1d843dc5)
        run.return_value.stdout = d.json.dumps(proof)
        self.assertEqual(d.check_size(), proof)
        for key in proof:
            run.return_value.stdout = d.json.dumps({**proof, key: 0})
            with self.assertRaises(RuntimeError):
                d.check_size()

    def test_diagnostic_installs_rejected_before_usb(self):
        for mode in ("install-64", "install-dma64", "install-gain", "install-tone"):
            with self.subTest(mode=mode), patch("sys.argv", ["deploy", mode]), \
                    patch("sys.stderr", io.StringIO()), self.assertRaises(SystemExit) as error:
                d.main()
            self.assertEqual(error.exception.code, 2)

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
            d.check_size(scratch=False)
            with self.assertRaises(RuntimeError):
                d.check_size()


if __name__ == "__main__":
    unittest.main()
