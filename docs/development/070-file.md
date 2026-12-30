# v0.7.0 USB File host qualification

Run the standalone Node.js 24 CLI from the repository root. Use one Nano with the intended firmware and a backed-up SD card. Start in USB Control mode with the SD inserted. Close other USB clients and keep both volumes connected during the run. The operator supplies the installed firmware identifier. The script uses host automount and opens existing fixtures by exact volume label and relative path. Use the labels as reported by the host, including case and spaces.

```sh
node scripts/qualify-usb-file.mjs --device nano --suite usb-file \
  --firmware BUILD-ID --label "bench card A" \
  --sd-label "BENCH SD" --internal-label "ECHO NANO" \
  --sd-read fixtures/sd-test.bin --internal-read fixtures/internal-test.bin \
  --seconds 120 --read-mib 16
```

After the baseline prompt, select USB File on the Nano. Leave both volumes attached until the report completes. The timer starts at the prompt and records the first poll that sees each selected volume. The deadline applies to mount discovery. The SD can appear much earlier than internal storage. Both mounts must be present together. A detected disappearance or identity change interrupts the qualification. Follow the normal OS eject procedure after the run.

Use existing, stable, nonempty fixture files on each volume. The CLI measures up to the first 16 MiB per file by default. A fixture smaller than the requested read size is reported as **Short fixture** and yields a **limited** result when the other checks succeed. To verify fixture integrity, add `--sd-sha256 HASH` and `--internal-sha256 HASH` using trusted SHA-256 digests of the exact measured prefixes, or of the whole fixtures when they fit within the read limit. With no reference digest, the report records the hash for comparison.

## Optional SD write

Add `--sd-write-mib 64` to the command to opt in. Both volumes must identify as the exact USB product `Echo Nano File`, or report the exact inquiry products `Nano SD Reader` and `Internal Storage` on the corresponding LUNs. The shared VID/PID alone is insufficient. The two selected reads must complete without a hash mismatch before the write trial.

The CLI creates one randomly named file exclusively at the SD root and checks for the requested capacity plus a 16 MiB reserve. It writes generated data in chunks, records write and fsync timing, reopens the file for a SHA-256 readback, and checks the mount and file identity before removing the file. On macOS FSKit, FAT32 can change the inode when the first clusters are allocated. After fsync, the CLI refreshes the identity from the original open handle and requires the pathname and readback handle to match it. It checks the original handle and pathname again before unlinking, with the original handle still open. If an interruption or identity change prevents safe cleanup, the report records the exact temporary path and cleanup status for the operator to review after verifying the card. It never writes a fixture or opens internal storage for writing. The operating system can still issue its own indexing and filesystem metadata writes.

## Host support and results

- Linux uses `lsblk` with JSON and mountpoint support plus sysfs USB and SCSI ancestry. It accepts native whole-disk or partition mounts. Desktop automount or a preconfigured automounter is required.
- macOS uses `ioreg`, `diskutil` and `plutil` to associate mounted I/O Registry media with the two SCSI LUNs. Discovery requires the mounted volume’s `DeviceIdentifier` from `diskutil info -plist` to match the I/O Registry BSD name. It supports both an SD partition and a filesystem mounted directly on the internal whole disk (superfloppy). The OS must expose the media under the Nano USB device.
- Windows uses Windows PowerShell, CIM and the PnP device tree. It supports USBSTOR volumes mounted as drive letters. Use a report filesystem that supports Windows ACLs.

Reports are written to a fresh directory under `target/qualification/` by default. Supply `--out DIR` for a new directory with an existing parent on the repository filesystem. Keep the JSON and Markdown reports private. They contain mount identifiers, paths, OS version, the firmware and run labels, timing, throughput, hashes and failure details. The report directory and files use owner-only permissions on POSIX and a current-user ACL on Windows.

The CLI returns 0 for **passed**. It returns 1 for recorded **limited**, **timed-out**, **blocked**, **failed** or **interrupted** results. It returns 2 for usage errors or an inability to create or save the reports. Pass describes the requested host file operations. Buffered I/O and immediate readback can hit host caches, and throughput includes hashing or data generation. A matching readback does not establish persistence after eject. The run does not measure negotiated USB speed, firmware counters, bus timing or analog output. Mount timing includes operator reaction and host discovery latency.

## Targeted verification

```sh
node --check scripts/qualify-usb-file.mjs
node --test scripts/qualify-usb-file.test.mjs
node scripts/qualify-usb-file.mjs --help
git diff --check
```

The targeted tests use mocked host discovery and temporary files. The macOS fixture covers the SD partition `disk4s1`, whole-disk internal storage `disk5`, and a mounted response with a mismatched identifier. The write tests also inject a FAT32 inode change and same-content pathname replacements before readback and cleanup. See the [FAT32 ownership verification notes](070-fatinode.md). See [macOS results](../verification/v070-matrix.md). Windows and Linux physical checks remain open. See the [dual-volume bench history](060-file.md) for earlier physical observations.
