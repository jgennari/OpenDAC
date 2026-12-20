"""Read a coherent framebuffer from a Live session."""

import struct

from live_verify import check


def mirror(live, oled_healthy, *, after=None):
    for _ in range(128):
        revision = live.status(oled_healthy)
        if revision != after:
            break
    else:
        raise ValueError(f"mirror did not advance past revision {after}")

    pixels = bytearray()
    for index in range(16):
        page = live.exchange(3, 0x83, bytes((index,)))
        check(struct.unpack_from("<IB", page) == (revision, index) and not any(page[37:]),
              f"incoherent mirror page {index} at revision {revision}")
        pixels.extend(page[5:37])
    check(live.status(oled_healthy) == revision, "mirror revision changed during read")
    return revision, bytes(pixels)
