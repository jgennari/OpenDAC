"""Synthetic slot tests and integration checks against a linked player."""

from hashlib import sha256
from io import BytesIO
import os
from pathlib import Path
import stat
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from elftools.elf.elffile import ELFFile

import nano


PLAYER_ELF = Path(os.environ.get(
    "PLAYER_MEMORY_TEST_ELF", nano.TARGET / "live-player-verify/thumbv7m-none-eabi/release/menu",
)).resolve()
PLAYER_AVAILABLE = "PLAYER_MEMORY_TEST_ELF" in os.environ or PLAYER_ELF.is_file()


def synthetic():
    words = [0x03004000] + [0x03050401] * 255
    for index in (7, 8, 9, 10, 13):
        words[index] = 0
    return struct.pack("<256I", *words) + b"\xfe\xe7"


class SlotTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rx = synthetic()
        cls.slot = nano.pack(cls.rx)

    def test_round_trip_and_layout(self):
        self.assertEqual(nano.unpack(self.slot), self.rx)
        self.assertEqual(len(self.slot), 11 * 1024 * 1024)
        self.assertEqual(self.slot[504:512], b"RKnanoFW")
        self.assertEqual(struct.unpack_from("<I", self.slot, 500), (0x4000,))
        self.assertEqual(self.slot[:512], self.slot[0x4000:0x4200])
        self.assertEqual(struct.unpack_from("<II", self.slot, 108), (512, 0x604))
        self.assertEqual(struct.unpack_from("<10I", self.slot, 512), (
            0x03050000, 1, 0x03050200, 0x03050000, 1026,
            0x03050604, 0x03050000, 0, 0x03004000, 0,
        ))
        self.assertEqual(self.slot[1024:2050], self.rx)
        for gap in (self.slot[552:1024], self.slot[2050:0x4000], self.slot[0x4200:]):
            self.assertEqual(gap, bytes(len(gap)))

    def test_loader_vectors_and_unused_descriptors(self):
        # The loader reads three entries regardless of the advertised count.
        self.assertEqual(self.slot[0x228:0x268], bytes(64))
        vtor, = struct.unpack_from("<I", self.slot, 0x218)
        self.assertEqual(vtor, nano.BASE)
        old = bytearray(self.slot)
        struct.pack_into("<I", old, 0x218, nano.SP)
        with self.assertRaisesRegex(ValueError, "noncanonical"):
            nano.unpack(old)

    def test_menu_identity(self):
        menu = nano.pack(self.rx, "menu")
        self.assertEqual(menu[48:60], b"EchoLab menu")
        self.assertEqual(nano.unpack(menu, "menu"), self.rx)
        with self.assertRaises(ValueError):
            nano.unpack(menu)
        with self.assertRaises(ValueError):
            nano.unpack(self.slot, "menu")
        with self.assertRaises(ValueError):
            nano.pack(self.rx, "invalid")

    def test_diagnostic_profiles_are_distinct(self):
        for profile in nano.PROFILES:
            slot = nano.pack(self.rx, profile)
            label = f"EchoLab {profile}".encode("ascii")
            self.assertEqual(slot[48:48 + len(label)], label)
            self.assertEqual(nano.unpack(slot, profile), self.rx)
            for other in nano.PROFILES:
                if profile != other:
                    with self.subTest(profile=profile, other=other):
                        with self.assertRaises(ValueError):
                            nano.unpack(slot, other)

    def test_max_rx(self):
        rx = self.rx.ljust(16384, b"\0")
        slot = nano.pack(rx)
        self.assertEqual(struct.unpack_from("<I", slot, 500), (0x8000,))
        self.assertEqual(nano.unpack(slot), rx)
        with self.assertRaises(ValueError):
            nano.pack(rx + b"\0")

    def test_live_menu_has_its_own_rx_limit(self):
        rx = self.rx.ljust(nano.MENU_LIMIT, b"\0")
        slot = nano.pack(rx, "menu")
        self.assertEqual(nano.unpack(slot, "menu"), rx)
        with self.assertRaises(ValueError):
            nano.pack(rx + b"\0\0", "menu")
        for profile in nano.PROFILES:
            if profile not in nano.MENU_LIMITS:
                with self.subTest(profile=profile), self.assertRaises(ValueError):
                    nano.pack(rx, profile)

    def test_menu64_round_trip_and_mirror_at_limit(self):
        rx = self.rx.ljust(65536, b"\xa5")
        slot = nano.pack(rx, "menu64")
        self.assertEqual(nano.unpack(slot, "menu64"), rx)
        self.assertEqual(nano.layout(slot, 1), (rx, 0x14000))
        self.assertEqual(slot[:0x200], slot[0x14000:0x14200])
        self.assertEqual(nano.MODULE.unpack_from(slot, 0x208), (
            0x03050200, 0x03050000, 65536, 0x03060200, 0x03050000, 0, 0x03004000, 0,
        ))
        damaged = bytearray(slot)
        damaged[0x141FF] ^= 1
        with self.assertRaisesRegex(ValueError, "mirror mismatch"):
            nano.unpack(damaged, "menu64")

    def test_menu64_bounds(self):
        rx = self.rx.ljust(nano.MENU_LIMIT + 2, b"\0")
        slot = nano.pack(rx, "menu64")
        self.assertEqual(nano.unpack(slot, "menu64"), rx)
        with self.assertRaisesRegex(ValueError, "invalid diagnostic size"):
            nano.unpack(slot, "menu")
        for size in (65535, 65538):
            with self.subTest(size=size), self.assertRaisesRegex(ValueError, "invalid diagnostic size"):
                nano.pack(rx.ljust(size, b"\0"), "menu64")

    def test_flac_profile_ceiling_and_legacy_rejection(self):
        rx = self.rx.ljust(nano.MENU96_FLAC_LIMIT, b"\0")
        slot = nano.pack(rx, "menu96-flac")
        self.assertEqual(nano.unpack(slot, "menu96-flac"), rx)
        self.assertEqual(nano.layout(slot, 1), (rx, 0x1c000))
        with self.assertRaisesRegex(ValueError, "invalid diagnostic size"):
            nano.pack(rx + b"\0\0", "menu96-flac")
        with self.assertRaisesRegex(ValueError, "invalid diagnostic size"):
            nano.unpack(slot, "menu64")

    def test_player_profile_ceiling_and_legacy_rejection(self):
        rx = self.rx.ljust(152 * 1024, b"\xa5")
        slot = nano.pack(rx, "menu152-player")
        self.assertEqual(nano.unpack(slot, "menu152-player"), rx)
        self.assertEqual(nano.layout(slot, 1), (rx, 0x28000))
        with self.assertRaisesRegex(ValueError, "invalid diagnostic size"):
            nano.pack(rx + b"\0\0", "menu152-player")
        with self.assertRaisesRegex(ValueError, "invalid diagnostic size"):
            nano.unpack(slot, "menu96-flac")

    def test_invalid_slot(self):
        for offset in (
            0x10, 0x1F8, 0x1F4, 0x4000, 0x6C, 0x70,
            0x200, 0x204, 0x208, 0x20C, 0x210, 0x214, 0x218, 0x21C, 0x220, 0x224,
            0x400, 0x404, 0x408, 0x41C, 0x900, -1,
        ):
            with self.subTest(offset=offset), self.assertRaises(ValueError):
                damaged = bytearray(self.slot)
                damaged[offset] ^= 1
                nano.unpack(damaged)
        for bad in (self.slot[:-1], self.slot + bytes(4)):
            with self.assertRaises(ValueError):
                nano.unpack(bad)

    def test_consistent_but_invalid_headers(self):
        for offset, value in ((0x10, 0), (0x70, 0xFFFFFFFF), (0x70, 39), (0xCC, 512)):
            with self.subTest(offset=offset), self.assertRaises(ValueError):
                damaged = bytearray(self.slot)
                struct.pack_into("<I", damaged, offset, value)
                damaged[0x4000:0x4200] = damaged[:512]
                nano.unpack(damaged)

    def test_bad_reset(self):
        for reset in (0x03050009, 0x03050400, 0x03050403, 0xFFFFFFFF):
            with self.subTest(reset=reset), self.assertRaises(ValueError):
                rx = bytearray(self.rx)
                struct.pack_into("<I", rx, 4, reset)
                nano.pack(rx)

    def test_reference_is_pinned(self):
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            nano.reference(self.slot)

    def test_output_boundary(self):
        with patch.object(nano.os, "open") as op:
            for path in (Path("other.candidate"), nano.TARGET / "hello.img",
                         nano.TARGET / "sub/file.candidate", nano.TARGET / "../out.candidate"):
                with self.subTest(path=path), self.assertRaises(ValueError):
                    nano.emit(path, self.rx)
            op.assert_not_called()

    def test_bounded_read_rejects_oversize_after_fstat(self):
        with TemporaryDirectory() as folder:
            path = Path(folder) / "input"
            path.write_bytes(b"abc")
            self.assertEqual(nano.read(path, 3), b"abc")
            with self.assertRaisesRegex(ValueError, "bounded regular file"):
                nano.read(path, 2)
            stale_stat = SimpleNamespace(st_mode=stat.S_IFREG, st_size=2)
            with patch.object(nano.os, "fstat", return_value=stale_stat):
                with self.assertRaisesRegex(ValueError, "bounded regular file"):
                    nano.read(path, 2)


class LoaderInputTests(unittest.TestCase):
    def test_bad_loader_or_slot_is_rejected_before_emulator_creation(self):
        import loader_check

        raw = b"synthetic loader"
        with patch.object(loader_check, "RAW_HASH", sha256(raw).hexdigest()), \
                patch.object(loader_check, "Uc") as emulator:
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                loader_check.replay(raw[:-1], bytes(nano.SLOT), b"", 0)
            with self.assertRaisesRegex(ValueError, "wrong slot size"):
                loader_check.replay(raw, b"", b"", 0)
            emulator.assert_not_called()


RAW = next((nano.TARGET / "ref").glob("NANO_*1.4.0*.img.raw"), None)


@unittest.skipUnless(RAW, "optional local NandBoot2 fixture missing")
class LoaderTests(unittest.TestCase):
    def test_real_loader(self):
        from loader_check import replay

        raw = nano.read(RAW, 18432)
        rx = synthetic()
        slot = nano.pack(rx)
        reset = nano.vectors(rx)
        self.assertEqual(replay(raw, slot, rx, reset), nano.BASE)
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            replay(raw[:-1], slot, rx, reset)
        old = bytearray(slot)
        struct.pack_into("<I", old, 0x218, nano.SP)
        with self.assertRaisesRegex(ValueError, "SP=0x00000000 LR=0x00000000"):
            replay(raw, bytes(old), rx, reset)
        for offset in (0x1F8, 0x4000 + 511):
            damaged = bytearray(slot)
            damaged[offset] ^= 1
            replay(raw, bytes(damaged), rx, reset, rejected=True)

    def test_real_loader_menu64(self):
        from loader_check import replay

        raw = nano.read(RAW, 18432)
        for size in (nano.MENU_LIMIT + 2, nano.MENU64_LIMIT):
            with self.subTest(size=size):
                rx = synthetic().ljust(size, b"\xa5")
                slot = nano.pack(rx, "menu64")
                self.assertEqual(replay(raw, slot, rx, nano.vectors(rx, "menu64")), nano.BASE)


@unittest.skipUnless(PLAYER_AVAILABLE, "requires a linked player ELF")
class PlayerImageTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.raw = PLAYER_ELF.read_bytes()
        cls.profile = os.environ.get("PLAYER_MEMORY_TEST_PROFILE", nano.PLAYER_PROFILE)
        elf = ELFFile(BytesIO(cls.raw))
        cls.ph = next(elf["e_phoff"] + i * elf["e_phentsize"]
                      for i, s in enumerate(elf.iter_segments()) if s["p_type"] == "PT_LOAD")

    def test_real_elf(self):
        rx = nano.elf_rx(self.raw, self.profile)
        offset, address, physical, size = struct.unpack_from("<4I", self.raw, self.ph + 4)
        self.assertEqual((address, physical), (0x03050000, 0x03050000))
        slot = nano.pack(rx, self.profile)
        self.assertEqual(nano.unpack(slot, self.profile), self.raw[offset:offset + size])
        self.assertEqual(nano.pack(nano.unpack(slot, self.profile), self.profile), slot)
        self.assertEqual(nano.verify(slot, self.raw, self.profile), rx)
        damaged = bytearray(slot)
        damaged[nano.CODE + size - 1] ^= 1
        with self.assertRaisesRegex(ValueError, "RX differs"):
            nano.verify(damaged, self.raw, self.profile)

    def test_player_elf_rejects_other_profiles(self):
        for profile in nano.PLAYER_RX_LIMITS.keys() - {self.profile}:
            with self.subTest(profile=profile), self.assertRaises(ValueError):
                nano.elf_rx(self.raw, profile)

    def test_invalid_elf(self):
        for offset in (16, 18, 24, self.ph, self.ph + 8, self.ph + 12,
                       self.ph + 16, self.ph + 20, self.ph + 24):
            with self.subTest(offset=offset), self.assertRaises(ValueError):
                broken = bytearray(self.raw)
                broken[offset] ^= 1
                nano.elf_rx(broken, self.profile)

    def test_cli(self):
        folder = Path(self.enterContext(TemporaryDirectory())).resolve()
        slot = folder / "player.candidate"
        rx = folder / "player.rx.candidate"

        def run(*args, expected=0):
            result = subprocess.run(
                [sys.executable, "-B", "-c",
                 "import sys; from pathlib import Path; import nano; "
                 "nano.TARGET = Path(sys.argv.pop(1)); nano.main()",
                 folder, *args, "--profile", self.profile],
                cwd=Path(nano.__file__).parent, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, expected, result.stderr)
            return result

        run("pack", PLAYER_ELF, "-o", slot)
        self.assertIn("rx_sha256=", run("verify", slot, PLAYER_ELF).stdout)
        run("pack", PLAYER_ELF, "-o", slot, expected=1)
        run("unpack", slot, "-o", rx)
        self.assertEqual(rx.read_bytes(), nano.elf_rx(self.raw, self.profile))
        with slot.open("r+b") as stream:
            stream.seek(-1, 2)
            stream.write(b"\x01")
        self.assertIn("Rejected", run("verify", slot, PLAYER_ELF, expected=1).stderr)


if __name__ == "__main__":
    unittest.main()
