"""USB string identities accepted during the Live firmware migration."""

LIVE_IDENTITIES = (
    ("OpenDAC", "OpenDAC Live"),
    ("EchoLab", "EchoLab Live"),
)


def has_live_descriptors(image):
    def descriptor(value):
        encoded = value.encode("utf-16le")
        return bytes((len(encoded) + 2, 3)) + encoded

    manufacturers = [name for name, _ in LIVE_IDENTITIES if descriptor(name) in image]
    products = [name for _, name in LIVE_IDENTITIES if descriptor(name) in image]
    return len(manufacturers) == len(products) == 1 and (manufacturers[0], products[0]) in LIVE_IDENTITIES
