# v1.2.0 dynamic executable architecture

Branch `release/v1.2.0` starts at `2399f04`. The [physical baseline](../verification/v110-nano.md)
is `2bf568d`. The intervening changes affect reports and documentation.
Keep the verified standard slot available for recovery. The [memory guide](110-kernel.md),
[bank audit](110-banks.md) and [storage study](110-storage.md) describe the
starting assumptions. Record evidence and decisions below as they change.

## Integrated player

The [physical verification record](../verification/v120-nano.md) covers
17156f2. Low RX leaves 11,616 B before the proof page and 7,520 B above
the reserve. That is 608 B more growth space than v1.1.0. Extension use
rose 16 B from v1.1.0 to 44,948 B, leaving 4,204 B. CAL remains 45,128 B
per copy. The 16 KiB execution window reuses music memory only during Tools.
Neither module size nor the window adds to resident growth space.
Measure larger candidates before extending the store. Keep loads out
of continuous playback until a buffering strategy is qualified.

The standard 11 MiB image adds two fixed SIG1 extents at slot-relative
LBAs 4096 and 4128. The two boot descriptors and mirror stay in place.
The [packer](../../xtask/src/nano.rs) copies the ELF's nonallocated
.sig_store into this space. Its .sig_header supplies the emulator's
first sector. RX carries ODSIG120 followed by little-endian length and
CRC32 for each module. The [validator](../../src/signal_store.rs)
checks identity, lengths, offsets, state layout, CRC and zero fill.
Old images without the marker retain their zero-tail rule. Only install
a complete trusted build. CRC detects damage and provides no authenticity.

The [player loader](../../board/src/bin/player/dynamic.rs) runs after
music storage retirement and the arena proof. It checks the primary
header, reads only the selected image, verifies the destination and
retires SDMMC1 before calling init. Failed retirement blocks reuse.
Sine, square, triangle, saw and stereo checks use family 1. Noise,
sweeps and Bench Test use family 2. Code stays pinned through pause.
The synchronous foreground renderer calls back for service every
32 frames. IRQ, DMA, music, recovery and the USB stack stay resident.
Stop clears the 16 KiB window at 0x03018000 and 1 KiB of the retired
input area at 0x0301f400 including state and sector scratch.

Build using the [root instructions](../../README.md). The build recipe
runs the deterministic module links and ELF audit before linking the
player. Keep both extents within 16 KiB each. Changing the ABI requires
updating both callers, module tests, validator, packer and simulator.
Never count flash bytes as RAM savings. Compare pinned final links and
preserve the 4096 B low RX reserve. Use the following checks.

```sh
./scripts/signal-overlay.sh
./scripts/with-mp3-toolchain.sh ./scripts/build-dist.sh --verify --version v1.2.0
./scripts/slot-overlay.sh
NANO_RX=target/dist/firmware/player.bin cargo test --release -p opendac-sim --lib linked_tools_overlay -- --ignored
```

Virtual Nano starts with a firmware slot only. It exposes the synthetic
SDMMC1 card during LiveTools ownership so boot does not acquire an empty
music volume. Explicitly attached cards remain present across modes.
Use attach_emmc_raw to test absent or damaged stores without auto-seeding.

The linked test compares active SRAM with the card, checks erasure,
corrupts a sector after startup and requires silent rejection. The
standalone kernel tests use synthetic fixtures and must never be flashed.
USB Control diagnostic 0x26 with a zero body returns OVL1 and six u32
words for family, bytes, verified CRC, elapsed 48 MHz ticks modulo 2^24,
active flag and load error. A new playback session replaces the report.
Errors E1–E8 cover open, header, length, transfer, CRC, ABI, retirement
and init respectively. E0 indicates an unexpected state address.
On failure check the image pair and controller ownership before retry.
Never allow arbitrary module paths, entry addresses or media writes.

## Original outcome and boundaries

Open a real Signal Tools feature from the standard player using code fetched
on demand. Replace that code with a second independently linked module in
the same SRAM, then reopen the first. Preserve library state, settings,
playback controls, gapless audio, USB modes and recovery. A corrupted or
unavailable module must return a recoverable foreground error. The player
must still boot and reach Loader without a working overlay store.

Keep vectors, startup, validation, recovery, crash handling, scheduling,
storage ownership, IRQ/DMA paths and mandatory playback services resident.
Begin with stopped transitions. Defer eviction while audio or a peripheral
can still reference the outgoing module. Keep application state resident.
Use a versioned C ABI with fixed-width types, validated entry offsets,
explicit imports and no surviving pointers, callbacks or return addresses.
Link modules independently. Reject out-of-window segments, mutable globals,
unresolved imports, incompatible builds and ambiguous layout at build time.

## Investigation and delivery order

1. **Establish costs.** Rebuild and compare linked spans with the same
   toolchain. Attribute live signal code and constants, including shared
   functions and inlining. Measure the first two candidates and their
   coexistence with every other mode. Track resident RX, permanent extension,
   retained CAL, execution copy, stack peaks and work arenas separately.
   Preserve the 4 KiB reserve and proof page. Baseline growth margins are
   6,912 B resident and 4,220 B extension. Peak observed PSP left 976 B.
2. **Prove storage.** Establish primary translation independently from known
   sectors in the existing slot. Use the bounded read-only driver. Compare
   exact header, resident, companion, mirror and padding. Reject incorrect
   media and failed retirement. Measure cold open, warm transfer, validation
   and close distributions before setting transition deadlines. No writes
   or reads from recovery or user data as module sources.
3. **Prove ownership.** Map complete lifetimes including Loader, sleep, warm
   restart, other core and interrupts. Investigate reuse of retired buffers
   against dedicated banks. The old proof window overlaps stock state.
   Test canaries, aliases, clocks and execution with a reversible bench
   probe before admitting an address on hardware.
4. **Build the contract and kernel.** Specify one directory format, version,
   bounds and per-build identity. Keep expected module descriptors resident.
   Coordinate packer, readback, Loader replay, imports, emulator backing,
   installer, recovery and corruption tests. Preserve historical slot imports.
   Enforce exclusive acquire, retire, invalidate, bounded read, verify copied
   bytes, synchronize instructions, call, return, and revoke. Quarantine
   failed release. CRC detects damage only. Keep the trust boundary explicit.
5. **Migrate and measure.** Start with Signal Tools. Compare output against
   the current renderer sample for sample. Use Virtual Nano with the exact
   candidate slot and real SDMMC1 traffic. Force A/B/A, truncation, stale
   identity, bad offsets, changed code, timeouts, cancellation and repeated
   swaps. Test recovery after each failure. Measure displaced bytes minus
   resident manager, stubs, descriptors, staging and peak window cost.
   A positive net saving is required for production migration.
6. **Qualify and decide.** Run targeted tests, host suite, linked playback,
   both saved Loader replays, verified distribution and browser tests.
   Follow [deployment](../deploy.md) and [recovery](../recovery.md) before
   any physical writes. Preserve both preimages, change primary only and
   verify both readbacks. Require digital evidence for source identity,
   loaded bytes, execution and retirement, cold and warm transitions,
   pause and restart, wet EQ at 96 kHz, gapless boundaries, USB and
   rollback. Separate simulator timing, physical counters and analog
   measurements. Publish only after review of evidence and remaining risk.

After the first pair, evaluate Settings, EQ editor, USB personalities,
library and individual decoders in that order. Require an audio continuity
strategy before any load during playback. A 32–64 KiB window, a resident
image below 180 KiB and 32 KiB of growth space are design targets pending
measurements. Do not count hypothetical gaps as savings.

## Tracking and handoff

[RAM and recovery #9](https://github.com/jgennari/OpenDAC/issues/9),
[digital timing #10](https://github.com/jgennari/OpenDAC/issues/10) and
[analog #11](https://github.com/jgennari/OpenDAC/issues/11) remain separate.
Keep raw device evidence private. For each step record the commit, commands,
measured result, failure cases and outstanding decision. The existing
[SDMMC1 proof](../../experiments/slot-overlay/README.md) uses a separate
kernel and synthetic card. It establishes neither player integration nor
physical readiness.

## Investigation record

* [Linked cost analysis](120-cost.md) attributes 2,100 B of named code and
  constants to the generator candidate before inlining and shared uses.
  The 6,232 B Tools category includes navigation and control. A smaller
  resident player requires removing the implementation at link time. Two
  modules built from the same renderer duplicate substantial code on disk.
  Treat this pair as a way to test swapping. Compare a combined module
  against the pair before choosing the shipping boundary.
* [Storage qualification](120-source.md) separates Loader replay from
  running firmware access. At 2ba9d90 the independent read-only kernel
  compared 18 samples per simulated card and preserved every slot sector.
  Peak measured MSP was 1,008 B. The original transfer error survives a
  failed close. A future player must refuse further ownership after that
  failure until controller recovery is proven.
* [Bank ownership](120-ownership.md) identifies 16 KiB inside the music
  reserve for a stopped-to-Tools transition. Run the destructive arena
  proof before loading anything. Never let music, USB, warm restart,
  recovery or arena checks reuse this range while a module is callable.
  The larger 32–64 KiB goal remains open.

These reports describe the starting revision. The integrated simulator
tests now use ordinary card models for all three kernels. The slot format,
Loader and hardware address assumptions remain unchanged.

## First implementation checkpoint (historical)

1. At 9f940bb the [SIG1 modules](../../experiments/signal-overlay/README.md)
   link reproducibly at 0x03018000. Sustained and finite use 5,410 and
   5,294 B respectively. Each uses 144 B of opaque state aligned to 8 B.
   Run `./scripts/signal-overlay.sh` to replay all 14 selections including
   2,688,000 finite frames. Both modules intentionally share one ABI so
   this experiment can isolate storage and replacement from UI changes.
2. At 18a31fb `./scripts/slot-overlay.sh path/to/player.bin` combines
   both with SDMMC1. The [fixture](../../experiments/slot-overlay/README.md)
   checks A/B/A, sample parity, missing and damaged B, transfer failures,
   retirement and revocation. Only this simulator kernel loads SIG1.
3. At 7755474 the standard player stops borrowing the music ring during
   Tools. The full-window canary caught the baseline clear. It survives
   Tools restart, active PCM and retirement in Virtual Nano with peak
   MSP/PSP of 112/5,920 B. Run the linked test with a fresh player ELF
   via `./scripts/build-dist.sh --verify`. The initial destructive proof
   still runs. The change costs 208 B in low RX (6,704 B growth left),
   frees 8 B in the extension (4,228 B left), and keeps the same 5,066
   music frames, 8,192 B input and 864 B foreground slack.

**Decision at that checkpoint** — instrument a stopped player build to read known
sectors and retire under normal ownership before enabling executable reads.
Test cancel, disconnect and failed retirement. Establish physical mapping,
bank lifetime and timing independently. In parallel compare a link with the
resident generator removed against the cost of adding the player loader.
Keep SIG1 private until the production directory, integrity model, slot
validation and recovery changes are reviewed. Do not flash these fixtures.
