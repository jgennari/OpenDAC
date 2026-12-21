# OpenDAC v0.3.1 cleanup

The [roadmap](../ROADMAP.md) tracks this migration. Keep public Virtual Nano images separate from hardware images, Loader references, backups and replay receipts.

## Comparison with a90bdd8

The baseline Virtual Nano image had SHA-256 `b50b8ddaf848ef00d88435788c480c18d82481fb3a1330b0292db4560863f96d`. Its sustained FLAC test reproduced all 10,243,548 frames. The first distribution check failed on desktop restart after Stop. The same executable and image passed the standalone desktop test after concurrent build load dropped, with a 393 ms onset, 30 seconds of audio and zero underruns. The original bundle did not complete verification.

The baseline build skipped the old private checks without its interpreter environment. Running those checks separately allowed a comparison against saved inputs. For both saved NandBoot2 images, the Rust interpreter and the earlier verifier agreed on the PC, SP, VTOR, RX length, sector count and descriptor lengths at both handoffs. The installed slot used 341 sector reads and the hardware image used 387. The Rust tools accepted the saved ELF and candidate as hardware, rejected them as virtual, and rejected a truncated ELF.

## Acceptance checks

1. Exercise both targets before and after the migration. Verify the linked layout, last executable page, boot, decode, pause, restart, EOF and fault handling. Compare old and new inputs and reject cross-target packages.
2. Verify the player archive against its expected commit, version, byte count and hashes. Reject altered files. Exercise desktop and browser playback, import and rollback.
3. Run the private Loader and playback checks against the same saved inputs. Confirm bad inputs fail and missing private prerequisites are reported. Never publish private files.
4. Run `./scripts/check.sh` and `./scripts/build-dist.sh --verify` from the repository root. Inspect the commit, dirty flag, every checksum and any skipped checks in `target/dist/manifest.json`.

These checks exercise software and saved data. Physical Nano checks and measured analog results remain separate in the [roadmap](../ROADMAP.md#verified-baseline).
