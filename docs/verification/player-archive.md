# Verify a player archive

Run from the repository root with the expected release tag and full lowercase
source commit SHA. The ZIP and its checksum sidecar must be in the same directory.

```sh
cargo run --offline --locked -p opendac-xtask -- verify-player v0.3.1 "$(git rev-parse HEAD)" \
  --dist target/ci-player --output target/ci-player/player.bin
```

Omit `--output` to verify without extracting. The archive directory defaults to
`target/dist`. The verifier and release-site staging share validation for the
current `package-player` ZIP format, including the versioned filenames, ZIP
headers and members, sidecar digest, and manifest tag, commit, size, and
payload SHA-256. The player profile supplies the required image size.
The v1.0.0 slot must match both the standalone download and the live player. See [bench deployment](../deploy.md) for hardware limits.

The desktop CI matrix runs this command on Linux, macOS, and Windows. Run the
packaging tests locally with
`cargo test --offline --locked -p opendac-xtask --test packaging`.

`package-player` stores every member as a regular file with mode `0644`. The
packaging tests check those modes and, on macOS, use `/usr/bin/unzip` to
check the extracted modes and contents. They also cover verification and site
staging with a v0.3.3-style ZIP and rejection of invalid checksums, ZIP
structure, member names, sizes, and manifest values.

If macOS `unzip` creates a v0.3.3 player binary with mode `000`, run
`chmod 644 opendac-player-v0.3.3.bin` in the extraction directory before
opening the binary in the emulator. The verifier above can also extract the
binary directly from the original ZIP and checksum. Older archive names are
retired for staging. The historical v0.1.1 audio baseline still uses its
pinned archive via the [audio baseline procedure](../history/audio-baseline.md).
