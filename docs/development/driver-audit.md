# Research cleanup

The seven Thumb assembly fragments in [history/research](../history/research)
belong to retired stock-firmware probes and overlays. The [offline trace](../history/stock-trace.md),
[USB captures](../history/usb-capture.md), and [hybrid PCM experiment](../history/hybrid-pcm.md)
explain their use and record the observations. The current board build has
no references to those fragments. The [DAC queue model](../../board/research/dac_size.rs)
still runs in host CI, and the [codec trace example](../../board/examples/codec_trace.rs)
still checks modeled codec transactions.

## Host checks

```sh
cargo test --offline --locked --release -p opendac-board --test fat_library -- --nocapture --test-threads=1
cargo run --offline --locked --release -p opendac-board --example decoder_benchmark -- /path/to/stereo-48k-pcm16.wav
cargo test --offline --locked -p opendac-board --example codec_trace
./scripts/dac-size.sh
```

The FAT tests use generated, fragmented FAT32 media and check sector
counts, browsing, first PCM, seeking, and cycle handling. The WAV example
uses the board reader and prints INFO tags, decoded frames, and the median of
seven in-memory decode passes. Supply a stereo 48 kHz PCM16 WAV. The timer
includes reader setup and excludes loading the file and parsing its tags.
These are host measurements. The earlier Thumb layout and Symphonia
comparisons are recorded in the [Phase 5 budget](../history/player-budget.md).
Linked emulator checks and physical bench evidence are documented separately
in the [build map](../build-map.md).

## Module boundaries

- [Media](../../board/src/bin/player/media.rs) connects the SD bus, FAT mount,
  scratch arena and track admission to the player and output. Splitting out
  its hardware adapters would cross the shared card lifetime and scratch
  layout. The existing queue, PCM, and MP3 modules already own distinct
  parts of that path.
- [FAT](../../board/src/fat.rs) owns the volume layout, sector cache and
  directory traversal. The `long_name` and `stream` modules cover name
  decoding and detached file streaming.
- [Library player](../../board/src/library/player.rs) owns browsing, catalog
  work scheduling, and transport state. Folder navigation and the compact
  catalog representation already have submodules. Catalog and playback
  share the volume and cursor scheduling through `Player`.
- [Display](../../src/ui/display.rs) packs the framebuffer and renders views.
  The [font module](../../src/ui/display/font.rs) keeps the glyph table and
  its exhaustive packing test together.
- [Player](../../board/src/bin/player.rs) wires boot, hardware input, USB, and the
  foreground service loop. Device ordering spans those responsibilities.

## Firmware feature audit

`audio-engine-output-irq` selects the active player for both the public
152 KiB Virtual Nano image and the private 192 KiB physical bench image.
Both use the IRQ transport, Core B FLAC/MP3 decode, and Core A WAV and
output service. `OPENDAC_VIRTUAL_NANO_IRQ` selects the Virtual Nano linker
layout and target-specific behavior. `bench-gain` builds on the IRQ
feature and adds private gain and digital-only route controls. The build
entry points and layout checks are listed in the [build map](../build-map.md)
and [bench build guide](../firmware/hardware-player-build.md).

Standalone `player` still compiles the non-IRQ target path. It runs
foreground PCM and local FLAC/MP3 decode, with different SD and USB
polling. CI exercises `player` alone for SD, FLAC, MP3, and USB host
checks, and the [board lint script](../../scripts/lint-board.sh) checks both
Thumb configurations. Host rendering of the menu also uses `player`.
Release packaging takes the linked IRQ image. Some helpers used by the
foreground player also serve the active signal tools, and shared USB
personality code serves both configurations. Removing the non-IRQ path
would require migrating its test and build callers, checking each shared
helper, and requalifying the linked player, USB transitions, and bench-gain
behavior. The [archived audio-engine profiles](../firmware/audio-engine.md) and earlier
bench images remain historical evidence.
