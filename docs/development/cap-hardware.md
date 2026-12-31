# Beyond the 224 KiB player on a dev Nano

One Nano booted a **224 KiB player plus a 96 KiB second module** over
two USB-powered Loader restarts. Core A executed 48 KiB of that module
after relocation. The player still has its original address range.
The extra space comes from reusing RAM at different times.

## Digital bench check

The private CAP1 build at `210bb01` passed the host suite. The repeat
browser WAV check took 1,846.9 ms against a 1,500 ms limit on the first
verification run. All 18 checks passed on the unchanged rerun. The standard
verifier covers the base player only and rejects an extra descriptor.
A separate private replay checked the exact extended slot with both
[saved Loader fixtures](cap-loader.md) before installation. It read 643
sectors including 192 for the second module.

With the jack empty and other HID clients closed, we backed up both slots,
confirmed Loader round-trip access, changed only the primary slot and
compared both full readbacks with the expected images. The installed
primary was the pinned v0.2.7 build, distinct from the v0.7.0 size baseline.

1. Before mounting media, CAP1 mode 4 compared every word starting at
   `0x03024000` against 48 KiB of fixed Thumb code followed by 48 KiB of
   indexed data. Both boots returned 98,304 matched bytes.
2. After Loader handoff the probe copied the code into
   `[0x03044000, 0x03050000)`. Mode 3 verified all 12,288 words after
   a delay. This range overlaps the Loader before handoff.
3. Mode 2 rechecked the code and ran all 24,576 instructions twice.
   Inputs `(0x12345678, 7)` and `(0xabcd1234, 13)` returned
   `0x1a2b3c09` and `0xa2469579`, matching independent host calculations.
   The same checks passed on the No Card screen and after returning Home.
   No host-supplied instructions or addresses were accepted.

After rollback both complete slots compared byte for byte with their
pre-test backups. The original player reconnected over USB with the same
firmware proof and DAC response and reported idle. The stock secondary
remained untouched.

## What this buys

The [guarded split decoder](cap-core.md#guarded-staging-experiment) needs
39,380 bytes of the 49,152-byte range, leaving 9,772 bytes. Moving it
before the catalog mounts lets the library reuse its full allocation.
In the simulator this gave Core A **40,652 usable bytes** versus
[4,044 today](opt-player.md) with the same reserve. Packing the decoder
back into the primary costs more space than the unified player.

The physical test used a fixed function on Core A. The real decoder ran
on simulated Core B only. A warm reset can retain SRAM. Qualify the actual
pair on battery cold boot, with mounted media, remounts, playback and
Loader recovery before counting this RAM in the shipping budget. Generate
the pair together and verify both modules and their destinations in the
packager. No analog measurements were made.
