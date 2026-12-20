# OpenDAC build map

A tagged public release ships **three desktop emulator builds, one WebAssembly emulator, and one Cortex-M3 player image for Virtual Nano**. The website and the player ZIP carry the same player bytes. The full CI workflow links **31 distinct Cortex-M3 executable configurations** on its success path. One supplies the public release, one checks the separate physical-device IRQ player, and the other 29 cover the smaller Live menus, hardware diagnostics and test fixtures. The many builds come from testing each feature set with its own memory layout and behavior, then making the full check workflow a prerequisite for publication.

## What ships and what stays in CI

| Build | Where it goes |
| --- | --- |
| Desktop emulator | macOS ARM64, Windows x86-64 and Linux x86-64 archives, with checksums. Ordinary checks upload development archives. Tags publish versioned archives on GitHub. The desktop archives contain the emulator and notices. The firmware comes from the separate player download. |
| Browser emulator | Ordinary checks upload the static site as `OpenDAC-web`. A tag reuses that run's site files, adds the player and publishes the staged site to opendac.io. The separate manual Pages workflow rebuilds and smoke-tests the static emulator without this firmware staging step. |
| Virtual Nano player | `live-player` produces a 152 KiB RX image. Tagged CI extracts `player.bin` from the ELF that passed the player tests, then publishes it in `OpenDAC-player-<version>.zip` and serves the same bytes from `/firmware/player.bin`. |
| Physical-device IRQ player | `audio-engine-output-irq` also uses a 152 KiB window. CI checks the linked memory layout and replays codec output offline. The local native-player workflow uses saved NAND reference files for its additional Loader and packaging checks. No physical-device artifact is published by the tag workflow. |
| Smaller menus, diagnostics and proofs | Thumb replays exercise OLED, USB, audio transitions, buffers and peripherals using the exact variants listed below. Some scripts create local candidate images or retain local firmware for the emulator picker. These outputs stay on their own runner during CI. |

[Checks workflow](../.github/workflows/check.yml) · [Release workflow](../.github/workflows/release.yml) · [Pages workflow](../.github/workflows/pages.yml) · [Player packager](../scripts/package-player.py) · [Local native-player recipe](../scripts/native-player.sh)

## Where 31 images come from

The count is by executable name, features and build recipe for the Thumb target. It excludes host reference executables, test binaries, libraries, Clippy, repackaging and optional local-only scripts. The two callers of the default `menu` use the same configuration and build it into separate directories. Counting both calls gives 32 explicit Thumb links on a clean successful check run.

| CI job | Distinct Thumb builds | What the scripts actually select |
| --- | ---: | --- |
| Core | 2 | `offline` and `card` for host-versus-Thumb output |
| Live | 5 | Basic `hello`, `legacy-menu`, default 32 KiB `menu`, `live-rx` and `live-stream` |
| Analog | 4 | 32 KiB `live-gain`, `live-stage`, `live-rail`, `live-amp` |
| Menu | 2 | 64 KiB `live-64` and the distinct production `live-menu`, including SD, WAV, tools, queue and lifecycle checks |
| Player | 1 | 152 KiB `live-player`, including decoder cadence, USB personalities, memory and Virtual Nano endurance tests |
| Buffering | 4 | 64 KiB `live-buffer64`, `live-matrix64`, `live-edit64` and `live-dma64` |
| Diagnostics | 12 | 16 KiB rocker and probe menus, plus ten `hello` variants for PCM, snapshot, ACK, wake, DAC ID, DAC state, DAC mute, load tone, TX proof and RX proof |
| Hardware player | 1 | 152 KiB `audio-engine-output-irq`, with memory and output replay |
| **Total** | **31** | **One public firmware payload** |

The embedded and hardware jobs pin Rust 1.96.0 and build for `thumbv7m-none-eabi`. Firmware scripts generally enable release link-time optimization and select `s` or `z` for size. The production RX64 menu adds stricter inlining and unrolling, machine outlining and safe identical-code folding. The two 152 KiB recipes optimize shared UI code for size and the board library for throughput, while selecting different menu code and final-link settings. Desktop and web packages build `echolab-sim` with the normal release profile, including the workspace’s shared-crate size override.

A Cargo feature can include another feature and still generate a different executable. For example, the production menu includes the analog feature chain and uses a larger slot. Passing its tests cannot demonstrate that the earlier analog menu still fits its 32 KiB slot or takes the same startup path. The 64 and 152 KiB layouts reserve a final 4 KiB proof page, so the nominal image size also overstates space available to grow the code. The standalone 96 KiB FLAC build and other native player profiles, including the expanded 184/192 KiB research windows, are available locally. They do not add builds to this workflow just because a feature exists, a Clippy command checks it, or a browser smoke script lists it as a local default. The manual coverage workflow separately builds `hello` for its ELF tests.

[Feature definitions](../board/Cargo.toml) · [Board link selection](../board/build.rs) · [Linker layout](../board/hello.ld) · [Live-size script](../scripts/live-size.sh) · [Live-RX script](../scripts/live-rx-verify.sh) · [Diagnostic dispatcher](../scripts/diagnostic.sh) · [Coverage script](../scripts/coverage.sh)

## What failed in the Library change

Both failed jobs ran on **main at `717f8a28057f5d10bc4c7f1a46c192f1d0f84c73`**. Both stopped in `rust-lld` before the Thumb replay could start. Each pair of numbers shows the overrun at successive sections, so the figures should be read separately.

| Job | First failing configuration | Linker output |
| --- | --- | --- |
| Analog | `live-gain` in the 32 KiB `IMAGE` region | `.rodata` over by 212 bytes, `.ARM.exidx` over by 228 bytes |
| Diagnostics | Rocker with `rocker,legacy-menu` in the 16 KiB `IMAGE` region | `.rodata` over by 272 bytes, `.ARM.exidx` over by 288 bytes |

The job loops stopped there. Stage, rail and amp, and probe and the ten `hello` diagnostics, have no outcome in these two logs. The host builds immediately preceding the failed links succeeded. The section names show where the linker ran out of room. They do not measure the size of the new Library code.

Both failing menus draw through `Menu::render` → `Ui::render` → the shared display renderer. At that commit the common renderer had a Music branch with a runtime standalone-state check, so the linker can retain Library drawing code even in feature sets that never enter the standalone Library. The compile-time `live-menu` split on the board side does not isolate the shared renderer's Music branch. The gain recipe in the failed run used the size-oriented `s` settings with link-time optimization. Rocker already used the smaller `z` settings for both crates. The direct fix to the dependency is to keep standalone Music code out of the smaller Thumb configurations at compile time, then link and replay those same configurations with their original memory limits.

Evidence in the checkout is in `target/v022/job156298655574.log` (analog) and `target/v022/job156298655697.log` (diagnostics), lines 288–320. [Board render call](../board/src/bin/menu.rs) · [Shared UI dispatch](../src/ui/mod.rs) · [Display renderer](../src/ui/display.rs)

For v0.2.2, the board enables the standalone Library renderer only in `live-menu` and its descendants. Small Thumb diagnostics omit the unreachable dispatch branch. This also keeps the later amplifier check in budget. The gain and amp builds now use 29,652 and 29,492 bytes respectively in their 32 KiB slots. The original size limits, build settings and checks remain in place.

## Why main and tags repeat so much

- Every branch push, pull request and manual check can run seven embedded suites, the hardware-player job, three simulator jobs and the web job. A branch push and an open PR can both run checks, often for different checkout SHAs because the PR tests the merged tree. A stable version tag launches all **12** jobs anew through the reusable workflow, even if the same commit passed on main. Desktop packaging and web build/testing run on both paths. The desktop packager checks `--help`, with an architecture and extracted-signature check on Mac. Headless rendering is exercised by the separate simulator tests. The tag adds the versioned player archive and changes the desktop package version.
- Separate runners repeat Rust setup and Cargo fetches. Isolated firmware target directories repeat overlapping host builds, including the `rxproof` reference `hello` executable. Core runs the board library tests through the package test and then again through `board/check.sh`. Its board/image suite skips the tests that explicitly require a local `hello` ELF on a clean runner, because the Live job builds that ELF on another runner. The manual coverage workflow explicitly builds it. macOS repeats shared tests and host lint while also providing useful macOS-specific coverage. The menu and player jobs both build a desktop release executable via `refresh-native-sim.sh` on separate Linux runners, in addition to the Linux desktop packaging job. The menu job uses it as a build check and the player separately runs simulator endurance tests. A single verified Linux desktop build plus the existing endurance tests can preserve that coverage.
- The release already avoids a second build *within the tag run*. All checks must pass before staging. Staging downloads the checked web and player artifacts, validates the player archive, payload, tag, commit and notices, and smoke-tests the staged site and its bundled Virtual Nano boot. Publication verifies four archive checksums and rechecks the tag target. Cloudflare deployment follows publication, checks release order and confirms the live homepage, manifest and player bytes match the staged output. Testing the assembled site catches integration failures that the standalone web build cannot.

[Check script](../scripts/check.sh) · [Board proof script](../board/check.sh) · [Desktop refresh helper](../scripts/refresh-native-sim.sh) · [Release staging script](../scripts/stage-release.py) · [Release workflow](../.github/workflows/release.yml)

## Proposed CI split

1. **Start by removing duplicate work while keeping every check on the same triggers.** Let the Live suite pass its already built default menu ELF to the USB/OLED replay. Run board library tests once per Linux configuration and share compatible host reference builds within a runner. Give the two firmware verification scripts a CI mode that skips the desktop refresh. Keep the Linux desktop build and all player tests, including release-mode endurance. Preserve the existing compiler options for each Thumb link. Shared target directories need unique outputs or immediate consumption so feature variants cannot overwrite an ELF another test expects.
2. **Make the regular PR gate smaller.** Keep shared lint and tests, host-versus-Thumb proofs, basic startup and default Live USB/OLED, streaming, the production RX64 menu, both 152 KiB players, desktop tests on the three supported platforms and BrowserQA. Put historical analog, legacy menu and diagnostic, buffer/matrix/edit/DMA and one-shot RX replays into an extended workflow. Keep their exact link recipes, budgets and replay assertions. Run extended checks on relevant PRs, on main and on demand. Treat changes to shared Rust/UI, board code, linkers, dependency pins, build scripts or test fixtures as extended-suite changes. Keep all checks running for a Library change like this one. Path filters are optional, and a conservative first version can keep the whole firmware suite required for any firmware or shared-code change.
3. **Release from successful checks for the exact tagged commit.** Initially keep the full exact-commit check as the fallback and defer cross-run artifact reuse. Once main produces suitable artifacts, record the commit, workflow run and artifact identities for its full successful check. For the tag, reuse current verified player bytes and WASM from that run, and package them with tag metadata. Reuse desktop executable outputs only after versioning is split from compilation and the final packages still pass their platform smoke and checksum checks, including Mac re-signing. If checks or artifacts are absent, expired, or do not match the tagged commit and required recipes, run the full check workflow for that tag. Keep final site smoke, checksums, tag checks and deployment verification on the tag.

The first step saves work without changing where failures are caught. The second trades faster routine feedback for the risk that an incomplete path filter delays a regression until main. The two Library overflows make shared-code coverage especially important. The third has the largest potential savings for a main commit that is immediately tagged, but adds artifact retention and provenance requirements. Measure duration and failure detection after removing same-run duplicates before adding that complexity. Avoid collapsing the hardware and Virtual Nano firmware into one build or enlarging linker budgets to make the matrix pass.
