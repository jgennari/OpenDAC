"""Verify the codec load test, wake cleanup, and OLED report offline."""

import id_verify


# The load test starts with the same ID, baseline, mute write, and readback
# as the standalone DAC mute diagnostic.
MUTE_VALUES = (
    0x43, 0x13, 0x10,
    0xFE, 0x78, 0x78, 0xA8,
    (0xAB,),
    0xFE, 0x78, 0x78, 0xAB,
)
MUTE = tuple(zip(id_verify.MUTE_SELECTORS, MUTE_VALUES, strict=True))
