# Desktop release player verification

Run the headless Virtual Nano check from the repository root with two local
152 KiB release player binaries. Set `OPENDAC_DESKTOP_RELEASE_PLAYER` to the
release under test and `OPENDAC_DESKTOP_PREVIOUS_PLAYER` to the rollback
release. For v0.4.0 qualification, use v0.4.0 and v0.3.4.

The test drops the release binary through `DesktopInput`, waits for Home on
the emulated OLED, then drops and boots the previous player. It presses
**F6** through the desktop keyboard handler to restore the first player
from the in-memory list. Each stage checks the active filename and slot, a
fresh boot to the Home/Player screen within eight seconds, and a visible
change in the desktop panel rendered in memory.

## Run with downloaded releases

The example uses v0.3.4 and v0.3.3. Change the tags to match the pair under
test. The commands use the GitHub CLI and macOS `shasum`. On Linux,
`sha256sum -c` also accepts the sidecars.

```sh
(
  set -e
  release=v0.3.4
  previous=v0.3.3
  mkdir -p target/desktop-release-check
  cd target/desktop-release-check
  for tag in "$release" "$previous"; do
    stem="opendac-player-$tag"
    gh release download "$tag" --repo jgennari/OpenDAC --skip-existing --pattern "$stem.zip*"
    shasum -a 256 -c "$stem.zip.sha256"
    unzip -p "$stem.zip" "$stem.bin" > "$stem.bin"
  done
  cd ../..
  OPENDAC_DESKTOP_RELEASE_PLAYER="$PWD/target/desktop-release-check/opendac-player-$release.bin" \
  OPENDAC_DESKTOP_PREVIOUS_PLAYER="$PWD/target/desktop-release-check/opendac-player-$previous.bin" \
    cargo test --locked --release -p opendac-sim --bin opendac-sim \
      tests::desktop_release_player_import_rollback_restore -- --ignored --exact --nocapture
)
```

Streaming extraction writes a readable binary even for the v0.3.3 ZIP with
legacy file modes. See [player archive verification](player-archive.md) for
the archive and payload manifest checks.

## Scope

This is a simulator check using the native desktop worker and software
panel renderer. It runs without a window, OS file picker, audio output or
connected device. It covers boot with no virtual SD mounted and switching
within one desktop session. The binaries are for Virtual Nano only.
For packaged desktop and browser checks, see the [release procedure](../releases.md).

## Historical release result

On Apple Silicon macOS, the optimized native test passed with the public
[v0.3.4 player](https://github.com/jgennari/OpenDAC/releases/tag/v0.3.4) and
[v0.3.3 player](https://github.com/jgennari/OpenDAC/releases/tag/v0.3.3).
Both downloaded ZIPs matched their SHA-256 sidecars, and each 155,648-byte
payload matched its manifest digest.

| Stage | Player | Time to Home |
| --- | --- | ---: |
| Import | v0.3.4 | 271 ms |
| Rollback | v0.3.3 | 214 ms |
| Restore | v0.3.4 | 242 ms |

The v0.4.0 release run uses the final v0.4.0 player and v0.3.4 as its rollback
target.
