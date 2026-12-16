"""Verify the codec load test, wake cleanup, and OLED report offline."""

import subprocess

import id_verify
import wake_verify


# The load test starts with the same ID, baseline, mute write, and readback
# as the standalone DAC mute diagnostic.
MUTE_VALUES = (
    0x43, 0x13, 0x10,
    0xFE, 0x78, 0x78, 0xA8,
    (0xAB,),
    0xFE, 0x78, 0x78, 0xAB,
)
MUTE = tuple(zip(id_verify.MUTE_SELECTORS, MUTE_VALUES, strict=True))


def load_cases():
    baseline = MUTE + (
        (0x080000, 0x10), (0x0E0000, 0), (0x010006, 6),
        (0x0D0000, 4), (0x0F0010, 0xFF), (0x0F0013, 0xFF),
    )
    jack_check = baseline + ((0x0D0000, (0xC0,)),)
    configured = jack_check + ((0x0D0000, 0xC0),)
    start_xtal = configured + (
        (0x0D0001, 0x40), (0x0F0000, 0), (0x0F0010, (0xE7,)),
        (0x020052, (2,)), (0x020000, (0xF6,)),
    )
    ready = start_xtal + (
        (0x0F0000, 0), (0x0F0000, 0x10),
        (0x010006, (4,)), (0x010006, 4), (0x020000, 0xF6),
    )
    init_engine = ready + (
        (0x0D0001, 0x40), (0x0D0001, 0x40),
        (0x0F0003, 0), (0x0F0013, (0,)),
        (0x0E0000, (0,)), (0x0E0000, (0x80,)),
    )
    start_dc = init_engine + (
        (0x0F0003, 0), (0x0F0003, 1), (0x0E0000, (0x81,)),
    )
    result = (0x09, 0x01, 0xA6, 0x02)
    prepare_ac = start_dc + (
        (0x0F0003, 0), (0x0F0003, 4),
        (0x0E000D, result[0]), (0x0E000E, result[1]),
        (0x0E0003, (0xA8,)), (0x0E0004, (0,)),
    )
    start_ac = prepare_ac + (
        (0x0D0001, 0x40), (0x020000, 0xF6), (0x0E0000, (0x82,)),
    )
    measured = start_ac + (
        (0x0F0003, 0), (0x0F0003, 8),
        (0x0E0010, result[2]), (0x0E0011, result[3]), (0x0E0000, (0x80,)),
    )
    switch_clock = ((0x010006, (6,)),)
    restore_controls = ((0x0F0010, (0xFF,)), (0x0D0000, (4,)))
    shutdown = switch_clock + ((0x010006, 6), (0x020000, (0xFE,))) + restore_controls
    stop_engine = (
        (0x0E0000, (0,)), (0x0F0003, 0), (0x0F0003, 2), (0x0F0013, (0xFF,)),
    )
    stopped = shutdown + ((0x020000, 0xFE),)
    stop_active = stop_engine + stopped

    return (
        ("success", 0, measured + stop_active, result, {}, None),
        ("jack config", 14, jack_check + ((0x0D0000, 4),) + stopped, (), {}, None),
        ("unstable", 0xE6, ready + ((0x0D0001, 0x20), (0x0D0001, 0x40)) + stopped, (), {}, None),
        ("both bits", 0xEB, ready + ((0x0D0001, 0x40), (0x0D0001, 0x60)) + stopped, (), {}, None),
        ("HW 1.0.0 JACK 20 20 20", 0xD5, configured + ((0x0D0001, 0x20),)
         + ready[len(configured)+1:] + ((0x0D0001, 0x20), (0x0D0001, 0x20))
         + stopped, (), {}, None),
        ("neither jack bit", 0xC0, configured + ((0x0D0001, 0),) + ready[len(configured)+1:]
         + ((0x0D0001, 0), (0x0D0001, 0)) + stopped, (), {}, None),
        ("clock settles", 0, configured + ((0x0D0001, 0),) + measured[len(configured)+1:]
         + stop_active, result, {}, None),
        ("XTAL error", 15, start_xtal + ((0x0F0000, 0x18),) + stopped, (), {}, None),
        ("load engine init error", 16, init_engine + ((0x0F0003, 0x11),) + stop_active, (), {}, None),
        ("DC error", 17, start_dc + ((0x0F0003, 0x14),) + stop_active, (), {}, None),
        ("DC load out of range", 18,
         start_dc + ((0x0F0003, 4), (0x0E000D, 63), (0x0E000E, 0)) + stop_active, (), {}, None),
        ("power changed", 21,
         prepare_ac + ((0x0D0001, 0x40), (0x020000, 0xFE)) + stop_active, (), {}, None),
        ("jack removed before AC trigger", 0x91,
         prepare_ac + ((0x0D0001, 0x20),) + stop_active, (), {}, None),
        ("AC error", 19, start_ac + ((0x0F0003, 0x18),) + stop_active, (), {}, None),
        ("cleanup power readback", 20,
         measured + stop_engine + shutdown + ((0x020000, 0xF6),), (), {}, None),
        ("cleanup clock readback keeps XTAL powered", 20,
         measured + stop_engine + switch_clock + ((0x010006, 4),)
         + restore_controls + ((0x020000, 0xF6),), (), {}, None),
        ("wake cleanup overrides AC error", 9,
         start_ac + ((0x0F0003, 0x18),) + stop_active, (), {}, wake_verify.CODEC_DATA),
        ("codec preguard", 13, MUTE + ((0x080000, 0x18),), (), {}, None),
        ("wake preguard", 7, (), (), {wake_verify.CLOCK: wake_verify.GUARDS[wake_verify.CLOCK]}, None),
    )


def verify(image, host):
    frames = {}
    reverse_bits = bytes(int(f"{byte:08b}"[::-1], 2) for byte in range(256))
    for name, status, transactions, result, initial, cleanup_fault in load_cases():
        try:
            args = (status, *result)
            if args not in frames:
                frame = bytes.fromhex(subprocess.check_output([host, *map(str, args)], text=True))
                wake_verify.check(len(frame) == 512, "need a 512-byte host frame")
                frames[args] = frame[::-1].translate(reverse_bits)
            io = wake_verify.WakeRegisters(
                initial, probe=0 if transactions else None, cleanup_fault=cleanup_fault,
            )
            if transactions:
                selectors, values = zip(*transactions, strict=True)
                io.codec = id_verify.IdCodec(io, values, None, None, selectors)
            wake_verify.emulate(image, frames[args], io)
        except (subprocess.CalledProcessError, ValueError) as error:
            raise ValueError(f"Load tone {name} ({status}): {error}") from error
        print(f"Load tone {name} ({status}): GPIO sequence and 512 OLED frame bytes verified")
