"""Validate and emit JSON hook sites for a saved Echo Nano 1.6.0 stock slot."""

import argparse
from hashlib import sha256
import json
from pathlib import Path
import stat

from board_map import file_offset, module, stock, word

SLOT_SIZE = 0xB00000
SLOT_DIGEST = "20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45"

# Each hook samples state before the listed instruction. @ introduces a checked
# immediate branch destination as a module number and a module-relative offset.
HOOKS = (
    # name, module, offset, expected instruction, capture at hook
    ("dac_write_request", 0, 0x15518, "push {r4, r5, lr}",
     "r0=register, r1=data before stock substitutions/balance, lr=caller"),
    ("dac_read_request", 0, 0x155D6, "push {r4, r5, r6, lr}",
     "r0=register, r1=destination, lr=caller"),
    ("dac_write_gate", 0, 0x155A2, "bhs @0:155d0",
     "r0=failure count; taken if r0 >= 2 and no transfer is issued"),
    ("dac_read_gate", 0, 0x155FA, "bhs @0:15636",
     "r0=failure count; taken if r0 >= 2, [r5] can be stale"),
    ("dac_write_transfer", 0, 0x155BC, "bl @0:1c97c",
     "r0=1, r2=payload pointer, r3=5; copy three big-endian register bytes, control and adjusted data"),
    ("dac_write_result", 0, 0x155C0, "movs r4, r0",
     "r0=signed transport status, zero success; sp+4 points to original five-byte payload"),
    ("dac_write_failure_counted", 0, 0x155C8, "strb r0, [r5, #2]",
     "r0=new failure count, r5=0x0300426c"),
    ("dac_read_selector", 0, 0x15614, "bl @0:1c97c",
     "r0=1, r2=selector pointer, r3=4; copy three big-endian register bytes and control"),
    ("dac_read_selector_result", 0, 0x15618, "movs r3, #1",
     "r0=signed selector-write status, zero success; wrapper continues even on failure"),
    ("dac_read_transfer", 0, 0x15622, "bl @0:1cc28",
     "r0=1, r2=destination, r3=1; r4=register"),
    ("dac_read_result", 0, 0x15626, "movs r0, #5",
     "r0=signed transport status; r4=register, r5=destination, byte[r5]=raw storage"),
    ("i2c_tx_address", 0, 0x1CA08, "bl @0:636c",
     "r0=controller, r1=wire address (0x66 for DAC); original DAC caller supplies phase"),
    ("i2c_rx_address", 0, 0x1CC9C, "bl @0:63e2",
     "r0=controller, r1=wire address (0x67 for DAC); original DAC caller supplies phase"),
    ("i2c_tx_status", 0, 0x1CA4A, "tst.w r0, #0x40",
     "r4=controller, r0=saved controller status; bit 6 set means received NACK, r7=remaining count"),
    ("i2c_tx_continuation_status", 0, 0x1CB62, "tst.w r0, #0x40",
     "r4=controller, r0=saved controller status, r7=remaining count"),
    ("i2c_rx_status", 0, 0x1CCDA, "tst.w r1, #0x40",
     "r4=controller, r1=saved controller status; bit 6 set means received NACK, r8=remaining count"),
    ("i2c_tx_nack", 0, 0x1CBB4, "mov.w r0, #-1",
     "r4=controller; common TX NACK result after cleanup"),
    ("i2c_rx_nack", 0, 0x1CD22, "mov.w r0, #-1",
     "r4=controller; RX NACK result after cleanup"),
    ("i2c_tx_complete", 0, 0x1CC0A, "mov r0, r1",
     "r4=controller; normal TX completion after STOP, r1=0"),
    ("i2c_rx_complete", 0, 0x1CE02, "movs r0, #0",
     "r4=controller; normal RX completion after STOP"),
    ("i2c_tx_start_timeout", 0, 0x1CA1C, "ldr.w r0, [fp, r4, lsl #2]",
     "r4=controller; START wait exhausted"),
    ("i2c_tx_data_timeout", 0, 0x1CA9E, "ldr r1, [pc, #0x44]",
     "r4=controller; initial TX data wait exhausted"),
    ("i2c_tx_stop_timeout", 0, 0x1CC0E, "ldr.w r0, [r6, r4, lsl #2]",
     "r4=controller; STOP wait exhausted on normal completion path"),
    ("i2c_rx_start_wait", 0, 0x1CC72, "cmp r6, #0",
     "r4=controller, r6=poll counter; zero takes START timeout"),
    ("i2c_rx_data_timeout", 0, 0x1CD2A, "ldr r1, [pc, #0x164]",
     "r4=controller; initial RX data wait exhausted"),
    ("i2c_rx_stop_timeout", 0, 0x1CE08, "ldr.w r0, [r5, r4, lsl #2]",
     "r4=controller; STOP wait exhausted on normal completion path"),
    ("gpio_mux_request", 0, 0x4DF8, "cmp r0, #3",
     "r0=bank, r1=pin, r2=function, lr=caller; filter for GPIO1.4, GPIO2.2, GPIO2.6"),
    ("gpio_direction_request", 0, 0x8F88, "ldr r3, [pc, #0x190]",
     "r0=bank, r1=pin, r2=direction (nonzero output), lr=caller; same pin filter"),
    ("gpio_latch_request", 0, 0x8FC2, "ldr r3, [pc, #0x158]",
     "r0=bank, r1=pin, r2=level (nonzero high), lr=caller; same pin filter"),
    ("gpio_latch_store", 0, 0x8FDE, "str r1, [r0]",
     "r0=bank MMIO, r1=new latch, r2=prior latch; filter changed bits for target pins"),
    ("gpio_direction_store", 0, 0x8FA4, "str r1, [r0, #4]",
     "r0=bank MMIO, r1=new direction; pair with direction request for the pin"),
    ("core_clock_source_4", 0, 0x4552, "str r0, [r3, #0x14]",
     "r0=masked source selection write to 0x40180014"),
    ("core_clock_source_0", 0, 0x4586, "str r0, [r3, #0x14]",
     "r0=masked source selection write to 0x40180014"),
    ("core_clock_divider", 0, 0x456E, "str r1, [r3, #0x14]",
     "r1=masked divider write to 0x40180014"),
    ("core_clock_cache", 0, 0x4576, "str.w r0, [ip, #0x18]",
     "r0=new cached Hz at 0x03007cd8"),
    ("delay_short", 0, 0x19214, "ldr r1, [pc, #0x34]",
     "r0=argument, lr=caller, word[0x03007cd8]=cached Hz; filter library polling calls"),
    ("delay_long", 0, 0x19238, "ldr r1, [pc, #0x10]",
     "r0=argument, lr=caller, word[0x03007cd8]=cached Hz"),
    ("watchdog_service", 0, 0x158E0, "str r0, [r1, #0xc]",
     "r0=0x76, r1=0x40120000, lr=caller"),
    ("codec_init", 0, 0x4162, "ldr r1, [pc, #0x68]",
     "lr=caller; startup wrapper resets the failure count before initial DAC write"),
    ("codec_first_write", 0, 0x4174, "bl @0:15518",
     "r0=0x0b0000, r1=0x1f; use transport result for outcome"),
    ("codec_rate_request", 0, 0x1564A, "push {r4, r5, r6, lr}",
     "r0=requested sample rate in Hz, lr=caller; correlate with DAC transfers"),
    ("overlay_audio_exit", 33, 0x2F80, "ldr r1, [pc, #0x98]",
     "halfword[0x0300d85c]=stream guard, byte[0x0300d0cc]=init guard"),
    ("codec_teardown", 0, 0x3E5E, "push {r4, lr}",
     "lr=caller; use DAC hooks for individual writes and outcomes"),
    ("overlay_stop_dispatch", 33, 0x2FA2, "bl @33:20b4",
     "r0=0xf1, r1=1; dispatch can attempt level mute and TX stop"),
    ("usb_exit_clear_init", 0, 0x19AE8, "strb.w r8, [r0]",
     "r8=new byte at 0x0300d0cc; callback walk follows"),
    ("usb_exit_walk", 0, 0x19AEE, "bl @0:9a50",
     "r0=list; callbacks can perform DAC teardown and drop GPIO2.2 before resident latch writes"),
    ("system_poweroff", 0, 0x140C0, "adr r0, #0xc4",
     "lr=caller; system shutdown entry"),
    ("system_poweroff_gpio", 0, 0x1411C, "bl @0:8fc2",
     "r0=2, r1=2, r2=0; GPIO2.2 drop precedes delay and system hold drop"),
    ("system_poweroff_stub", 0, 0x1563C, "bx lr",
     "lr=caller; immediate return emits no DAC handshake"),
    ("system_poweroff_delay", 0, 0x1416E, "bl @0:19238",
     "r0=1000 after GPIO2.2 drop"),
    ("system_hold_drop", 0, 0x15AEC, "b.w @0:8fc2",
     "r0=2, r1=6, r2=0; tail call, lr belongs to caller of hold helper"),
)

# Context that establishes the event meanings and avoids deriving sites from
# a blind halfword scan. Decode whole IT blocks when checking predication.
EVIDENCE = (
    (0, 0x155C2, "beq @0:155ca"),
    (0, 0x1CA4E, "beq @0:1cabc"),
    (0, 0x1CA9C, "b @0:1cbb4"),
    (0, 0x1CAB6, "subs r0, r2, #2"),
    (0, 0x1CC22, "mvn r0, #1"),
    (0, 0x1CC7E, "beq.w @0:1ce1c"),
    (0, 0x1CCDE, "beq @0:1cd4a"),
    (0, 0x1CD42, "mvn r0, #1"),
    (0, 0x1CE1E, "mvn r0, #1"),
    (0, 0x3E82, "b.w @0:15518"),
    (0, 0x417A, "bl @0:19238"),
    (0, 0x4198, "bl @0:8fc2"),
    (0, 0x41BE, "b.w @0:8fc2"),
    (0, 0x14120, "bl @0:1563c"),
    (0, 0x19B0C, "bl @0:8fc2"),
    (0, 0x19B2A, "bl @0:8fc2"),
    (11, 0x6B2, "bl @0:8fc2"),
    (11, 0x6D0, "bl @0:8fc2"),
    (33, 0x23A4, "bl @0:8fc2"),
    (33, 0x23C2, "bl @0:8fc2"),
    (33, 0x2F98, "it eq", "bleq @0:3e5e"),
    (33, 0x2FD4, "bl @0:8fc2"),
)

LITERALS = (
    (0, 0x4162, 0x0300426C),
    (0, 0x4538, 0x40180000),
    (0, 0x453A, 0x03007CC0),
    (0, 0x8F88, 0x03072F68),
    (0, 0x8FC2, 0x03072F68),
    (0, 0x158DC, 0x40120000),
    (0, 0x19214, 0x03007CC0),
    (0, 0x19238, 0x03007CC0),
    (0, 0x19AE6, 0x0300D0CC),
    (0, 0x1C9A4, 0x03073788),
    (0, 0x1C9F2, 0x0300E264),
    (0, 0x1CCD0, 0x0300E264),
    (33, 0x2F86, 0x0300D85C),
    (33, 0x2F92, 0x0300D0CC),
)

CAVEATS = (
    "Stock code validated offline. GPIO events describe requests or MMIO latch changes. "
    "Pad transitions can differ when mux and direction change. Rail identity, voltage, "
    "RESET and analog output require independent measurement.",
    "Use resident DAC call-site hooks for request and signed result. The writer can suppress "
    "transfers after two counted failures and its skipped-path return register is unreliable. "
    "The read wrapper ignores both transport statuses. Treat the destination byte as fresh "
    "only when both selector and receive complete successfully.",
    "Correlate controller hooks with the active DAC call and I2C1. The saved status bit 6 "
    "reports controller-observed NACK and does not identify the byte. Its absence alone is "
    "insufficient for success. Signed results are 0 for driver completion, -1 for NACK "
    "and -2 for timeout on the traced paths. Use a bus capture for per-byte ACK and wire timing.",
    "The entry hooks for common GPIO, delay and watchdog routines need runtime filtering. "
    "Delay arguments and cached Hz model loops. Instrumentation, wait states and interrupts "
    "change elapsed time. Avoid instrumenting each polling iteration.",
    "DAC clock and power changes are visible through DAC transfers, including 0x010006, "
    "0x01000b, 0x020000 and 0x020052. The core clock hooks capture a different clock. "
    "Neither source proves physical MCLK, LRCK, SCLK or rail timing.",
    "M33 teardown is conditional on stream state and the init byte. USB exit can invoke it "
    "before the resident GPIO writes. M22 can drop GPIO2.2 independently. The stock "
    "teardown helper has no PDN_DONE read and the system shutdown stub returns immediately.",
    "Instruction bytes are validation anchors. Two-byte sites and nearby IT blocks, branch "
    "targets, PC-relative loads, prologues, tail calls and live flags or registers require "
    "separate relocation and liveness analysis before any future instrumentation.",
)


def read_slot(path):
    if not stat.S_ISREG(path.stat().st_mode):
        raise ValueError("expected a regular slot backup file")
    with path.open("rb") as source:
        slot = source.read(SLOT_SIZE + 1)
    if len(slot) != SLOT_SIZE or sha256(slot).hexdigest() != SLOT_DIGEST:
        raise ValueError("expected the pinned Echo Nano 1.6.0 slot-0 size and SHA-256")
    return slot


class Validator:
    def __init__(self, slot, cs):
        self.slot = slot
        self.cs = cs
        self.decoder = cs.Cs(cs.CS_ARCH_ARM, cs.CS_MODE_THUMB | cs.CS_MODE_MCLASS)
        self.decoder.detail = True

    def region(self, index):
        if not 0 <= index < stock.COUNT:
            raise ValueError(f"invalid module M{index}")
        load, base, length, *_ = module(self.slot, index)
        origin = file_offset(self.slot, load)
        if not 0 <= origin <= origin + length <= len(self.slot):
            raise ValueError(f"invalid code range for M{index}")
        return origin, base, length

    def decode(self, index, offset):
        origin, base, length = self.region(index)
        if offset % 2 or not 0 <= offset <= length - 2:
            raise ValueError(f"invalid instruction location M{index}+{offset:x}")
        code = self.slot[origin + offset:origin + min(length, offset + 8)]
        return self.decoder.disasm(code, base + offset)

    def check(self, index, offset, *expected):
        _, base, _ = self.region(index)
        decoded = self.decode(index, offset)
        instructions = []
        for spec in expected:
            ins = next(decoded, None)
            mnemonic, operands = spec.split(" ", 1)
            if operands.startswith("@"):
                target_module, target_offset = operands[1:].split(":")
                _, target_base, length = self.region(int(target_module))
                relative = int(target_offset, 16)
                if relative % 2 or not 0 <= relative < length:
                    raise ValueError(f"invalid branch target {operands}")
                operands = f"#{target_base + relative:#x}"
            if ins is None or (ins.address, ins.mnemonic, ins.op_str) != (
                base + offset, mnemonic, operands
            ):
                actual = f"{ins.mnemonic} {ins.op_str}" if ins else "no instruction"
                raise ValueError(f"M{index}+{offset:x}: expected {spec}, got {actual}")
            instructions.append(ins)
            offset += ins.size
        return instructions

    def check_literal(self, index, offset, value):
        ins = next(self.decode(index, offset), None)
        if ins is None or ins.mnemonic not in ("ldr", "ldr.w") or len(ins.operands) != 2:
            raise ValueError(f"expected literal load at M{index}+{offset:x}")
        source = ins.operands[1]
        arm = self.cs.arm
        origin, base, length = self.region(index)
        if source.type != arm.ARM_OP_MEM or source.mem.base != arm.ARM_REG_PC:
            raise ValueError(f"expected PC-relative operand at M{index}+{offset:x}")
        literal = ((ins.address + 4) & ~3) + source.mem.disp - base
        if not 0 <= literal <= length - 4 or word(self.slot, origin + literal) != value:
            raise ValueError(f"wrong PC literal at M{index}+{offset:x}")


def manifest(slot, cs):
    validator = Validator(slot, cs)
    for index, offset, *expected in EVIDENCE:
        validator.check(index, offset, *expected)
    for index, offset, value in LITERALS:
        validator.check_literal(index, offset, value)
    _, m33_base, _, data, ram, length, *_ = module(slot, 33)
    callback = 0x0302315C + 0x10 - ram
    if not 0 <= callback <= length - 4:
        raise ValueError("M33 teardown callback is outside initialized data")
    if word(slot, file_offset(slot, data) + callback) != ((m33_base + 0x2F80) | 1):
        raise ValueError("unexpected M33 teardown callback")
    origin, resident, length = validator.region(0)
    for address, value in (
        (0x0307378C, 0x40050000),
        (0x03072F6C, 0x40170000),
        (0x03072F70, 0x50030000),
    ):
        offset = address - resident
        if not 0 <= offset <= length - 4 or word(slot, origin + offset) != value:
            raise ValueError(f"unexpected MMIO lookup table entry at {address:#x}")

    hooks = []
    for name, index, offset, expected, capture in HOOKS:
        origin, _, _ = validator.region(index)
        ins, = validator.check(index, offset, expected)
        hooks.append({
            "name": name,
            "module": index,
            "module_offset": offset,
            "slot_offset": origin + offset,
            "virtual_address": ins.address,
            "size": ins.size,
            "bytes": ins.bytes.hex(),
            "mnemonic": ins.mnemonic,
            "operands": ins.op_str,
            "capture_before": capture,
        })
    return {
        "schema_version": 1,
        "firmware": "Echo Nano 1.6.0",
        "slot_size": SLOT_SIZE,
        "slot_sha256": SLOT_DIGEST,
        "instruction_set": "Thumb",
        "dac": {"controller": 1, "mmio_base": 0x40050000, "address_7bit": 0x33},
        "gpio": {
            "1.4": {"latch_address": 0x40170000, "bit": 4},
            "2.2": {"latch_address": 0x50030000, "bit": 2},
            "2.6": {"latch_address": 0x50030000, "bit": 6},
        },
        "hooks": hooks,
        "caveats": CAVEATS,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("slot", type=Path, help="local unmodified stock slot-0.bin")
    args = parser.parse_args()
    try:
        import capstone as cs

        result = manifest(read_slot(args.slot), cs)
    except (ImportError, OSError, ValueError) as error:
        parser.error(str(error))
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
