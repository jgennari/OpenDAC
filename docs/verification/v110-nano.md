# v1.1.0 split player bench check

On 2027-01-02 one USB-powered Echo Nano HW 1.0.0 ran the standard player
from clean commit `2bf568d14bee6bd3f137cd47b8e841f11b079bdd`. The audio jack
was empty. All 18 distribution checks passed before installation. The
11 MiB primary SHA-256 was
`b594a5573f1132bbe2eb6d8db167d03d24da8fc05741cfaa4e2e09a0d5aec007`.

The C262 Loader reported 983,040 sectors. Both full reads before writing
matched the saved v0.7.4 primary and original secondary. Only the primary
changed, with its header published last. Both full reads after writing
matched the intended pair, including another verification when the first
reset returned to Loader. The second reset reached USB Control. The
startup page and scratch proof matched. Codec IRQ route 2 was active.

## Digital observations

The SD test used one HID client to send Select and Back and collect the
raw diagnostic replies for offline analysis with the repository player
qualifier. The first 60-second capture was incomplete. Back woke the
screen and the final sample still reported playback. A further Back
stopped it. The repeat checked the phase after sending Back.

The repeat passed at 44.1 kHz with two active EQ sections. It recorded
218 advancing sample pairs and 2,136,960 credited frames before manual
stop. There were no DMA underflows, reported clips, missed deadlines,
first faults or cleanup errors. Worst decoder time was 294 µs, worst SD
read was 11,128 µs and minimum ready audio was 96,507 µs. Stop reported
the timed shutdown path. This does not confirm physical power-down timing.

| Stack | Measured peak (bytes) | Capacity (bytes) | Remaining (bytes) |
| --- | ---: | ---: | ---: |
| MSP | 112 | 4,096 | 3,984 |
| PSP | 7,216 | 8,192 | 976 |
| CAL | 3,320 | 8,192 | 4,872 |

The stock 60-second player qualifier monitored a Tools linear sweep
started by USB Control immediately before capture. The Nano credited
480,000 of 480,000 frames at 48 kHz and reached phase 4 with zero first
fault, underflows, renderer detail and cleanup error. The original host
parser rejected the [uninitialized PEQ snapshot](../development/0515-capture.md#peq1-wire-layout).
Host change `47e314d` recognized that exact payload. Replaying the
unchanged trace passed. A fresh 60-second physical capture also passed
with the same frame count and no reported DMA underflows. The sweep has no EQ session and its PRF1 timings,
deadline count and CAL watermark were unavailable. The reported MSP and
PSP peaks were 112 and 7,216 bytes.

In a separate 440 Hz Tools session, opposite pitch and volume steps were
sent in pairs. Pause held the count at 398,880 across a one-second
interval. Resume advanced to 455,040 before Stop. The final count was
456,960 with zero underflows and no first fault or cleanup error. Opening
the EQ overview and built-in preset list on the same boot returned valid
OLED frames. No preset was saved.

The Nano returned to Home on Player with playback stopped. The framebuffer
checksum matched the first Home check, uptime advanced from 5,399 to
440,745 ms and the final crash record was empty.

## Scope

This checks [resident code and the rebalanced companion](../development/split-slot.md#v110-bank-balance)
on one unit. The running player has no experimental slot reader. No
executable overlay was loaded on the physical Nano. The [overlay proof](../../experiments/slot-overlay/README.md)
still requires a qualified execution window and storage mapping.

Physical button input, 96 kHz and ten-section EQ stress, battery cold
start, early crash recovery, external wire timing and analog output remain
outside this check. See [RAM and recovery](https://github.com/jgennari/OpenDAC/issues/9)
and [digital timing](https://github.com/jgennari/OpenDAC/issues/10).
