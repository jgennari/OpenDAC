"""Read the nine-code-unit Nano DAC trace directly from the USB descriptor."""

import json

SITES = (0x3E98, 0x3EB6, 0x3FE8, 0x3FF0, 0x400A, 0x4042, 0x407E)
REGS = (0xF0000, 0x20000, 0xF0000, 0xF0001, 0xF0000, 0x20000, 0x20000)
STAGES = ("before_callbacks", "after_callbacks", "after_gpio1_low", "after_gpio2_low")


def decode(raw):
    if len(raw) != 20 or raw[:4] != b'\x14\x03R\0':
        raise ValueError("expected the Nano readback probe")
    values = [ord(c) for c in raw[4:].decode("utf-16le")]
    reads = []
    for site, reg, value in zip(SITES, REGS, values[:7]):
        if value == 45:
            result = "missing"
        elif value == 0xE100:
            result = "transfer_error"
        elif 0xE000 <= value <= 0xE0FF:
            result = f"{value & 255:02X}"
        else:
            raise ValueError("invalid DAC field")
        reads.append(dict(site=f"{site:04x}", register=f"{reg:06X}", result=result))
    pads = {}
    if values[-1] != 45:
        if not 0xE000 <= values[-1] <= 0xE0FF:
            raise ValueError("incomplete teardown")
        for stage, shift in zip(STAGES, (6, 4, 2, 0)):
            pair = values[-1] >> shift
            pads[stage] = {"GPIO1.4": pair & 1, "GPIO2.2": (pair >> 1) & 1}
    return dict(raw=raw.hex(), reads=reads, teardown=pads)


if __name__ == "__main__":
    from read_capture import descriptor
    print(json.dumps(decode(descriptor()), indent=2))
