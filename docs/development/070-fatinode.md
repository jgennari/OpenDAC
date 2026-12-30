# v0.7.0 FAT32 write-trial ownership

In a physical macOS FSKit run, exclusive ownership passed for the empty FAT32 file. The pathname check failed after the 32 MiB write and fsync with an identity mismatch consistent with an inode change. The file's SHA-256 was independently verified and the file was removed.

The write trial now checks the original descriptor after fsync for a regular file on the expected mount, a nonzero inode, and the exact requested size. The pathname and the separately opened readback handle must agree with that descriptor. Cleanup revalidates the mount and compares a fresh descriptor stat with the pathname before unlinking while the original descriptor is still open. When a write fails partway through, cleanup still checks the live descriptor against the pathname and can remove the owned partial file.

## Targeted verification

Run from the repository root.

```sh
node --check scripts/qualify-usb-file.mjs
node --test scripts/qualify-usb-file.test.mjs
node scripts/qualify-usb-file.mjs --help
git diff --check
```

The tests use temporary host files with injected stat results for the inode transition. They cover successful SHA-256 readback and cleanup, and rejection of same-content replacement files before readback and before cleanup. The pathname check and unlink are separate filesystem operations. The [physical FSKit repeat](../verification/v070-matrix.md#usb-file-repeat) verified automatic cleanup. Persistence after eject remains unverified.
