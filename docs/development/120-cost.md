# Linked cost of the first Nano modules

For the [dynamic executable study](120-dynamic.md), try **A — the complete
live signal renderer** and **B — the Settings screen renderer**. Play a
sweep, stop and retire, open Settings and change wheel position, then
reopen the sweep. Check the setting survives and PCM restarts at frame
zero. This exercises two real features without loading during playback.
Keep the existing playback-time Settings path until continuity is proven.
Give B **zero savings credit** while that fallback exists.

The first pair tests the mechanism. It does not justify a dedicated
32 KiB allocation. The identifiable A core and B display symbols together
account for only 3,064 B across two banks. Even moving all of those bytes
would leave a 29,704 B deficit against that window before manager costs.
Measure a smaller aligned window or prove safe reuse before production.

## Baseline and reproduction

Read the standard v1.1.0 distribution from clean commit
`2bf568d14bee6bd3f137cd47b8e841f11b079bdd`. Its manifest reports passed
verification. The 563,524 B ELF matches the manifest and player-size SHA-256
`eb594c609686333021afebeecff25a4c96b22794d87d61f81d323618d78a1dbc`.
Source comparison at `959e7b2` showed no changes under src, board or xtask.
This is static evidence from the supplied link. No candidate relink,
hardware run or analog measurement was performed here.

From the worktree root with Rust LLVM tools on PATH (inspected with
nightly-2026-12-05), use the following commands.

```sh
e=../EchoLab-110/target/dist/firmware/opendac-player.elf
shasum -a 256 "$e"
git diff 2bf568d 959e7b2 -- src board xtask
llvm-size -A "$e"
llvm-nm -nSC "$e" | grep -E 'player::tools|signal::|[.]signal[.]|sine_point|QUARTER|display::(settings|peq::|tool_labels|active_tone|live_)'
llvm-objdump -dC "$e" | grep -E 'Generator::|sine_point|03083(a1c|ac4|bdc)|030842(c0|e8)|03084310|display::(settings|peq::render)'
llvm-objdump -dC --start-address=0x306e898 --stop-address=0x306ebe4 "$e"
llvm-objdump -s -j .rodata "$e" | grep -E '^ 308(3[abcd]|4[23])'
```

Sum distinct symbol intervals by address and hexadecimal size. Count
literal pools inside functions once. Check direct calls and table pointers
against source. These spans include compiler choices and exclude unnamed
dependencies unless specified. Direct calls alone cannot prove exclusivity.

| Allocation | Used B | Policy capacity B | Growth B |
| --- | ---: | ---: | ---: |
| Resident low RX | 214,272 | 221,184 | 6,912 |
| High proof page | 4,096 | 4,096 | 0 |
| Permanent Core A extension | 44,932 | 49,152 | 4,220 |
| Retained CAL | 45,128 | 49,152 | 4,024 |
| CAL execution copy | 45,128 | 49,152 | 4,024 |

Use the adjacent player-size.json memory regions. Low RX contains 199,992 B
text, 13,232 B rodata and 1,048 B vectors, checksum, alignment and exidx.
Preserve 4,096 B of its 11,008 B physical slack. The extension ELF section
includes padding. CAL growth consumes both copies. The execution address
span of 94,208 B is not its policy capacity. Reaching 180 KiB low RX alone
requires removing 29,952 B net. Moving extension code does not shrink it.

## A — signal generation

The [size classifier](../../xtask/src/player_size.rs) reports 6,232 B code
and 514 B constants for Signal tools. The following rows reconcile the code.

| Low RX group | B | Treatment |
| --- | ---: | --- |
| Tools input 2,908, advance_ms 1,700, native_audio 98, render 96, finish 84, cancel 34 | 4,920 | Keep shared navigation, music, idle and transport control |
| Signal equality 34 and four waveform constructors at 10 each | 74 | UI also uses these paths |
| Generator new 60, next_frame 824, start_stage 64, noise 32, new_signal 180 | 1,160 | Move together |
| edge | 78 | Move with waveform synthesis |

Add 68 B for sine_point outside that category. The contiguous interval
`[0x030781a8,0x030786c4)` is 1,308 B including a 2 B gap. The 1,306 B
of symbols plus the following 794 B of data give **2,100 B**.

* QUARTER at `0x03083bdc` is 257 signed halfwords (514 B). All three
  observed direct calls to sine_point are in next_frame. Check whether
  other Tone uses keep the table alive after relinking.
* The [Bench schedule](../../src/signal/sequence.rs) at `0x03083ac4` is
  14 × 20 B, ending at QUARTER. Both next_frame and start_stage refer to
  it. Generate pointer-free PCM records for A. Leave label bytes and the
  separate 14 × 12 B preview table at `0x03083a1c` resident. Both tables
  reference the same strings.

[Live](../../src/signal/live.rs) has no separate render symbol. The 844 B
Player::play closure at `0x0306e898` wraps capture, buffer availability,
generation, refill and IRQ accounting. The 626 B between `0x0306e8e2`
and `0x0306eb54` bracket the inlined render work between producer checks.
This mixed span includes register setup and branches. Do not add the whole
closure as savings. Calls at `0x0306ea96` and `0x0306eaae` generate current
and previous samples during edits. Player::start also inlines initialization
and calls Generator::new at `0x0306ef2a`. Three 40 B lookup tables at
`0x030842c0`, `0x030842e8` and `0x03084310` encode duration and optional
frame counts. Start and render share the first. Credit none until relink.

Keep Bench, sweeps, oscillators, stereo and noise in A. Bench uses all
families and edits can crossfade two generators. Splitting them would
duplicate code or require a swap during generation. Recompile from
[source](../../src/signal.rs). The linked bytes call outlined helpers,
memory routines, equality and panic paths. For example OUTLINED_FUNCTION_294
also has a caller at `0x03038aaa` in the extension. Resolve helpers locally
or through reviewed imports and replace fallible unwraps with errors.

### Proposed call boundary

* Load and validate before opening the tool transport. Keep the Control
  acknowledgement and pending start logic in [Tools](../../board/src/bin/player/tools.rs).
  Use versioned C entries for init and render with validated u32 signal ID,
  frequency, pause and stop flags, bounded resident state and output spans,
  and u32 status, source count and EOF. Never export Rust enums or trait objects.
* [Native install](../../board/src/bin/player/native.rs) copies 128 B to
  `0x0301f400` (see `0x0306de4e` and OUTLINED_FUNCTION_411). This is Live
  inside the 8,192 B input area, not extra free memory. Define state size
  and alignment explicitly, initialize in place, keep it pointer-free and
  invalidate on retirement. Preserve previous-generator state across chunks.
* At 48 kHz the resident [producer](../../board/src/bin/player/native/render.rs)
  owns 480 stereo frames of left-justified u32 words (3,840 B per 10 ms).
  Render up to 32 frames per call into staging, with 15 calls and 14
  intervening capture points per full block plus the existing initial
  capture. Latch edits once per block. Preserve the 480-frame gain and
  crossfade timeline, partial EOF and paused silence with zero source
  progress. Avoid a module callback into a potentially reentrant service.
  Validate counts before publishing. Keep DMA, IRQ, mute and drain resident.
* Pin A through pause, fade, EOF drain, disarm and successful retirement.
  Reject nested loads and quarantine failed teardown. Missing or invalid
  code must leave a usable foreground and Loader path. Test finite PCM,
  retunes, pause, stop and Bench boundaries against existing Live tests.

## B and later candidates

| Extension symbols | Linked B | Constraint |
| --- | ---: | --- |
| settings at `0x03034488` and settings_labels at `0x030347d8` | 584 + 380 | Labels also called at `0x03065b70` for scrolling |
| display::peq, nine symbols including render 3,356 and response 536 | 4,586 | Includes 22 B trimmed also used in Settings source |
| tool_labels, active_tone, live_status, live_volume | 428 + 132 + 44 + 88 | Needed around A and during navigation, volume also shared |

For B pass a fixed-width snapshot of page, selection, edit values, wheel,
scroll and bounded label bytes into a caller-owned 512 B packed framebuffer.
Keep input, persistence, power, library rebuild, EQ state, hold preview and
OLED transfers resident. Return status and bounded draw progress so the
host can service between steps. Never retain UI references or return
module string pointers. Compare pixels and scroll behavior for every
[Settings page](../../src/ui/display.rs), including timer choices and EQ
names. If playback starts, retire B first and use the existing serviced UI.

[EQ editor drawing](../../src/ui/display/peq.rs) has more potential but
requires band, curve, prompt and preset snapshots and frequent service.
Counting distinct `.word 0x0308…` targets in the respective disassembly
gives 75 for EQ versus 12 for Settings. These are references, not exclusive
data sizes. Both renderers share font and drawing code and are called by
render_during_playback. Keep DSP and worker control independent of drawing.

## Coexistence and decision gate

| Mode | First experiment |
| --- | --- |
| Stopped Control and idle navigation | One validated module at a time. Return fully before replacing it. Cancel pending starts safely. |
| Live Tools including pause | A pinned. No B or storage fetch. Preserve native arena and capture service. |
| WAV, FLAC, MP3, gapless and wet EQ | Neither load. Preserve input, reserve, CAL copies, mailbox, catalog and resident serviced UI. |
| USB File or DAC | Retire native session first. Their first 32 KiB of the native arena overlaps audio ownership. Keep transport resident. |
| Sleep, warm restart, Loader, fault | Revoke after quiescence, revalidate on restart and keep recovery independent of the store. |

The [physical baseline](../verification/v110-nano.md) recorded MSP, PSP
and CAL peaks of 112, 7,216 and 3,320 B during SD playback. PSP had 976 B
left. The current play closure alone saves nine registers and allocates
300 B (336 B total before callees). Measure nested service and exception
peaks again. Avoid stack copies of frames or snapshots. No new executable
address is established by the [bank audit](110-banks.md).

For production compare clean identical-toolchain links with A, B and both
against baseline. Report each bank's actual delta including manager, imports,
descriptors, veneers, duplicated constants and fallbacks. Subtract additional
peak window, staging and state costs once, including any simultaneous old
and new buffers. Require positive net savings and preserved margins. Verify
A/B/A, damaged and missing modules, capture gaps, stack guards, PCM and
display parity, stop and recovery before considering playback-time loads.

## Link experiment after separating Tools ownership

At 8285c3d, compare the standard player with two **non-runnable** links in
a disposable worktree. Use the same pinned build command as the
[bank audit](120-ownership.md) for all three. Do not package any sizing
variant. Only the first row represents a functional player.

| Link | Low RX end | Growth after 4 KiB reserve | Change in use vs first row |
| --- | --- | ---: | ---: |
| Player with Tools separated | 0x030845d0 | 6,704 B | 0 |
| Replace Live with opaque calls | 0x03083ad0 | 9,520 B | −2,816 B |
| Also link primary reads, copy and CRC | 0x03083e88 | 8,568 B | −1,864 B |

All three used 44,924 B of extension and 45,128 B in each CAL copy.
The baseline ELF SHA-256 was
`bcd7089ce2431d31572d9159fd55959014ca97bf3498f0d1525fb67fa0f073aa`.

For the second link, substitute a 144 B, 8-aligned byte array for the
native player's Live type. Use zeroed state and indirect Rust function
pointers through core::hint::black_box for initialization (true) and
serviced render (zero frames, drained). Preserve the render arguments,
callback and call sites. Confirm Generator::next_frame, sine_point and
QUARTER disappear with llvm-nm. This estimates displacement including
inlined code and compiler layout changes. It does not implement SIG1.

For the third link, enable app_slot and retain a measurement branch
via black_box(false) after Emmc::open in Internal::open. Verify the
512 B header from the clean fixture, read primary-relative sectors from
2048 into a 512 B temporary, copy 5,410 B in chunks into a zeroed 16 KiB
array and compare reflected CRC32 (0xedb88320) with an opaque expected
value. Obscure the start, length and CRC input with black_box. Confirm
PrimarySlot::read_sector survives. The synthetic array would exceed the
player stack. Never run this experiment or copy that allocation strategy.

The 952 B increase reuses the existing bus and open path. It omits real
state ownership, ABI checks, dispatch, close failure handling and UI.
The remaining 1,864 B is a **planning estimate**, with no production
savings yet. Compare a functional link against the first row before
accepting the migration. If the full manager costs more, combine signal
families and measure a larger second feature before enabling the loader.
