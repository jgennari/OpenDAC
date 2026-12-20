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

    def check_layout(self, wav_bytes=memory.WAV_RING_BYTES):
        return memory.runtime_layout(
            self.symbols, 0x03004000, self.rx, self.high, memory.PLAYER_PROFILE, wav_bytes)

    def test_adjacent_regions_and_intentional_overlays(self):
        spans = {span.name: span for span in self.check_layout()}
        self.assertEqual(spans["Stack"].end, spans["Scratch"].start)
        self.assertEqual(spans["Scratch"].end, spans["WAV PCM ring"].end)
        self.assertTrue(spans["FLAC/MP3 workspace"].contains(spans["USB DAC/File workspace"]))
        self.assertTrue(spans["Scratch"].contains(spans["Inactive diagnostic PCM pool"]))

    def test_native_reserve_reuses_legacy_workspace_without_touching_fat(self):
        spans = {span.name: span for span in self.check_layout(wav_bytes=4096)}
        frame = spans["FLAC/MP3 workspace"]
        ring = spans["Compressed PCM ring"]
        fat = spans["FAT link cache"]
        dma, reserve, frames, padding = memory.native_arena_layout(frame, ring, fat, 11_532)

        self.assertEqual((dma.start, dma.end), (0x03010000, 0x03012D0C))
        self.assertEqual((reserve.start, reserve.end), (dma.end, 0x030213FC))
        self.assertLess(reserve.start, ring.start)
        self.assertEqual(fat.start - reserve.end, 4)
        self.assertEqual((frames, padding), (7390, 4))
        self.assertEqual(spans["WAV PCM ring"].size, 4096)

    def test_native_readahead_uses_only_its_share_of_the_reserve(self):
        spans = {span.name: span for span in self.check_layout(wav_bytes=4096)}
        fat = spans["FAT link cache"]
        dma, reserve, frames, padding = memory.native_arena_layout(
            spans["FLAC/MP3 workspace"], spans["Compressed PCM ring"], fat, 11_532, 2048)

        self.assertEqual((dma.start, dma.end), (0x03010000, 0x03012D0C))
        self.assertEqual((reserve.start, reserve.end), (dma.end, 0x03020BFC))
        self.assertEqual((frames, padding), (7134, 4))
        self.assertEqual(fat.start - reserve.end, 2048 + padding)

    def test_native_dma_size_drift_is_rejected(self):
        spans = {span.name: span for span in self.check_layout(wav_bytes=4096)}
        for input_bytes in (None, 2048):
            for dma_bytes in (0, 11_528, 11_536, 37 * 1024):
                with self.subTest(input_bytes=input_bytes, dma_bytes=dma_bytes):
                    with self.assertRaisesRegex(ValueError, "unexpected native DMA|rolling scratch symbol disagreement"):
                        memory.native_arena_layout(
                            spans["FLAC/MP3 workspace"], spans["Compressed PCM ring"],
                            spans["FAT link cache"], dma_bytes, input_bytes)

    def test_native_input_size_drift_is_rejected(self):
        spans = {span.name: span for span in self.check_layout(wav_bytes=4096)}
        for input_bytes in (-1, 0, 2040, 2056, 4096, 128 * 1024):
            with self.subTest(input_bytes=input_bytes):
                with self.assertRaisesRegex(ValueError, "unexpected native input size"):
                    memory.native_arena_layout(
                        spans["FLAC/MP3 workspace"], spans["Compressed PCM ring"],
                        spans["FAT link cache"], 11_532, input_bytes)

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
        cls.profile = os.environ.get("PLAYER_MEMORY_TEST_PROFILE", memory.PLAYER_PROFILE)

    def test_actual_elf_qualifies(self):
        report = "\n".join(memory.qualify(self.raw, self.profile))
        self.assertIn("No writable loaded or allocated sections", report)
        if self.profile in memory.NATIVE_RX_LIMITS:
            self.assertIn("Expanded standalone RX", report)
        else:
            self.assertIn("RX window remaining 0 B", report)
        self.assertIn("Hardware pending", report)
        table = self.elf.get_section_by_name(".symtab")
        if table.get_symbol_by_name("ENGINE_IRQ"):
            self.assertIn("Core A Thread PSP: [0x03008000, 0x0300a000) (8,192 B)", report)
            self.assertIn("Native PCM reserve: [0x0301798c, 0x03020bfc)", report)
            self.assertIn("4,686 stereo PCM24 frames", report)
            self.assertIn("Native compressed input to FAT link cache gap 4 B", report)
        elif table.get_symbol_by_name("__native_input_size"):
            self.assertIn("Native PCM reserve: [0x03012d0c, 0x03020bfc)", report)
            self.assertIn("7,134 stereo PCM24 frames", report)
            self.assertIn("Native compressed input: [0x03020bfc, 0x030213fc) (2,048 B)", report)
            self.assertIn("Native compressed input to FAT link cache gap 4 B", report)
        elif table.get_symbol_by_name("LIVE_NATIVE_RX_KIB"):
            self.assertIn("Native PCM reserve: [0x03012d0c, 0x030213fc)", report)
            self.assertIn("7,390 stereo PCM24 frames", report)
            self.assertIn("Native PCM reserve to FAT link cache gap 4 B", report)
            self.assertNotIn("Native compressed input", report)
        else:
            self.assertNotIn("Native PCM reserve", report)

    def test_hardware_cal_mirror_cannot_consume_guard_page(self):
        table = self.elf.get_section_by_name(".symtab")
        if (self.profile != memory.HARDWARE_PLAYER_PROFILE or
                not table.get_symbol_by_name("ENGINE_IRQ")):
            self.skipTest("requires the 192 KiB IRQ player")
        modified = self.with_symbol_value("__cal_rx_base", memory.CAL_RX_START + memory.PAGE)
        self.set_symbol_value(modified, "__cal_rx_end", memory.HIGHRAM1_END)
        with self.assertRaisesRegex(ValueError, "final guard page"):
            memory.qualify(modified, self.profile)

    def test_high_page_byte_corruption(self):
        modified = bytearray(self.raw)
        modified[self.elf.get_section_by_name(".high_page")["sh_offset"]] ^= 1
        with self.assertRaisesRegex(ValueError, "firmware proof checksum"):
            memory.qualify(modified, self.profile)

    def test_writable_load_is_rejected(self):
        modified = bytearray(self.raw)
        for index, segment in enumerate(self.elf.iter_segments()):
            if segment["p_type"] == "PT_LOAD":
                break
        struct.pack_into("<I", modified, self.elf["e_phoff"] + index * self.elf["e_phentsize"] + 24, 7)
        with self.assertRaisesRegex(ValueError, "expected RX"):
            memory.qualify(modified, self.profile)

    def test_allocated_sections_cannot_overlap(self):
        modified = bytearray(self.raw)
        rodata = self.elf.get_section_by_name(".rodata")
        for index, section in enumerate(self.elf.iter_sections()):
            if section.name == ".ARM.exidx":
                break
        struct.pack_into("<II", modified, self.elf["e_shoff"] + index * self.elf["e_shentsize"] + 12,
                         rodata["sh_addr"], rodata["sh_offset"])
        with self.assertRaisesRegex(ValueError, r"\.rodata overlaps \.ARM\.exidx"):
            memory.qualify(modified, self.profile)

    def test_real_elf_usb_overlay_drift_is_rejected(self):
        modified = self.with_symbol_value("__usb_work", 0x03019400)
        with self.assertRaisesRegex(ValueError, "USB overlay outside codec workspace"):
            memory.qualify(modified, self.profile)

    def test_real_elf_native_dma_size_drift_is_rejected(self):
        if not self.elf.get_section_by_name(".symtab").get_symbol_by_name("LIVE_NATIVE_RX_KIB"):
            self.skipTest("requires a native live-player ELF")
        modified = self.with_symbol_value("__native_dma_size", 11_536)
        with self.assertRaisesRegex(ValueError, "unexpected native DMA|rolling scratch symbol disagreement"):
            memory.qualify(modified, self.profile)

    def test_real_elf_native_input_size_drift_is_rejected(self):
        if not self.elf.get_section_by_name(".symtab").get_symbol_by_name("__native_input_size"):
            self.skipTest("requires a native live-player ELF with read-ahead")
        for input_bytes in (0, 2040, 2056):
            with self.subTest(input_bytes=input_bytes):
                modified = self.with_symbol_value("__native_input_size", input_bytes)
                with self.assertRaisesRegex(ValueError, "unexpected native input size"):
                    memory.qualify(modified, self.profile)

    def with_symbol_value(self, name, value):
        modified = bytearray(self.raw)
        self.set_symbol_value(modified, name, value)
        return modified

    def set_symbol_value(self, modified, name, value):
        table = self.elf.get_section_by_name(".symtab")
        for index, symbol in enumerate(table.iter_symbols()):
            if symbol.name == name:
                struct.pack_into("<I", modified,
                                 table["sh_offset"] + index * table["sh_entsize"] + 4, value)
                return
        self.fail(f"fixture missing {name}")


if __name__ == "__main__":
    unittest.main()
