# OpenDAC build map

There are two Cortex-M3 players. Each reserves its final 4 KiB of executable and read-only (RX) memory for a boot proof. Both use the shared menu and Library renderer.

| Build | Default RX profile | Where it goes |
| --- | --- | --- |
| `live-player` | `menu152-player`, 152 KiB | Desktop and web Virtual Nano. The release workflow extracts `opendac-player-TAG.bin` from the ELF tested for WAV, FLAC, MP3, Stop, browsing during playback and USB personalities. [Virtual Nano](virtual-nano.md) |
| `audio-engine-output-irq` | `menu192-native`, 192 KiB | Physical Echo Nano bench only. CI checks the linked ELF for memory bounds, idle route 2 startup, codec IRQ playback, Stop, restart and output faults. Local packaging adds saved Loader replays and a private candidate. [Hardware build](native-player-build.md) |

The standard hardware recipe selects the 192 KiB layout and boots idle on codec IRQ route 2. Retained non-IRQ builds and the opt-in NTG2 image have separate bench recipes. Physical deployment and release qualification have separate gates. See the [isolated RX192 evidence](firmware-size.md#isolated-rx192-irq-spike) and [bench deployment procedure](deploy.md).

The other release executables are OpenDAC's macOS ARM64, Windows x86-64 and Linux x86-64 desktop emulators and its browser WebAssembly build. Development check runs retain desktop packages and the static web artifact for 14 days. [Release procedure](releases.md)

## v0.2.7 CI scheduling

`fast-lint` checks Rust formatting and third-party notices before the host checks, firmware builds, simulator matrix and web build start. `virtual-firmware` builds one Virtual Nano ELF for the parallel `virtual-replay` and `virtual-endurance` jobs and for release packaging. The hardware job runs independent checks against one runner-local IRQ ELF. On tags, `release-site` assembles and smoke-tests the site as soon as the Virtual Nano ELF and web build are ready. Publication still depends on the full reusable checks workflow. [Checks](../.github/workflows/check.yml) · [Release workflow](../.github/workflows/release.yml)

## Local build output

Run `./scripts/build-dist.sh` from the repository root to build every local artifact into one fresh directory. It stages the result and replaces `target/dist/` atomically after the requested steps succeed.

```text
target/dist/
  OpenDAC.app (macOS), OpenDAC (Linux), or OpenDAC.exe (Windows)
  firmware/
    player.bin
    opendac-native.elf
    opendac-native.candidate   # only when private local reference inputs exist
    opendac-native.replay.json # added by --verify
  web/
  archives/
  manifest.json
```

The default build is fast and records `verification.status = "not-run"`. Run `./scripts/build-dist.sh --verify` to run independent verification groups in parallel. The manifest records the source commit, dirty state, version, host, build duration, step timings, checksums and verification status. Local builds default to version `v0.0.0`. Use `--version vMAJOR.MINOR.PATCH` to reproduce a release version. [Verification guide](../AGENTS.md#verification) · [Local replay reuse](deploy.md#reuse-local-hardware-replays)

`web/` is staged with `scripts/stage-release.py` so it includes the freshly packaged player firmware and stable `firmware/player.bin` matches the archive member and `web/firmware/player.bin`. Hardware outputs are private bench files and are never part of the web or public archive outputs. Windows and Linux simulator archives are still produced by CI on their own hosts. See [AGENTS.md](../AGENTS.md) for the routine build and verification expectations.

## v0.2.3 cleanup

The previous workflow linked 31 distinct Thumb configurations. Only one supplied public firmware. The two supplied v0.2.2 main job logs showed link overflows in the unpublished 32 KiB gain build (228 bytes) and 16 KiB legacy rocker build (288 bytes). Both called the shared display renderer, so Library growth reached these images even though they never opened the Library. The older workflow also compiled a second default Live menu ELF, repeated host builds and refreshed the desktop emulator in firmware jobs that did not ship it.

The 29 retired configurations include Hello, the 16 and 32 KiB Live/legacy menus, the smaller analog proofs, the RX64 WAV menu, the RX64 buffer/matrix/editor and DMA monitor images, and synthetic host-versus-Thumb checks. The current workflows test shared code on the host, test the two retained linked player ELFs, and retain host-side image and recovery checks. The cleanup also removes the manual GitHub Pages workflow. [Hosting](releases.md#cloudflare-deployment)

Moving the cross-folder replay to the Virtual Nano player exposed a stack pointer 24 bytes below the 4 KiB limit on the saved v0.2.2 image. The fix avoids staging discarded USB alternate-endpoint packets while polling SD. The [queue replay](../board/hello/live_queue_verify.py) now runs in regular CI against the linked Virtual Nano ELF and checks cross-folder browsing, return to the original Now Playing screen and Stop. The fixed replay measured 4,064 of 4,096 stack bytes.

## Historical recipes

Bench records preserve the retired build flags and procedures, including the standalone 96 KiB FLAC player and alternate native profiles. Use the v0.2.2 source for those recipes and the exact recorded commits and saved inputs for old bench runs. Use the two current player recipes above for new work. [v0.2.2 source tree](https://github.com/jgennari/OpenDAC/tree/v0.2.2)

## Saved recovery and firmware imports

Saved historical candidates and ELF files remain valid inputs to existing recovery verification. The verified golden Live pair, pinned baseline player and saved slot readbacks are distinct records. Keep their exact contents and the local Loader inputs before cleaning build directories. Rebuilding a historical feature would not recreate the verified recovery inputs. The emulator can still import supported historical firmware binaries. [Bench checks and recovery](deploy.md) · [Load an image in Virtual Nano](virtual-nano.md) · [Hardware player build](native-player-build.md)
