# Offline NandBoot2 Loader verification

From the repository root, run this with a linked `menu192-native` ELF.

```sh
cargo run --offline --locked --quiet -p echolab-xtask -- \
  verify-loader --elf PATH [--data DIR]
```

Omit `--data` to read the repository's `target/`. The verifier checks each
`ref/NANO_*.img.raw` against the recorded NandBoot2 SHA-256 and reads
`usb/backup-path` to find the installed reference's `slot-0.bin`. The pointer
must name an absolute directory. The three kinds of private files must be
bounded regular files. Exit 77 denotes missing private inputs. Invalid inputs
and mismatched replay results fail the check.

The command packs the candidate in memory and runs the relocated Loader with
the same Rust Thumb interpreter used by Virtual Nano. It provides isolated
RAM and system-register storage, bounded sector reads, and success returns
for the logging and cleanup hooks. It compares loaded RX bytes, SP, LR, VTOR,
the branch to the expected PC and the startup read trace. For each saved
Loader it also checks the zero-vector handoff with the old data destination
and requires Loader rejection for a damaged signature and a damaged mirror.

This replay stops before the first application instruction. It checks one
load attempt with synthetic storage and RAM. Physical boot, installed Loader
identity, reset and interrupt timing, and analog output require other evidence.
The command uses no network, Python, Unicorn, or vendor build tools and writes
no slot or receipt.

```sh
cargo test --offline --locked -p echolab-xtask --test loader
cargo test --offline --locked -p opendac-thumb
OPENDAC_LOADER_TEST_DATA=DIR OPENDAC_LOADER_TEST_ELF=PATH \
  cargo test --offline --locked -p echolab-xtask --test loader -- --ignored
```

For both saved references, the installed backup and both the previous and
rebuilt 192 KiB native ELFs matched the pinned v0.2.7 verifier's PC, SP, VTOR, RX length,
sector count and descriptor lengths. The installed backup read 341 sectors
for a 157,412-byte RX payload. The candidate read 387 sectors for a
196,608-byte RX payload. See [Loader compatibility](history/loader-compat.md) for the
handoff addresses and background.
