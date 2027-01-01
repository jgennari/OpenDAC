# Echo Nano v0.5.1 interface comparison

## Linked simulator

The [album walk](../../sim/examples/album_walk.rs) mounts five six-second stereo WAV files under Late Trains. From Home it opens Folders, enters the album and starts the second track. It pauses, browses past the active track, compares two versions and returns to the paused song. Both images ran in the same dual-core Nano simulator.

| Observation | v0.5.0 | v0.5.1 |
| --- | ---: | ---: |
| Actions to start track two | 6 | 5 |
| First nonzero PCM after selection, sampled every 100,000 guest steps | 11.8 million steps | 11.8 million steps |
| Visible rows | 4 | 3 |
| Free low RX space inside the 192 KiB image | 34,824 B | 15,356 B |
| Main / process stack peaks in the linked pause and restart replay | 112 / 3,536 B | 112 / 3,552 B |

The extra action in v0.5.0 opened the sole SD source. The scripted path allows the OLED to settle between actions. Guest steps measure simulator work, not listener response time.

| v0.5.0 dense list | v0.5.1 contextual list | Next detent |
| --- | --- | --- |
| ![Truncated version](../simulator/screens/v051/dense.png) | ![LIVE suffix on first frame](../simulator/screens/v051/live.png) | ![DEMO suffix and offscreen pause](../simulator/screens/v051/demo.png) |

Three rows leave enough room for the parent and the position. In the last frame the pause marker moves into the heading. The folder name is the retained FAT alias. The [browser](../development/051-browser.md) keeps adjacent labels across page boundaries.

| Source list | Now Playing | Focus on a different song | Play returns paused |
| --- | --- | --- | --- |
| ![Track list](../simulator/screens/v051/tracks.png) | ![Now Playing](../simulator/screens/v051/playing.png) | ![Paused track two, focus on track three](../simulator/screens/v051/separate.png) | ![Still paused](../simulator/screens/v051/return.png) |

## Reproduce

Run from the repository root. Supply the previous release image as `PLAYER_050` for comparison.

```sh
./scripts/player.sh build
cargo run --release -p opendac-sim --example album_walk -- "$(./scripts/player.sh path)" target/album-051
cargo run --release -p opendac-sim --example album_walk -- "$PLAYER_050" target/album-050 --v050
./scripts/check.sh
./scripts/build-dist.sh --verify --version v0.5.1
```

[Linked replays](../../sim/tests/nano_endurance.rs) exercise folder and catalog boundaries, audio continuity, card replacement, Stop and EOF. The [dual-core replay](../../sim/tests/dual_core.rs) checks pause from an asleep browser and full-volume 96 kHz restart against reference PCM. The latter exposed a starvation fault during integration. Limiting urgent high-rate SD visits to 400 µs restored the 98,305-frame replay. The [music and tools transition](../../sim/tests/audible.rs) also caught a missing same-card remount when returning to Player.

The [sustained FLAC replay](../../sim/tests/nano_sustained.rs) exposed a 44.1 kHz DMA underrun at frame 1,668,984. An instruction trace showed SD polling and copying consuming the time available to rearm DMA. The lower-rate SD budget now ends at 64 µs between polls. A tighter 48 µs budget stalled the short 44.1 kHz [codec replay](../../sim/tests/audible.rs). The full replay checks all 10,243,548 stereo frames and their cadence.

## Open evidence

No first-time listener participated. Measure wrong turns, recognition of the active song and time to audio with a new listener on both versions. Physical OLED legibility, input capture, battery draw and analog output remain unmeasured. Stereo meters are deferred. See [GitHub Issues](https://github.com/jgennari/OpenDAC/issues) for follow-up.
