# OpenDAC v0.3.1 cleanup

The [v0.3.1 archive](history/roadmap.md#v031--codebase-cleanup) records the completed migration. Keep public player images separate from hardware slot images, Loader references, backups and replay receipts.

## Comparison with a90bdd8

The baseline Virtual Nano image had SHA-256 `b50b8ddaf848ef00d88435788c480c18d82481fb3a1330b0292db4560863f96d`. Its sustained FLAC test reproduced all 10,243,548 frames. The first distribution check failed on desktop restart after Stop. The same executable and image passed the standalone desktop test after concurrent build load dropped, with a 393 ms onset, 30 seconds of audio and zero underruns. The original bundle did not complete verification.

The baseline build skipped the old private checks without its interpreter environment. Running those checks separately allowed a comparison against saved inputs. For both saved NandBoot2 images, the Rust interpreter and the earlier verifier agreed on the PC, SP, VTOR, RX length, sector count and descriptor lengths at both handoffs. The installed slot used 341 sector reads and the hardware image used 387. The Rust tools accepted the saved ELF and candidate as hardware, rejected them as virtual, and rejected a truncated ELF.

## Results on macOS arm64

`./scripts/check.sh` passed with Clippy warnings treated as errors. The two private [Loader tests](cleanup-loader.md) passed separately on saved and rebuilt hardware ELFs. The [archive verifier](verification/player-archive.md) recovered the original Virtual Nano player byte for byte from a repackaged baseline ELF. Packaging the hardware ELF as a public player failed. A truncated ELF and the Virtual Nano ELF both failed hardware replay without creating a receipt.

The rebuilt Virtual Nano player has SHA-256 `7012e33a97f4e9520dce6a9f850bf8e03d6e76b2fcbd3256086d122edcb7d319`. Its linked [player check](development/player-recipe.md) reproduced all 10,243,548 FLAC frames. The hardware and private gain-sweep recipes each verified their own candidate against the corresponding ELF.

Both the historical verifier and the Rust [playback checks](verification/hardware-replay.md) passed idle output, restart, failed unmute and stuck DMA scenarios on the saved hardware ELF. The rebuilt hardware player completed the same four scenarios. On the short 96 kHz fixture, the Rust model observed [102 DMA rollovers and five stalls](verification/rollover.md) with both builds. The unmute and stuck-DMA cases reported fault codes 67 and 24 respectively. Timing observations depend on the simulator's scheduling model.

## Verified distribution

On macOS arm64, `./scripts/build-dist.sh --verify --version v0.3.1` passed all 17 checks at `c9af29f`, including the private Loader and playback checks. The manifest recorded a dirty tree because of an unrelated local change to `AGENTS.md`. All 22 artifact sizes and SHA-256 hashes matched the files on disk. Both archive sidecars verified. The extracted player, bundled player and website player were identical. Reusing the private hardware replay reproduced the receipt exactly.

The first migration build encountered a stale executable from the previous Mac bundle. The [staged builds](development/build-identity.md) replaced the generated app and web modules, and the rebuilt app passed strict signature verification. Its desktop callback produced 30 seconds of audio with 153 ms onset and zero underruns. Chromium played 30-second WAV and FLAC fixtures with zero output underruns and zero missing capture frames. It booted the v0.2.5 rollback image, restored v0.3.1, rejected invalid images and recovered from missing or corrupt downloads through local import.

The [release workflow](releases.md) uses the validated player length when checking both archives and the site. Workflow syntax and valid and invalid metadata cases were checked locally. These results cover local builds only. They do not establish Linux or Windows runtime behavior, physical boot, analog output or a published release.

## Acceptance checks

1. Exercise both targets before and after the migration. Verify the linked layout, last executable page, boot, decode, pause, restart, EOF and fault handling. Compare old and new inputs and reject cross-target packages.
2. Verify the player archive against its expected commit, version, byte count and hashes. Reject altered files. Exercise desktop and browser playback, import and rollback.
3. Run the private Loader and playback checks against the same saved inputs. Confirm bad inputs fail and missing private prerequisites are reported. Never publish private files.
4. Run `./scripts/check.sh` and `./scripts/build-dist.sh --verify` from the repository root. Inspect the commit, dirty flag, every checksum and any skipped checks in `target/dist/manifest.json`.

These checks exercise software and saved data. The [verified baseline](history/roadmap.md#verified-baseline) records the scope of hardware and simulator evidence.
