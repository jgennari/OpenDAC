"""Generate local Thumb assembly for the recording-only Live experiment."""
from pathlib import Path
import sys

from driver_relocate import EXIT, SERVICES, relocate, stock


def assembly(slot):
    image, loc, _ = relocate(slot, b"")
    yield '.section .text.stock,"ax",%progbits'
    yield '.thumb'
    yield '.balign 4'
    # Byte emission preserves the alignment, literal pools and BL displacements
    # already checked by the relocation test. Replace each 2-byte trap with a
    # narrow branch to a separate ABI adapter, keeping the same offsets.
    end = loc[SERVICES[0]]
    labels = {loc[stock.ENTRY]: "stock_start", loc[EXIT]: "stock_stop"}
    for pos in range(0, end, 2):
        if pos in labels:
            name = labels[pos]
            yield f".global {name}\n.thumb_func\n{name}:"
        yield f".hword {int.from_bytes(image[pos:pos+2], 'little')}"
    for i, target in enumerate(SERVICES):
        stock.require(loc[target] == end + 2 * i, "noncontiguous traps")
        yield f"b.n .Lsvc{i}"
    for i in range(len(SERVICES)):
        yield f""".Lsvc{i}:
    push {{r0-r4, lr}}
    movs r0, #{i}
    b .Ldispatch"""
    yield """.Ldispatch:
    mov r1, sp
    bl stock_service
    add sp, #16
    pop {r4, pc}"""


if __name__ == "__main__":
    print("\n".join(assembly(stock.read_slot(Path(sys.argv[1])))))
