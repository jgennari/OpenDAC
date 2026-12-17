"""Read the stock trace product descriptor without claiming the storage interface."""

import json
import re


def decode(raw):
    if len(raw) != 20 or raw[:2] != bytes([20, 3]):
        raise ValueError("expected the 20-byte product descriptor")
    name = raw[2:].decode("utf-16le")
    if name == "ET-------":
        return dict(product=name, state="empty")
    if not re.fullmatch(r"ET[01][0-3]{2}[0-2][0-9]{3}", name) or name[2] > name[5]:
        raise ValueError(f"unexpected or incomplete trace {name!r}")

    def pads(char):
        return {"GPIO1.4": int(char) & 1, "GPIO2.2": int(char) >> 1}

    return dict(product=name, state="captured", first_write_errors=int(name[2]),
                before_delay=pads(name[3]), before_init=pads(name[4]),
                final_write_errors=int(name[5]), cached_mhz=int(name[6:]))


def descriptor():
    import usb.core
    devices = list(usb.core.find(find_all=True, idVendor=0x071B, idProduct=0x3203))
    if len(devices) != 1 or devices[0].iProduct != 2:
        raise ValueError("expected one Nano in stock USB mode with product index 2")
    # Standard device-to-host GET_DESCRIPTOR, string index 2, English (US).
    raw = bytes(devices[0].ctrl_transfer(0x80, 6, 0x0302, 0x0409, 20, timeout=1500))
    return raw


def read():
    return decode(descriptor())


if __name__ == "__main__":
    print(json.dumps(read(), sort_keys=True))
