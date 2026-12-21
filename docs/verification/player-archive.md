# Verify a Virtual Nano player archive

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
payload SHA-256. The Virtual Nano profile supplies the required image size.
The extracted raw image is for Virtual Nano only.

The desktop CI matrix runs this command on Linux, macOS, and Windows. Packaging
tests cover successful extraction and site staging, plus rejection of invalid
checksums, ZIP structure, member names, sizes, and manifest values. Older
archive names are retired for staging. The historical v0.1.1 audio baseline
still uses its pinned archive via the [audio baseline procedure](../history/audio-baseline.md).
