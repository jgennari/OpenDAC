# USB transmit size audit

The v0.7.0 size audit identified `handle_setup` and `usb_file` as large USB paths. Both use DWC2 IN transfers. EP0 and bulk IN duplicated the FIFO credit check and little-endian word packing, including zero padding for the last partial word. Bus reset, SETUP cancellation, bulk halt and Bulk-Only Transport (BOT) reset also repeated the transmit flush sequence.

EP0 and bulk IN now share the credit check and word writer. Dedicated mode reads the endpoint's FIFO status. Shared mode also requires a nonperiodic request queue slot, even for a zero-length packet. Each endpoint still programs its own transfer size and arms the transfer before writing payload words. The shared flush issues the same FIFO selection and bounded wait. Bus reset and SETUP cancellation still disconnect on timeout, while bulk halt and BOT reset retain their original best-effort flush behavior.

## Linked size on macOS arm64

Both ELFs used `./scripts/player.sh build` with Rust 1.96.0 and Apple Clang 21.0.0. The baseline was `e428426`.

| Measurement | Baseline | USB change | Delta |
|---|---:|---:|---:|
| `.text` bytes | 198,846 | 198,734 | −112 |
| `.rodata` bytes | 20,624 | 20,624 | 0 |
| Low RX free bytes to the high page | 4,768 | 4,880 | +112 |
| Bytes above the 4,096-byte minimum | 672 | 784 | +112 |

The first shared implementation used a slice copy for the partial word and recovered 92 bytes. Packing the final one to three bytes directly recovered a further 20 bytes. The baseline and final ELFs passed `verify-memory`. The linked RX image spans 229,376 bytes.

## Verification

```sh
cargo test --offline --locked -p opendac-board --features player --test usb_file --test usb_personalities
./scripts/player.sh build
elf="$(./scripts/player.sh path)"
cargo run --offline --locked --quiet --target-dir target -p opendac-xtask -- verify-memory "$elf"
NANO_RX="$elf" cargo test --offline --locked --release -p opendac-sim --test nano -- --ignored linked_player_reports_irq_stacks_and_empty_legacy_pcm_counters
NANO_RX="$elf" cargo test --offline --locked --release -p opendac-sim --test nano -- --ignored linked_usb_dac
```

The 40 host tests cover FIFO credit, exact word packing, both BOT packet sizes, reset and flush selection, failed writes and eject. The four linked simulator tests exercise Control enumeration, feature reports, and DAC enumeration, streaming and exit. USB File testing uses a packet-level BOT harness with RAM disks. Physical USB timing, hardware stack high-water and Linux size were outside this measurement.
