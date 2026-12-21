# Offline hardware playback replay

From the repository root, with the host simulator's Rust dependencies available
offline, run the replay against a linked standard `hardware` ELF.

```sh
replay_dir=$(mktemp -d target/replay.XXXXXXXX)
scripts/bench-verify.sh replay --elf target/dist/firmware/opendac-hardware.elf \
  --receipt "$replay_dir/opendac-hardware.replay.json"
```

The four scenarios run the linked guest in the Rust dual-core simulator. They
cover idle output mode selection and rejection across a USB reset, active
route rejection, Back and same-boot restart through EOF, bit-exact 96 kHz wire
PCM against the checked-in FFmpeg reference, a failed unmute readback, and a
stuck audible DMA transfer. The tests inspect guest timing and fault reports,
modeled codec writes, shutdown silence, stack guards, and transport ownership.
The [rollover checks](rollover.md) also exercise foreground stalls, DMA service and FIFO timing. IRQ FIFO margin
and rearm time come from the guest's NTV1 report. Their values need not match
the retired Unicorn model's separate request-to-acceptance timing trace.
These are digital simulation results. The private bench-gain variant and
physical or analog qualification have separate procedures.

`scripts/build-dist.sh --verify` records the four scenario results in the
verified local manifest. A fresh replay creates an owner-only receipt only
after all scenarios pass. The receipt binds the ELF, host platform, scenario
list, source hashes, fixtures, lockfile and built Rust test binaries.
`REUSE_HARDWARE_REPLAY=1` requires matching inputs and a trusted local
`target/dist` with a passing manifest, one passing entry per scenario, and
matching ELF and receipt artifact checksums. Older Python receipts require a
fresh Rust replay. Keep the hardware ELF and receipt private.

The Loader gate uses saved reference and USB backup files. Run
`scripts/bench-verify.sh loader --elf PATH`, with `BENCH_DATA_DIR` pointing
to an alternate saved data root if needed. A missing private prerequisite
returns 77. The playback gate needs no saved Loader or USB data. Private
receipt creation and reuse use Unix file permissions.

The cleanup verification used the saved standard hardware ELF, byte-compared
with the previous bundle's ELF, and checked that the truncated ELF and
Virtual Nano ELF were rejected before receipt creation. The SD model applies
the controller's clock/reset-unit soft reset so a canceled read cannot leave
a pending FIFO in the model after guest retirement.

Run `cargo test --offline --locked -p opendac-xtask replay::tests` to exercise
receipt publication and reuse with synthetic files. The Unix tests cover
input changes, failed or malformed verification records, artifact tampering,
unsafe paths, and existing destinations. The libtest regression checks that
a successful process exit with zero matching tests cannot pass a scenario.
These tests require no private data, linked firmware, or simulator build.
