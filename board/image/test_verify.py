"""Run small synthetic Thumb programs through the offline proof verifier."""

import struct
import unittest

from board import verify


class ProofEmulationTests(unittest.TestCase):
    def run_stores(self, address, *, card=False):
        # Write 42 to MARKER, then optionally store 0xa5a5a5a5 elsewhere.
        instructions = [0x4803, 0x212a, 0x6001]
        if address is not None:
            instructions += [0x4803, 0x4903, 0x6001]
        idle = verify.IMAGE + 2 * len(instructions)
        instructions += [0xe7fe]
        instructions += [0xbf00] * (8 - len(instructions))
        code = struct.pack("<8H3I", *instructions, verify.MARKER, address or 0, 0xa5a5a5a5)
        verify.emulate(code, verify.STACK + verify.PAGE, verify.IMAGE | 1, idle, 42, card)

    def test_valid_marker_and_scratch_stores(self):
        self.run_stores(None)
        self.run_stores(verify.MARKER + 4, card=True)

    def test_store_of_fill_bytes_below_stack_budget(self):
        with self.assertRaisesRegex(SystemExit, "stack writes exceed budget"):
            self.run_stores(verify.STACK)

    def test_store_straddling_scratch_end(self):
        end = verify.MARKER + 4 + verify.WORKSPACE_BYTES
        with self.assertRaisesRegex(SystemExit, "unexpected non-stack writes"):
            self.run_stores(end - 2, card=True)
