"""Verify the configured boot route and idle codec-output IRQ selector."""

import argparse
from pathlib import Path

from ack_verify import CODEC_DATA
from live_engine_irq_verify import CODEC_IRQ, CODEC_IRQ_REJECTED, IrqBoard, add_profile_argument
from live_engine_verify import engine_thread_bounds
from live_flac_verify import ENCODED
from live_native_verify import DIGITAL, linked_mirror, status
from live_verify import PLAYER_PROFILE, Live, check, load_image
from live_wav_verify import DAC_ID
from wake_verify import MUTE_DATA


def verify(elf, profile=PLAYER_PROFILE, *, legacy_routes=False, qualified_boot=False, bench_gain=False):
    bounds = engine_thread_bounds(elf)
    check(bounds is not None, "expected the IRQ player with a separate process stack")
    image = load_image(elf, profile=profile)
    board = IrqBoard(image, linked_mirror(elf), ENCODED, "PULSE", None, bounds,
                     None, cal_cpi=2, paced_sd=False)
    board.wait(lambda: board.menu_started, "linked ARM Reset", steps=1, instructions=16_000_000)
    check(board.psp_selected, "IRQ player did not boot on its process stack")
    board.phase = "USB output profile"
    board.enumerate()
    live = Live(board, dac_id=DAC_ID, audio=True)
    standard = not (legacy_routes or qualified_boot or bench_gain)
    expected = CODEC_IRQ if standard or qualified_boot else DIGITAL

    def check_idle(route):
        check(live.exchange(0x15, 0x95, b"\xff") == route, "unexpected idle output route")
        check(status(live) == (0,) * 14 and not board.running and not board.arms
              and not board.rx.values[CODEC_DATA] & 4 and not board.rx.values[MUTE_DATA] & 16
              and not board.codec.events, "selected route activated the idle output")

    check_idle(expected)
    board.enumerate()
    check_idle(expected)
    check(live.exchange(0x15, 0x95, b"\x02") == CODEC_IRQ, "codec-output IRQ mode selection failed")
    check_idle(CODEC_IRQ)
    if standard:
        for route in (1, 0):
            check(live.exchange(0x15, 0x95, bytes((route,))) == CODEC_IRQ_REJECTED,
                  f"idle route {route} was not rejected")
            check_idle(CODEC_IRQ)
    else:
        check(live.exchange(0x15, 0x95, b"\x00") == b"NTC1\x00\x00" + bytes(54),
              "direct mode selection failed")
        check_idle(b"NTC1\x00\x00" + bytes(54))
        check(live.exchange(0x15, 0x95, b"\x01") == DIGITAL, "digital-only restore failed")
        check_idle(DIGITAL)
    print(f"PASS: idle route {expected[4]} after boot and USB reset, idle route requests. "
          f"{board.stack.report()}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path, help="linked audio-engine-output-irq ELF")
    add_profile_argument(parser)
    variants = parser.add_mutually_exclusive_group()
    variants.add_argument("--legacy-routes", action="store_true",
                          help="expect an archived IRQ build with idle route changes")
    variants.add_argument("--qualified-boot", action="store_true",
                          help="expect an archived qualification build that boots in route 2")
    variants.add_argument("--bench-gain", action="store_true", help="expect the private bench image")
    args = parser.parse_args()
    verify(args.elf, args.profile, legacy_routes=args.legacy_routes,
           qualified_boot=args.qualified_boot, bench_gain=args.bench_gain)
