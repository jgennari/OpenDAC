# Player size recovery after v0.7.0

The [release](https://github.com/jgennari/OpenDAC/actions/runs/52894709556) had 20 bytes above the 4,096-byte reserve. The integrated pinned build has **4,044 bytes** available. Both retain the 224 KiB image, 4 KiB proof page and 32 KiB Loader margin.

| Build | Code | Constants | Gap before proof | Usable |
|---|---:|---:|---:|---:|
| v0.7.0 Ubuntu Clang 18 | 199,498 | 20,624 | 4,116 | 20 |
| v0.7.0 Apple Clang 21 | 198,846 | 20,624 | 4,768 | 672 |
| Integrated Ubuntu Clang 18 | 198,930 | 17,852 | 7,456 | 3,360 |
| Integrated Apple Clang 21 | 198,278 | 17,852 | 8,108 | 4,012 |
| Integrated pinned LLVM 22.1.2 on both hosts | 198,246 | 17,852 | 8,140 | 4,044 |

All measurements are bytes. The [constant audit](070-constants.md) traces the remaining 8,387 bytes in the old report. Individual Mac builds recovered 2,372 bytes from [media initialization](opt-init.md), 496 from [metadata helpers](opt-runtime.md), 360 from [FAT and catalog code](opt-library.md) and 112 from [USB](opt-usb.md). Combined source savings were 3,340 bytes on both hosts. The compiler change recovered another 684 bytes on Ubuntu and 32 on macOS.

## Repeat the comparison

Use the [pinned build instructions](opt-mp3.md) with Rust 1.96.0. On macOS arm64 and in a local Ubuntu 24.04 amd64 container, the extracted images compared byte for byte with SHA-256 `45597a3ae11f3e97d89888879d71cd507f0fd02815e4c4e5d50107c2e0eb1c99`. Compare the raw binaries, as the ELF includes host-specific metadata. Run the host suite and verified distribution build from the repository root.

```sh
./scripts/check.sh
./scripts/with-mp3-toolchain.sh ./scripts/build-dist.sh --verify
```

This is offline and simulator evidence. No Nano installation, physical USB timing check or analog measurement was performed.
