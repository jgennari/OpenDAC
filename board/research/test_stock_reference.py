"""Run with ECHOLAB_STOCK_SLOT set to the locally verified slot-0.bin path."""

from collections import Counter
from itertools import product
import os
from pathlib import Path
import unittest

from stock_reference import FAULTS, reference
from trace_startup import read_slot


class StockReferenceTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        path = os.environ.get("ECHOLAB_STOCK_SLOT")
        if not path:
            raise unittest.SkipTest("set ECHOLAB_STOCK_SLOT to a verified Nano 1.6.0 slot")
        cls.slot = read_slot(Path(path))

    def test_default_trace(self):
        rows = reference(self.slot, (0, 0, 12), "none")
        self.assertTrue(all(type(arg) is int for row in rows for arg in row[1:]))
        self.assertEqual(Counter(row[0] for row in rows), {
            "write": 45, "select": 7, "receive": 7, "gpio": 9,
            "delay": 7, "cleanup": 11, "dispatch": 1,
        })
        self.assertEqual(rows[:8], [
            ["write", 0xB0000, 0x1F, 0],
            ["delay", 0x19238, 0x50],
            ["gpio", 0x4DF8, 1, 4, 0],
            ["gpio", 0x8F88, 1, 4, 1],
            ["gpio", 0x8FC2, 1, 4, 1],
            ["write", 0x20052, 0x02, 0],
            ["select", 0xF0000, 0],
            ["receive", 0xF0000, 0, 0],
        ])
        self.assertEqual([row[2] for row in rows if row[:2] == ["receive", 0x20000]],
                         [0xF6, 0xF6, 0xB6])
        shutdown = [
            ["write", 0xF0010, 0, 0],
            ["write", 0x20000, 0x10, 0],
            ["write", 0xF0000, 0xFF, 0],
            ["write", 0x20000, 0x40, 0],
            ["dispatch", 0xF1, 1],
            ["cleanup", 0x19952],
            ["gpio", 0x4DF8, 2, 2, 0],
            ["gpio", 0x8F88, 2, 2, 1],
            ["gpio", 0x8FC2, 2, 2, 0],
            *[["cleanup", offset] for offset in (
                0x1B010, 0x1A41C, 0x973A, 0x9690, 0x218C6,
                0x1A41C, 0x973A, 0x9690, 0x218C6, 0x21570,
            )],
        ]
        self.assertEqual(rows[-len(shutdown):], shutdown)

    def test_linked_settings_and_fault_matrix(self):
        filters = (0x02, 0x42, 0x82, 0xC2, 0x22)
        for settings in product(range(6), (0, 1), (0, 12, 24)):
            wanted = reference(self.slot, settings, "none")
            writes = {row[1]: row[2] for row in wanted if row[0] == "write"}
            filter_index, gain, balance = settings
            self.assertEqual(writes.get(0x90000),
                             filters[filter_index] if filter_index < len(filters) else None)
            self.assertEqual(writes[0x80000], 0x31 if gain else 0x10)
            self.assertEqual(writes[0x90001], max(0, balance - 12))
            self.assertEqual(writes[0x90002], max(0, 12 - balance))
            fault_indices = {
                "write": wanted.index(["write", 0xB0000, 0x1F, 0]),
                "select": wanted.index(["select", 0xF0000, 0]),
                "receive": wanted.index(["receive", 0xF0000, 0, 0]),
                "shutdown": wanted.index(["write", 0x20000, 0x40, 0]),
            }
            for fault in FAULTS[1:]:
                with self.subTest(settings=settings, fault=fault):
                    index = fault_indices[fault]
                    expected = wanted[:index] + [wanted[index][:-1] + [1]] + wanted[index + 1:]
                    self.assertEqual(reference(self.slot, settings, fault), expected)


if __name__ == "__main__":
    unittest.main()
