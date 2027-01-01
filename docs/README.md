# OpenDAC documentation

Start with the [project README](../README.md) for setup and use, or the [verified baseline](history/roadmap.md#verified-baseline) for qualification evidence. Track current work in [GitHub Issues](https://github.com/jgennari/OpenDAC/issues) and [Milestones](https://github.com/jgennari/OpenDAC/milestones).

## Current guides

| Area | Start here |
| --- | --- |
| [Development](development/) | [Build map](build-map.md), [music and controls](development/music.md), [Connected Device](../sim/README.md#connected-device), [test signals](development/audio.md) |
| [Firmware](firmware/) | [Hardware player build](firmware/hardware-player-build.md), [memory map](firmware/memory-map.md), [memory limits](firmware/firmware-size.md), [audio engine](firmware/audio-engine.md) |
| [Simulator](simulator/) | [Virtual Nano setup and regression tests](simulator/virtual-nano.md), [dual-core model](simulator/virtual-nano-dual-core.md) |
| [Hardware](hardware/) | [Board map](hardware/board-map.md), [audio path](hardware/audio-hardware.md), [deployment](deploy.md), [physical playback routine](verification/nano-bench.md), [recovery](recovery.md) |
| [Verification](verification/) | [Engineering checks](verification/quality.md), [offline Loader](cleanup-loader.md), [hardware replay receipt](verification/hardware-replay.md), [wire capture](verification/i2s-capture.md), [scope procedures and results](verification/measure-tone.md) |

The [release guide](releases.md) covers packaging and publishing the desktop emulators and unified player binary. The [build map](build-map.md#local-build-output) describes the local distribution and its verification manifest.

## Historical procedures and evidence

Browse the [archive](history/) for retired builds and checks, including the [pinned installer and rollback](history/pinned-deploy.md), [DMA64 monitor round trip](history/diagnostic-deploy.md), [Phase 5 WAV tests](history/phase5-verification.md), and [earlier hardware player replays](history/native-player-checks.md). Commands in these records apply to the recorded revisions and fixtures.

Simulator output, Nano digital telemetry and [measured analog output](verification/analog-evidence.md) are separate kinds of evidence. The [v0.3.1 cleanup plan](cleanup.md) defines the migration acceptance checks.

## Check links locally

From the repository root, run `node scripts/check-doc-links.mjs` with Git and Node.js available. Stage new pages or assets before checking so the script can verify that their destinations will be included in a checkout. The checker covers local links, images, Markdown headings and explicit HTML anchors. It skips external URLs and fenced code examples.
