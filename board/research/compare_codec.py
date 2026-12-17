"""Compare synthetic Nano 1.6.0 and independent Rust transactions, offline."""
import argparse
from itertools import product, zip_longest
import json
from pathlib import Path
import subprocess

from stock_reference import FAULTS, reference
from trace_startup import SLOT_SHA256, expected, read_slot

POWER, MUTE, STATUS, MASK = 0x20000, 0x90003, 0xF0000, 0xF0010
DEFAULT = (0, 0, 12)


def compare(label, wanted, actual):
    for index, (left, right) in enumerate(zip_longest(wanted, actual)):
        if left != right:
            raise ValueError(f"{label} operation {index}: expected {left}, got {right}")


def stock_contract(settings):
    """Extend the startup disassembly contract with the active M33 path."""
    rows = []
    for line in expected(*settings, {STATUS: 0, STATUS + 1: 0}):
        if not line.strip():
            continue
        _, kind, *fields = line.split()
        args = [int(x, 16) for x in fields]
        if kind == "R":
            rows.extend([["select", args[0], 0], ["receive", *args, 0]])
        elif kind == "W":
            rows.append(["write", *args, 0])
        elif kind != "E":
            rows.append([{"G": "gpio", "D": "delay"}[kind], *args])
    return rows + [
        ["write", MASK, 0, 0], ["write", POWER, 0x10, 0],
        ["write", STATUS, 255, 0], ["write", POWER, 0x40, 0],
        ["dispatch", 241, 1], ["cleanup", 0x19952],
        ["gpio", 0x4DF8, 2, 2, 0], ["gpio", 0x8F88, 2, 2, 1],
        ["gpio", 0x8FC2, 2, 2, 0],
        *[["cleanup", off] for off in (0x1B010, 0x1A41C, 0x973A, 0x9690, 0x218C6,
                                       0x1A41C, 0x973A, 0x9690, 0x218C6, 0x21570)],
    ]


def native_contract(stock):
    """Translate a validated stock run into the stricter muted driver contract."""
    writes = [(row[1], row[2]) for row in stock if row[0] == "write"]
    values = dict(writes)
    rows = [["requested", values[0x80000], values[0x90001], values[0x90002]]]

    def actions(*names):
        rows.extend([name] for name in names)

    def read(reg, value):
        rows.extend([["select", reg, 0], ["receive", reg, value, 0]])

    def write(reg, value):
        rows.append(["write", reg, value, 0])

    def checked(reg, value):
        write(reg, value)
        read(reg, value)

    def wait(us):
        rows.append(["wait_us", us])

    def identify():
        read(0x10000, 0x43)
        read(0x10001, 0x13)
        read(0x10002, 0x10)

    # Replace raw GPIO and delay requests with verified rail actions.
    actions("IsolateOutput", "VerifyCoreSuppliesOff", "AssertReset",
            "MeasureExternalImpedanceOhms", "SetVp(true)", "SetCoreSupplies(true)")
    wait(1000)
    actions("ReleaseReset")
    wait(1500)
    identify()
    read(POWER, 0xFE)
    read(MUTE, 0xA8)
    checked(MUTE, 0xAB)
    read(0xB0000, 0x1E)
    checked(0xB0000, values[0xB0000])
    wait(8000)
    actions("MeasureExternalImpedanceOhms", "SetExternalSupplies(true)",
            "MeasureExternalMillivolts")
    read(POWER, 0xFE)

    # Clock-ready before source selection. Verify every format write.
    actions("verify_isolated")
    read(POWER, 0xFE)
    read(MUTE, 0xAB)
    read(STATUS, 0)
    masks = [v for r, v in writes if r == MASK]
    powers = [v for r, v in writes if r == POWER]
    checked(MASK, masks[0])
    checked(0x20052, values[0x20052])
    checked(POWER, powers[0])
    read(STATUS, 16)
    write(0x10006, values[0x10006])
    wait(150)
    read(0x10006, values[0x10006])
    first = writes.index((0x1000C, 4))
    for reg, value in writes[first:first + 15]:
        checked(reg, value)
    checked(0x1000B, 2)
    checked(0x1000D, values[0x1000D])
    if 0x90000 in values:
        checked(0x90000, values[0x90000])
    checked(0x80000, 0x10)
    checked(MASK, masks[1])
    checked(MASK + 1, 0)
    read(STATUS + 1, 0)
    read(MUTE, 0xAB)
    read(POWER, powers[0])
    checked(POWER, powers[1])

    # Fixed diagnostic attenuation instead of applying the requested levels.
    read(MUTE, 0xAB)
    read(POWER, powers[1])
    for operation in (write, read):
        operation(0x90001, 0x78)
        operation(0x90002, 0x78)
    read(MUTE, 0xAB)
    read(POWER, powers[1])
    actions("verify_isolated", "verify_clocks")
    identify()
    read(0xB0000, values[0xB0000])
    read(MUTE, 0xAB)
    read(0x80000, 0x10)
    read(0x90001, 0x78)
    read(0x90002, 0x78)
    read(POWER, powers[1])
    actions("verify_external")
    read(STATUS, 0)
    write(0x10010, 0x99)
    write(0x80032, 0x20)
    read(MUTE, 0xAB)
    read(POWER, powers[1])
    checked(POWER, powers[2])
    wait(12000)
    write(0x80032, 0)
    write(0x10010, 0)
    read(POWER, powers[2])
    read(MUTE, 0xAB)
    read(STATUS, 0)

    # Check the two executors independently from identical live snapshots.
    for rails in (False, True):
        if rails:
            actions("rail_shutdown", "IsolateOutput")
        else:
            actions("pcm_shutdown", "verify_isolated")
        identify()
        if rails:
            read(0xB0000, 0x1F)
        read(POWER, powers[2])
        write(0x10010, 0x99)
        write(0x80046, 0x21)
        read(MUTE, 0xAB)
        checked(MUTE, 0xAB)
        wait(150000)
        read(MASK, masks[1])
        checked(MASK, masks[1] & ~1)
        read(STATUS, 0)
        read(STATUS, 0)
        read(MUTE, 0xAB)
        read(POWER, powers[2])
        hp_down = powers[2] | powers[3]
        checked(POWER, hp_down)
        wait(8000)
        read(STATUS, 0)
        wait(1000)
        read(STATUS, 0)
        wait(1000)
        read(STATUS, 1)
        read(POWER, hp_down)
        checked(POWER, hp_down | powers[4])
        checked(MASK, masks[1])
    actions("SetExternalSupplies(false)", "MeasureExternalImpedanceOhms")
    checked(0xB0000, 0x1C)
    write(0x80046, 0x20)
    write(0x10010, 0)
    actions("AssertReset", "SetCoreSupplies(false)", "SetVp(false)", "off")
    return rows


def inject(rows, fault, native):
    if fault == "none":
        return rows
    if fault == "shutdown" and native:
        # The same ASP power-down fault occurs once in each independent run.
        result = rows[:rows.index(["pcm_shutdown"])]
        for marker in ("pcm_shutdown", "rail_shutdown"):
            start = rows.index([marker])
            end = rows.index(["write", POWER, 0xF6, 0], start)
            result.extend(rows[start:end])
            result.append(["write", POWER, 0xF6, 1])
        return result + [["fault"]]

    if fault == "shutdown":
        index = rows.index(["write", POWER, 0x40, 0])
    else:
        index = next(i for i, row in enumerate(rows) if row[0] == fault)
    failed = [*rows[index][:-1], 1]
    if fault == "receive":
        failed[2] = 0  # No byte returned.
    tail = [["fault"]] if native else rows[index + 1:]
    return rows[:index] + [failed] + tail


def run_native(exe, settings, fault):
    lines = subprocess.check_output([exe, *map(str, settings), fault], text=True).splitlines()
    return [[op, *map(int, args)] for op, *args in map(str.split, lines)]


def mismatch_test(rows):
    index = rows.index(["write", 0x40010, 1, 0])
    bad = rows.copy()
    bad[index] = ["write", 0x40010, 0, 0]
    try:
        compare("Rust", rows, bad)
    except ValueError as error:
        if str(error).startswith(f"Rust operation {index}:"):
            print("Deliberate mismatch detected:", error)
            return
        raise
    raise ValueError("format mismatch escaped comparison")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("slot", type=Path)
    parser.add_argument("exe", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--matrix", action="store_true")
    args = parser.parse_args()
    slot = read_slot(args.slot)
    cases = [DEFAULT]
    if args.matrix:
        cases.extend(s for s in product(range(6), (0, 1), (0, 12, 24)) if s != DEFAULT)
    with args.output.open("w") as out:
        for settings in cases:
            for fault in FAULTS if args.matrix else ("none",):
                label = f"{settings} {fault}"
                stock = reference(slot, settings, fault)
                compare(label + " stock", inject(stock_contract(settings), fault, False), stock)
                native = run_native(args.exe, settings, fault)
                contract = inject(native_contract(stock), fault, True)
                compare(label + " Rust", contract, native)
                if settings == DEFAULT and fault == "none":
                    print(f"Default: {len(stock)} stock, {len(native)} Rust operations")
                    mismatch_test(native)
                print(json.dumps(dict(settings=settings, fault=fault, simulated=True,
                                      # Register masks used to interpret the raw bytes.
                                      masks=dict(pdn_hp=0x10, pdn_asp=0x40, pcm_mute=3,
                                                 pdn_done=1, clock_errors=0x0A, xtal_ready=16,
                                                 id_low=0xF0, hp_gain_bypass=0x2D),
                                      slot_sha256=SLOT_SHA256, delay="raw stock argument",
                                      wait_us="simulated minimum", stock=stock, native=native)), file=out)
    print(f"Passed {len(cases)} settings and {4 * len(cases) if args.matrix else 0} fault cases")


if __name__ == "__main__":
    main()
