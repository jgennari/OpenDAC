# Hybrid PCM sine prototype

Approach 2 keeps the stock 1.6.0 image layout and replaces sample generation
at two stock PCM buffer routes. The checker builds six Thumb overlay
fragments, applies them to an in-memory copy of the pinned slot, and runs
local Unicorn replays. The stock backup and fixture files are read-only
inputs. Assembly goes from Clang to a pipe, and the checker emits text.

## Reproduce

From the repository root, with the existing board Python virtual environment,
Clang with ARM target support, and both decoded loader fixtures in
`target/ref`:

```sh
PYTHONPATH=target/ref target/board-venv/bin/python -B \
  board/research/hybrid_pcm.py "$(cat target/usb/backup-path)/slot-0.bin"
```

The positional argument must match the installed 1.6.0 SHA-256 recorded
by [`nano.reference`](../board/image/nano.py). The local
`target/usb/scope2check.py` supplied the square-wave hook locations, width
dispatch and synthetic call setups. The sine checker uses those locations
without invoking the square-wave script. [Implementation](../board/research/hybrid_pcm.py)

## PCM replacement

Offsets below are relative to the stock startup module loaded at
`0x03050000`, which starts at slot offset `0xF8C`.

| Route | Stock entry | Overlay behavior | Replay stop |
| --- | --- | --- | --- |
| Direct conversion | `0x194E8` | Widths 16, 24 and 32 take the stock 16-bit path. The replacement at `0x19506` writes a signed 32-bit word per channel and leaves the stock loop tail and count update in place. The sine table occupies the first 32 bytes of the retired 24-bit conversion body at `0x19520`. | Function return |
| Inline conversion | `0x198BE` | The existing width checks send 16, 24 and 32 through the same loop at `0x198E2`. The loop restores the stock count pointer and rejoins at `0x1990E`. | `0x19914`, before the next stock call |

Both loops derive the frame index by dividing the descending word index by
two. At increasing buffer addresses, frame `i` contains two identical words,
each equal to `round(127 × sin(2π × (i mod 32) / 32)) << 17`. The signed
8-bit table fits inside the retired conversion code. The words have peak
magnitude `0x00FE0000`, about −42.2 dBFS on the signed 32-bit scale.
A 32-frame period corresponds to 1,500 Hz at 48 kHz and 1,378.125 Hz at
44.1 kHz. The prototype uses the stock stream's sample rate. [Thumb overlay](../board/research/hybrid_pcm.S)

### Phase continuity

Every nonempty buffer starts at phase zero. Consecutive buffers form a
continuous sampled sine when each preceding buffer has a frame count divisible
by 32, assuming the rate is unchanged and playback inserts or drops no frames.
The tested sizes 480, 512 and 1,024 meet that condition. After a 2,044-frame
buffer, the next sample of a continuous sine would be at phase index 28. This
prototype restarts at index zero, which can introduce clicks at the boundary.
An empty buffer emits zero samples.

To support arbitrary buffer lengths, a later design would need a phase
accumulator per stream, advanced by the number of frames actually queued in
playback order. A shared accumulator at these two hooks would require
establishing which route owns each emitted buffer and how the stock pipeline
orders, repeats or discards buffers. A hardware or full audio-pipeline trace
would be needed to establish those assumptions.

## Verification boundary

The checker runs 104 patched cases across both routes, zero through 4,096
frames, and widths 16, 24, 32 plus unsupported width 8. It checks every output
word, both buffer edges, the count and its neighboring bytes, the addresses,
sizes and order of writes, SP and LR, and preserved registers. Stock
comparisons check the applicable scratch registers at the two continuations.
The direct 24/32-bit cases inherit the stock 16-bit arm's caller-clobbered
register behavior. The inline arm's R3 holds the final generated sample,
which is phase zero because traversal ends at the first word.

Both decoded NandBoot2 fixtures replay the in-memory patched slot and reach
`PC=0x03058940` with `SP=VTOR=0x03004000`. The fixture files contain the
same pinned loader bytes. The replay verifies the loaded startup RX and uses
synthetic sector reads, stopping at the reset target before its first
instruction. The PCM replays exercise isolated routines with synthetic buffers
and configuration. Actual buffer scheduling, DMA, I²S packing, audio output,
and cycle timing remain unverified. [Loader replay](../board/image/loader_check.py)
