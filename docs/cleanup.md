# OpenDAC v0.3.1 cleanup

The [roadmap](../ROADMAP.md) tracks this migration. Start from `a90bdd8`. Keep public Virtual Nano images separate from hardware images, Loader references, backups and replay receipts. Retain private samples locally for regression checks.

## Acceptance checks

1. Exercise both targets before and after the migration. Verify the linked layout, last executable page, boot, decode, pause, restart, EOF and fault handling. Compare old and new inputs and reject cross-target packages.
2. Verify the player archive against its expected commit, version, byte count and hashes. Reject altered files. Exercise desktop and browser playback, import and rollback.
3. Run the private Loader and playback checks against the same saved inputs. Confirm bad inputs fail and missing private prerequisites are reported. Never publish private files.
4. Run `./scripts/check.sh` and `./scripts/build-dist.sh --verify` from the repository root. Inspect the commit, dirty flag, every checksum and any skipped checks in `target/dist/manifest.json`.

These checks exercise software and saved data. Physical Nano checks and measured analog results remain separate in the [roadmap](../ROADMAP.md#verified-baseline).
