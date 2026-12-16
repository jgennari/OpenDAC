import hashlib
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import factory


class BackupPair(unittest.TestCase):
    def test_both_slots_must_match_independent_fingerprint(self):
        good = b"mock factory"
        with TemporaryDirectory() as folder, patch.multiple(
            factory, SLOT_SIZE=len(good), FACTORY=hashlib.sha256(good).hexdigest()
        ):
            root = Path(folder)
            first, second = root / "slot-0.bin", root / "slot-26624.bin"
            first.write_bytes(good)
            with self.assertRaises(ValueError):
                factory.check_slots(root)
            second.write_bytes(good)
            self.assertEqual(factory.check_slots(root), good)
            for slot in first, second:
                slot.write_bytes(good[::-1])
                with self.assertRaises(ValueError):
                    factory.check_slots(root)
                slot.write_bytes(good)
