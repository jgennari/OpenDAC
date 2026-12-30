# v0.6.0 linked player code size

USB Control diagnostics share the zero-tail checks, tagged reply construction
and little-endian word writes. The request order and reply bytes stay the same.
USB reset and setup handling and tool cancellation are marked `inline(never)`.

## Low RX headroom

Both builds used Rust 1.96.0. The Linux ELF was built in an Ubuntu 24.04 amd64
container with Clang 18.1.3. The macOS ELF was built on arm64 with Apple Clang
21.0.0. Baseline `d2a8a31` reproduced the reported headroom on both toolchains.

| Toolchain | Baseline .text | Candidate .text | Baseline low RX free | Candidate low RX free | Above 4,096 B gate |
| --- | ---: | ---: | ---: | ---: | ---: |
| Linux Clang 18.1.3 | 200,126 B | 199,414 B | 3,528 B | 4,204 B | 108 B |
| Apple Clang 21.0.0 | 199,474 B | 198,762 B | 4,180 B | 4,856 B | 760 B |

Both recover 676 B of low RX, 24 B short of the initial 700 B target.
The linked `.text` shrinks by 712 B and `.rodata` grows by 36 B.
The reserved RX image remains 229,376 B with a fixed 4 KiB proof page.

## Verification

From the repository root on each toolchain, build the baseline and candidate
with the same recipe. Save the ELFs separately before rebuilding.

```sh
./scripts/player.sh build
elf=$(./scripts/player.sh path)
llvm-size -A "$elf"
cargo run --offline --locked --quiet -p opendac-xtask -- verify-memory "$elf"
node scripts/audit-player-panics.mjs "$elf"
./scripts/player-metrics.sh "$elf"
```

Use the Rust toolchain's `llvm-size` from its `llvm-tools-preview` component.
The Linux baseline is below the gate, so its headroom comes from the ELF
section addresses. Both candidate ELFs passed memory verification and the
panic audit. The linked IRQ pause, back and restart replay passed for both
candidate ELFs in the macOS simulator, with Core A peaks of 112/4,096 B MSP
and 6,520/8,192 B PSP. The macOS baseline had the same stack peaks in this replay.

These four additional linked replays passed on the macOS-built candidate ELF.

```sh
NANO_RX="$elf" cargo test --offline --locked --release -p opendac-sim \
  --test lifecycle --test nano --test dual_core -- --ignored \
  linked_boot_proof_and_device_request_guards \
  linked_tools_timed_stop_restart_and_fault_lockout \
  linked_usb_dac_pcm_and_panel \
  linked_player_profile_reports_live_and_retired_metrics
```

The replays cover modeled playback and USB behavior. Physical timing and
analog output remain unmeasured.
