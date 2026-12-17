"""Replay verified Nano 1.6.0 M0 startup offline and print verified JSONL."""

import argparse
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path
import stat

from unicorn import UC_ARCH_ARM, UC_HOOK_CODE, UC_MODE_MCLASS, UC_MODE_THUMB, Uc, UcError
from unicorn.arm_const import (
    UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2,
    UC_ARM_REG_R3, UC_ARM_REG_SP, UC_CPU_ARM_CORTEX_M3,
)

SLOT_SIZE = 0xB00000
SLOT_SHA256 = "20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45"
BASE = 0x03050000
ENTRY, INIT = 0x4162, 0x3E86
STACK, RETURN = 0x03040000, BASE - 0x100
SETTINGS = 0x0300D164
WRITE, READ = 0x15518, 0x155D6
OPEN, SEND, RECEIVE, CLOSE = 0x1C56C, 0x1C97C, 0x1CC28, 0x1C794
LOG = 0x21DF8
GPIO = {0x4DF8: "mux", 0x8F88: "direction", 0x8FC2: "latch"}
DELAYS = (0x19214, 0x19238)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def read_slot(path):
    require(stat.S_ISREG(path.stat().st_mode), "expected a regular slot file")
    with path.open("rb") as source:
        slot = source.read(SLOT_SIZE + 1)
    require(sha256(slot).hexdigest() == SLOT_SHA256, "expected the verified Nano 1.6.0 slot")
    return slot


class Replay:
    def __init__(self, slot, filter_index, gain, balance):
        self.cpu = Uc(UC_ARCH_ARM, UC_MODE_THUMB | UC_MODE_MCLASS)
        # M0 is the firmware module index. Stock uses Thumb-2 instructions.
        self.cpu.ctl_set_cpu_model(UC_CPU_ARM_CORTEX_M3)
        self.cpu.mem_map(0x03000000, 0x90000)
        # M0 text and initialized data from the verified slot's module table.
        self.cpu.mem_write(BASE, slot[0xF8C:0xF8C + 0x266E4])
        self.cpu.mem_write(0x03004000, slot[0x2B670:0x2B670 + 0x1D6C])
        self.cpu.mem_write(SETTINGS + 0x244, bytes((filter_index, gain)))
        self.cpu.mem_write(SETTINGS + 0x24D, bytes((balance,)))
        self.status = {0xF0000: 0, 0xF0001: 0}
        self.registers = {}
        self.events = []
        self.previous = None
        self.operation = None
        self.bus_open = False
        self.selector = None
        self.transferred = False
        self.cpu.hook_add(UC_HOOK_CODE, self.step)

    def event(self, kind, call_offset, target_offset, **fields):
        self.events.append(dict(event=kind, source="unicorn_stock_execution",
                                hardware_measured=False, call_offset=call_offset,
                                target_offset=target_offset, **fields))

    def step(self, cpu, address, size, _):
        offset = address - BASE
        caller, self.previous = self.previous, offset
        if offset in (ENTRY, INIT):
            self.event("enter", caller, offset)
        if offset in (WRITE, READ):
            require(self.operation is None, "nested codec operation")
            self.operation = (caller, offset, cpu.reg_read(UC_ARM_REG_R0))

        if offset in GPIO or offset in DELAYS or offset in (OPEN, SEND, RECEIVE, CLOSE, LOG):
            args = tuple(cpu.reg_read(reg) for reg in
                         (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3))
            if offset in GPIO:
                self.event("gpio", caller, offset, simulated=True, operation=GPIO[offset],
                           bank=args[0], pin=args[1], value=args[2])
            elif offset in DELAYS:
                self.event("delay", caller, offset, simulated=True, argument=args[0])
            elif offset != LOG:
                self.transfer(offset, caller, args)
            if offset in (SEND, RECEIVE):
                cpu.reg_write(UC_ARM_REG_R0, 0)
            cpu.reg_write(UC_ARM_REG_PC, cpu.reg_read(UC_ARM_REG_LR))
        else:
            require(0x3E86 <= offset < 0x40C0 or 0x4158 <= offset < 0x41C2
                    or WRITE <= offset < 0x1563C, f"unexpected execution at M0+{offset:x}")

    def transfer(self, offset, caller, args):
        require(self.operation is not None, "I2C call outside codec helper")
        site, helper, register = self.operation
        if offset == OPEN:
            require(not self.bus_open and args[:3] == (5, 0x66, 400), "unexpected I2C setup")
            self.bus_open = True
            return
        if offset == CLOSE:
            require(self.bus_open and self.transferred and args[0] == 5, "unexpected I2C close")
            self.bus_open = self.transferred = False
            self.operation = self.selector = None
            return

        require(self.bus_open and not self.transferred, "unexpected I2C call state")
        controller, reserved, pointer, length = args
        mode = int.from_bytes(self.cpu.mem_read(self.cpu.reg_read(UC_ARM_REG_SP), 4), "little")
        require((controller, reserved, mode) == (1, 0, 3), "unexpected I2C transfer arguments")
        fields = dict(simulated=True, controller=controller, address_7bit=0x33,
                      register=register, transport_call_offset=caller,
                      transport_target_offset=offset)
        prefix = register.to_bytes(3, "big") + b"\x01"
        if offset == SEND:
            require(length == (5 if helper == WRITE else 4) and self.selector is None,
                    "unexpected I2C send length or repeated selector")
            payload = self.cpu.mem_read(pointer, length)
            require(payload[:4] == prefix, "stock I2C payload has unexpected selector")
            if helper == WRITE:
                self.registers[register] = payload[4]
                self.event("i2c_write", site, helper, payload=payload.hex(), value=payload[4], **fields)
                self.transferred = True
            else:
                self.selector = (caller, payload.hex())
        else:
            require(helper == READ and self.selector is not None and length == 1,
                    "unexpected I2C receive")
            value = self.status.get(register, self.registers.get(register))
            require(value is not None, f"unmodeled I2C read at {register:#x}")
            self.cpu.mem_write(pointer, bytes((value,)))
            self.event("i2c_read", site, helper, selector_call_offset=self.selector[0],
                       selector_target_offset=SEND, payload=self.selector[1], value=value,
                       value_source="synthetic_status" if register in self.status else "write_readback",
                       **fields)
            self.transferred = True

    def run(self):
        self.cpu.reg_write(UC_ARM_REG_SP, STACK)
        self.cpu.reg_write(UC_ARM_REG_LR, RETURN | 1)
        self.cpu.emu_start((BASE + ENTRY) | 1, RETURN, count=10_000)
        require(self.cpu.reg_read(UC_ARM_REG_PC) == RETURN
                and self.cpu.reg_read(UC_ARM_REG_SP) == STACK and self.operation is None,
                "startup did not return cleanly")
        self.event("return", None, ENTRY)
        return self.events


def expected(filter_index, gain, balance, status):
    # Expected transcript from docs/codec.md and the stock disassembly.
    # Columns are call offset, operation, and arguments, all in hex.
    filter_write = ""
    if filter_index < 5:
        site = (0x3F42, 0x3F54, 0x3F66, 0x3F78, 0x3F8A)[filter_index]
        value = (0x02, 0x42, 0x82, 0xC2, 0x22)[filter_index]
        filter_write = f"{site:x} W 90000 {value:x}"
    return f"""
        4174 W b0000 1f
        417a D 19238 50
        4184 G 4df8 1 4 0
        418e G 8f88 1 4 1
        4198 G 8fc2 1 4 1
        419c E 3e86
        3e8e W 20052 02
        3e98 R f0000 {status[0xF0000]:x}
        3ea2 W f0010 e7
        3eac W 20000 f6
        3eb6 R 20000 f6
        3ebe W 1000c 04
        3ec6 W 40010 01
        3ece W 40011 00
        3ed6 W 40012 08
        3ede W 40013 00
        3ee6 W 40014 1f
        3eee W 40015 00
        3ef6 W 40016 3f
        3efe W 40017 00
        3f06 W 40018 0c
        3f0e W 40019 0a
        3f18 W 50000 00
        3f20 W 50001 00
        3f28 W 5000a 07
        3f30 W 5000b 0f
        {filter_write}
        3f92 W 90001 {max(0, balance - 12):x}
        3f9a W 90002 {max(0, 12 - balance):x}
        3fa2 W 90003 ac
        3faa W 90004 02
        3fb4 W b0000 1f
        3fba D 19238 50
        {"3fcc W 80000 31" if gain else "415c W 80000 10"}
        3fd6 W d0000 04
        3fde W d0001 00
        3fe8 R f0000 {status[0xF0000]:x}
        3ff0 R f0001 {status[0xF0001]:x}
        3ff8 W f0010 87
        4000 W f0011 07
        400a R f0000 {status[0xF0000]:x}
        4012 W 10006 04
        401a W 1000d 02
        4024 W 10010 99
        402e W 180000 45
        4036 W 10010 00
        4042 R 20000 f6
        4048 D 19214 64
        405a D 19214 64
        4064 W 20000 b6
        406c W 10010 99
        4076 W 80032 20
        407e R 20000 b6
        4084 D 19214 64
        4096 D 19214 64
        40a0 W 20000 a6
        40a6 D 19238 0a
        40ae W 80032 00
        40b6 W 10010 00
        41a6 G 4df8 1 4 0
        41b0 G 8f88 1 4 1
        41be G 8fc2 1 4 1
    """.strip().splitlines()


def verify(events, filter_index, gain, balance, status):
    require(events[0]["event"] == "enter" and events[0]["target_offset"] == ENTRY
            and events[-1]["event"] == "return", "missing startup entry or return")
    kinds = {"W": "i2c_write", "R": "i2c_read", "D": "delay", "G": "gpio", "E": "enter"}
    rows = [line.split() for line in expected(filter_index, gain, balance, status) if line.strip()]
    require(len(events) == len(rows) + 2, f"expected {len(rows) + 2} events, got {len(events)}")
    for event, (site, kind, *args) in zip(events[1:-1], rows):
        values = tuple(int(arg, 16) for arg in args)
        if kind in ("W", "R"):
            observed = (event.get("register"), event.get("value"))
            transport = (WRITE, 0x155BC, SEND) if kind == "W" else (READ, 0x15622, RECEIVE)
            require(tuple(event.get(key) for key in
                          ("target_offset", "transport_call_offset", "transport_target_offset"))
                    == transport, f"unexpected transport call for M0+{site}")
            if kind == "R":
                require(event.get("selector_call_offset") == 0x15614
                        and event.get("selector_target_offset") == SEND,
                        f"unexpected selector call for M0+{site}")
        elif kind == "G":
            observed = tuple(event.get(key) for key in ("target_offset", "bank", "pin", "value"))
        elif kind == "D":
            observed = (event.get("target_offset"), event.get("argument"))
        else:
            observed = (event.get("target_offset"),)
        require(event["call_offset"] == int(site, 16) and event["event"] == kinds[kind]
                and values == observed,
                f"expected M0+{site} {kind} {' '.join(args)}, got {event}")
    return dict(Counter(event["event"] for event in events))


def byte_arg(value):
    number = int(value, 0)
    if not 0 <= number <= 255:
        raise argparse.ArgumentTypeError("expected a byte in 0..255")
    return number


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("slot", type=Path, help="verified local Nano 1.6.0 slot-0.bin")
    parser.add_argument("--filter", type=byte_arg, default=0, help="raw settings byte +0x244")
    parser.add_argument("--gain", type=byte_arg, default=0, help="raw settings byte +0x245")
    parser.add_argument("--balance", type=byte_arg, default=12, help="raw settings byte +0x24d")
    parser.add_argument("--self-test", action="store_true",
                        help="check all filter branches, both gain branches and balance extremes")
    args = parser.parse_args()
    try:
        slot = read_slot(args.slot)
        cases = [(args.filter, args.gain, args.balance)]
        if args.self_test:
            cases = [(0, 0, 12), (1, 1, 0), (2, 0, 255), (3, 255, 11), (4, 1, 13), (255, 0, 12)]
        for index, settings in enumerate(cases):
            replay = Replay(slot, *settings)
            if index:
                replay.status.update({0xF0000: 0xA5, 0xF0001: 0x5A})
            events = replay.run()
            counts = verify(events, *settings, replay.status)
            if not args.self_test:
                run = dict(event="model", module="M0", offsets="integer bytes relative to M0",
                           slot_sha256=SLOT_SHA256, hardware_measured=False, simulated=True,
                           settings=dict(zip(("filter", "gain", "balance"), settings)),
                           status_replies={f"0x{reg:06x}": val for reg, val in replay.status.items()},
                           i2c="success with register readback",
                           stubs=["i2c_controller", "gpio", "delay", "logging"])
                for seq, event in enumerate([run, *events]):
                    print(json.dumps(dict(seq=seq, **event)))
                print(json.dumps(dict(seq=len(events) + 1, event="verified", counts=counts,
                                      hardware_measured=False)))
        if args.self_test:
            print(json.dumps(dict(event="self_test", result="passed", cases=len(cases),
                                  hardware_measured=False)))
    except (OSError, ValueError, UcError) as error:
        parser.exit(1, f"trace_startup: {error}\n")


if __name__ == "__main__":
    main()
