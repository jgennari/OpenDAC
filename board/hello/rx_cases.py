"""Independent CS43131 control transcript for the muted receiver diagnostic."""
from load_verify import MUTE


def cases():
    def put(reg, byte):
        return (reg, (byte,))

    def checked(reg, byte):
        return (put(reg, byte), (reg, byte))

    start = MUTE + ((0x010006, 6), (0x0F0010, 255), (0x0F0011, 248),
                    (0x01000D, 3), (0x0F0000, 0), put(0x0F0010, 231),
                    put(0x020052, 2), put(0x020000, 246))
    clock = start + ((0x0F0000, 16),) + checked(0x010006, 4) + ((0x020000, 246),)
    fmt = ((0x01000C, 4), (0x040010, 1), (0x040011, 0), (0x040012, 8),
           (0x040013, 0), (0x040014, 39), (0x040015, 0), (0x040016, 79),
           (0x040017, 0), (0x040018, 12), (0x040019, 10), (0x050000, 0),
           (0x050001, 0), (0x05000A, 7), (0x05000B, 15), (0x01000B, 2),
           (0x01000D, 2), (0x0F0011, 0))
    setup = clock + tuple(op for pair in fmt for op in checked(*pair))
    armed = setup + ((0x090003, 171), (0x020000, 246), (0x0F0001, 0))
    enabled = armed + checked(0x020000, 182) + ((0x0F0001, 8),)
    off = (checked(0x020000, 246) + checked(0x01000D, 3)
           + (put(0x0F0011, 248),) + checked(0x010006, 6)
           + checked(0x020000, 254) + (put(0x0F0010, 255), (0x090003, 171)))
    for name, flags in [('clock contrast', (8, 0, 0, 8)), ('clock lost', (8, 8, 8, 8)),
                        ('framing error', (8, 0x50, 0x60, 8)),
                        ('hardware early clock', (0, 0x50, 0x50, 0x50)),
                        ('early clock', (0, 0x50, 0, 0)), ('no flags', (0, 0, 0, 0))]:
        ops = enabled[:-1] + tuple((0x0F0001, byte) for byte in flags) + off
        yield name, 0, ops, flags, None
    yield 'no mute', 12, MUTE[:-1] + ((0x090003, 168),), (), None
    yield 'XTAL error', 15, start + ((0x0F0000, 8),) + off, (), None
    yield 'format mismatch', 23, clock + (put(0x01000C, 4), (0x01000C, 5)) + off, (), None
    yield 'mute lost', 24, setup + ((0x090003, 168),) + off, (), None
    yield 'power mismatch', 25, armed + (put(0x020000, 182), (0x020000, 246)) + off, (), None
    yield 'mux', 31, enabled + off, (), 'mux'
    yield 'busy', 32, enabled + off, (), 'busy'
    yield 'unexpected source', 22, MUTE + ((0x010006, 4),), (), None
    loss = enabled + ((0x0F0001, 0), (0x0F0001, 0), (0x0F0001, 8))
    yield 'cleanup mute mismatch', 26, loss + off[:-1] + ((0x090003, 168),), (), None
