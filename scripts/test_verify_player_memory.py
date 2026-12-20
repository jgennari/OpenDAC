"""Regression tests for the live-player memory checker."""

from importlib.util import module_from_spec, spec_from_file_location
from io import BytesIO
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("verify-player-memory.py")
spec = spec_from_file_location("verify_player_memory", SCRIPT)
memory = module_from_spec(spec)
sys.modules[spec.name] = memory
spec.loader.exec_module(memory)


class RuntimeLayoutTests(unittest.TestCase):
    def setUp(self):
        self.symbols = {
            "LIVE_PLAYER": 1,
            "__stack_floor": 0x03003000,
            "__scratch": 0x03004000,
            "__pcm_blocks": 0x03004000,
            "__pcm_end": 0x03004800,
            "__flac_frame": 0x03010000,
            "__flac_ring": 0x03019400,
            "__flac_fat": 0x03021400,
            "__flac_end": 0x03021C00,
            "__usb_work": 0x03010000,
        }
        self.rx = memory.Span("RX image", 0x03050000, 0x03076000)
        self.high = memory.Span("High page", 0x03075000, 0x03076000)

    def check_layout(self):
        return memory.runtime_layout(self.symbols, 0x03004000, self.rx, self.high)

    def test_adjacent_regions_and_intentional_overlays(self):
        spans = {span.name: span for span in self.check_layout()}
        self.assertEqual(spans["Stack"].end, spans["Scratch"].start)
        self.assertEqual(spans["Scratch"].end, spans["WAV PCM ring"].end)
        self.assertTrue(spans["FLAC/MP3 workspace"].contains(spans["USB DAC/File workspace"]))
        self.assertTrue(spans["Scratch"].contains(spans["Inactive diagnostic PCM pool"]))

    def test_overlaps_and_profile_drift(self):
        for name, value, error in (
            ("LIVE_PLAYER", 0, "profile marker"),
            ("__stack_floor", 0x03002FFC, "guard page overlaps Stack"),
            ("__scratch", 0x03003FFC, "Stack overlaps Scratch"),
            ("__flac_frame", 0x03007FE0, "Scratch overlaps Codec arena"),
            ("__flac_end", 0x03021C20, "Codec arena overlaps Codec page tail"),
            ("__flac_ring", 0x030193E0, "codec workspace, ring or FAT partition"),
            ("__flac_fat", 0x03021420, "codec workspace, ring or FAT partition"),
            ("__usb_work", 0x030193E0, "USB overlay outside codec workspace"),
            ("__pcm_end", 0x03006020, "diagnostic PCM pool moved"),
        ):
            with self.subTest(symbol=name):
                baseline = self.symbols[name]
                self.symbols[name] = value
                try:
                    with self.assertRaisesRegex(ValueError, error):
                        self.check_layout()
                finally:
                    self.symbols[name] = baseline

    def test_high_page_must_end_at_rx_end(self):
        self.high = memory.Span("High page", 0x03074FFC, 0x03075FFC)
        with self.assertRaisesRegex(ValueError, "last RX page"):
            self.check_layout()

    def test_non_elf_exits_with_failure(self):
        with tempfile.TemporaryDirectory() as tmp:
            invalid = Path(tmp) / "invalid.elf"
            invalid.write_bytes(b"not an ELF")
            result = subprocess.run([sys.executable, "-B", str(SCRIPT), str(invalid)],
                                    capture_output=True, text=True)
        self.assertEqual(result.returncode, 1)
        self.assertIn("Memory qualification failed", result.stderr)
        self.assertEqual(result.stdout, "")


@unittest.skipUnless(os.environ.get("PLAYER_MEMORY_TEST_ELF"), "requires the linked live-player ELF")
class LinkedElfTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.raw = Path(os.environ["PLAYER_MEMORY_TEST_ELF"]).read_bytes()
        cls.elf = memory.ELFFile(BytesIO(cls.raw))

    def test_actual_elf_qualifies(self):
        report = "\n".join(memory.qualify(self.raw))
        self.assertIn("No writable loaded or allocated sections", report)
        self.assertIn("RX window remaining 0 B", report)
        self.assertIn("Hardware pending", report)

    def test_high_page_byte_corruption(self):
        modified = bytearray(self.raw)
        modified[self.elf.get_section_by_name(".high_page")["sh_offset"]] ^= 1
        with self.assertRaisesRegex(ValueError, "firmware proof checksum"):
            memory.qualify(modified)

    def test_writable_load_is_rejected(self):
        modified = bytearray(self.raw)
        for index, segment in enumerate(self.elf.iter_segments()):
            if segment["p_type"] == "PT_LOAD":
                break
        struct.pack_into("<I", modified, self.elf["e_phoff"] + index * self.elf["e_phentsize"] + 24, 7)
        with self.assertRaisesRegex(ValueError, "expected RX"):
            memory.qualify(modified)

    def test_allocated_sections_cannot_overlap(self):
        modified = bytearray(self.raw)
        rodata = self.elf.get_section_by_name(".rodata")
        for index, section in enumerate(self.elf.iter_sections()):
            if section.name == ".ARM.exidx":
                break
        struct.pack_into("<II", modified, self.elf["e_shoff"] + index * self.elf["e_shentsize"] + 12,
                         rodata["sh_addr"], rodata["sh_offset"])
        with self.assertRaisesRegex(ValueError, r"\.rodata overlaps \.ARM\.exidx"):
            memory.qualify(modified)

    def test_real_elf_usb_overlay_drift_is_rejected(self):
        modified = bytearray(self.raw)
        table = self.elf.get_section_by_name(".symtab")
        for index, symbol in enumerate(table.iter_symbols()):
            if symbol.name == "__usb_work":
                break
        struct.pack_into("<I", modified, table["sh_offset"] + index * table["sh_entsize"] + 4,
                         0x03019400)
        with self.assertRaisesRegex(ValueError, "USB overlay outside codec workspace"):
            memory.qualify(modified)


if __name__ == "__main__":
    unittest.main()
