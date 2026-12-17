"""Decode the S probe, using a standard USB string request only."""

import json

# Candidate direct BL sites from stock_rails.py. Overlays share addresses.
SITES = {
    0x30554E4: "M0+54e4", 0x3055502: "M0+5502", 0x306411C: "M0+1411c",
    0x30661C6: "M0+161c6", 0x306632A: "M0+1632a",
    0x3069B0C: "M0+19b0c", 0x3069B2A: "M0+19b2a",
    0x3079518: "M5+130", 0x307ACFE: "M11+6b2", 0x30798E8: "M22+500",
    0x30799FA: "M22+612", 0x30827E4: "M33+23a4", 0x3083414: "M33+2fd4",
}


def decode(raw):
    if len(raw) != 20 or raw[:4] != b'\x14\x03S\0':
        raise ValueError("expected S probe")
    words = [ord(c) for c in raw[4:].decode("utf-16le")]
    if words == [45] * 8:
        return dict(raw=raw.hex(), armed=False)
    walk, power = [v - 0xE000 for v in words[-2:]]
    if not (0 <= walk <= 255 and 0 <= power <= 255):
        raise ValueError("invalid counters")
    edges = []
    for i, pin in [(0, "GPIO1.4"), (3, "GPIO2.2")]:
        if words[i:i+3] == [45] * 3:
            continue
        lo, hi, flags = [v - 0xE000 for v in words[i:i+3]]
        if not (0 <= lo < 1024 and lo & 1 and 0 <= hi < 1024 and 0 <= flags < 96):
            raise ValueError("invalid latch capture")
        lr = 0x03000000 | hi << 10 | lo
        edges.append(dict(pin=pin, first=bool(flags & 4), lr=hex(lr),
                          candidate=SITES.get(lr - 5), usb_started=bool(flags & 8),
                          power_helper_started=bool(flags & 16), write_errors=flags >> 5,
                          pads={"GPIO1.4": flags & 1, "GPIO2.2": (flags >> 1) & 1}))
    if edges and sum(e["first"] for e in edges) != 1:
        raise ValueError("ambiguous order")
    return dict(raw=raw.hex(), armed=True, walks=walk, power_calls=power,
                edges=sorted(edges, key=lambda e: not e["first"]))


if __name__ == "__main__":
    from read_capture import descriptor
    print(json.dumps(decode(descriptor()), indent=2))
