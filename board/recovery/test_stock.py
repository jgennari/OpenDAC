"""Synthetic rejection cases only. No firmware, filesystem writes or devices."""

import struct
import unittest

import stock


class StockTests(unittest.TestCase):
    def setUp(self):
        # Sparse-in-content buffer with only the fields the reader visits.
        self.buf = bytearray(stock.IMAGE_SIZE)
        self.end = 0xA58000
        self.base = 0x03050000
        self.buf[16:24] = b"Rockchip"
        struct.pack_into("<I8sII", self.buf, 500, self.end, b"RKnanoFW", self.base, 91)
        self.buf[self.end:self.end + 512] = self.buf[:512]
        struct.pack_into("<III", self.buf, 520, self.base + 0xE00, self.base, 157412)
        struct.pack_into("<II", self.buf, 4096, 0x03004000, 0x030661A7)

    def test_unknown_even_with_plausible_structure(self):
        with self.assertRaisesRegex(ValueError, "unrecognized IMG sha256="):
            stock.identify(bytes(self.buf))

    def test_wrong_lengths(self):
        for size in (0, 512, stock.IMAGE_SIZE - 4, stock.IMAGE_SIZE + 1):
            with self.subTest(size=size), self.assertRaisesRegex(ValueError, "IMG bytes"):
                stock.identify(bytes(size))

    def test_corrupt_fields(self):
        for offset, value, reason in (
            (504, 0, "magic"),
            (500, 0xFFFFFFFF, "offset"),
            (self.end, 1, "copy mismatch"),
            (512, 0, "table"),
            (516, 0xFFFFFFFF, "table"),
            (520, self.base, "code out of bounds"),
            (528, 0xFFFFFFFF, "code out of bounds"),
            (520 + 90 * 32 + 20, 1, "module 90 data out of bounds"),
            (528, 4, "module 0 address or size"),
            (4096, 0, "prefix"),
            (4100, 0x030661A6, "prefix"),
            (4100, 0x03090001, "prefix"),
        ):
            with self.subTest(offset=offset, value=value):
                buf = self.buf.copy()
                struct.pack_into("<I", buf, offset, value)
                with self.assertRaisesRegex(ValueError, reason):
                    stock.identify(bytes(buf))


if __name__ == "__main__":
    unittest.main()
