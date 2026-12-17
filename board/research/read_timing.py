"""Read the T (timing) or P (added DAC status samples) USB product."""

import json
from struct import unpack


def decode(raw):
    if len(raw) != 20 or raw[:4] not in (b'\x14\x03T\0', b'\x14\x03P\0'):
        raise ValueError("expected the timing or PDN_DONE probe")
    result = dict(raw=raw.hex(), probe=chr(raw[2]))
    if raw[4:] == b'-\0' * 8:
        return dict(result, state="empty")
    words = [x - 0x4000 for x in unpack("<8H", raw[4:])]
    meta, before, after, tail, lo2, hi2, lo1, hi1 = words
    if any(not 0 <= x < 4096 for x in (meta, lo2, hi2, lo1, hi1)) or not 0 <= tail < 16384:
        raise ValueError("incomplete timer capture")
    mhz = meta & 255
    t2, t1 = lo2 + (hi2 << 12), lo1 + (hi1 << 12)
    if meta & 0x300:
        raise ValueError("stock DAC write error")
    if raw[2] == ord("P"):
        if not (0 <= before <= 255 and 0 <= after <= 255):
            raise ValueError("missing status or transfer failure")
        result.update(status_before=f"{before:02X}", status_after=f"{after:02X}",
                      fresh_done=not (before & 1) and bool(after & 1))
    if not mhz or meta >> 8 or not 0 < tail * 64 <= t2 < t1:
        if result["probe"] == "P":
            return dict(result, state="status_only", clock_changed=bool(meta & 0x800),
                        overflow=bool(meta & 0x400), timing_fields=words[3:])
        raise ValueError(f"invalid clock, rollover or order: {words}")
    result.update(state="complete", cached_mhz=mhz, gpio2_cycles=t2, gpio1_cycles=t1,
                  gpio2_us=round(t2/mhz, 3), gpio1_us=round(t1/mhz, 3),
                  gap_us=round((t1-t2)/mhz, 3))
    # Before 0x40 only 14 bits of cycles/64 fit. Do not infer the high bits.
    if t2 < 1 << 20:
        result["before_40_us"] = [round(x/mhz, 3) for x in (tail*64, tail*64+63)]
    return result


if __name__ == "__main__":
    from read_capture import descriptor
    raw = descriptor()
    print(json.dumps(decode(raw), indent=2))
