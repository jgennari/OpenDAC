"""Verify the digital-only boot default and idle codec-output IRQ selector."""

import argparse
from pathlib import Path

from live_engine_irq_verify import CODEC_IRQ, IrqBoard, add_profile_argument
from live_engine_verify import engine_thread_bounds
from live_flac_verify import ENCODED
from live_native_verify import DIGITAL, linked_mirror
from live_verify import PLAYER_PROFILE, Live, check, load_image
from live_wav_verify import DAC_ID


def verify(elf, profile=PLAYER_PROFILE):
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
    check(live.exchange(0x15, 0x95, b"\xff") == DIGITAL, "expected digital-only boot")
    check(live.exchange(0x15, 0x95, b"\x02") == CODEC_IRQ
          and live.exchange(0x15, 0x95, b"\xff") == CODEC_IRQ,
          "codec-output IRQ mode selection failed")
    check(live.exchange(0x15, 0x95, b"\x01") == DIGITAL, "digital-only restore failed")
    print(f"PASS: digital-only boot and codec-output IRQ selection. {board.stack.report()}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path, help="linked audio-engine-output-irq ELF")
    add_profile_argument(parser)
    args = parser.parse_args()
    verify(args.elf, args.profile)
