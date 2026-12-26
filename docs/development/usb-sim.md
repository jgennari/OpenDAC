# Internal SD simulation for USB File

Use the existing `Nano::attach_emmc` API with the internal SD fixture.

```rust
use opendac_sim::nano::EmmcImage;

nano.attach_emmc(EmmcImage::formatted_internal_sd());
```

`EmmcImage::formatted()` selects the sector-addressed MMC fixture. The internal SD fixture uses the same sparse FAT32 image, with 983,040 physical 512-byte sectors and the partition at LBA 471,104. `read_sector` still takes an LBA. `Nano::take_emmc` returns the written sectors and retains the card type for a future attachment.

The SD initialization sequence echoes CMD8, uses CMD55 and ACMD41 to advertise ready without the capacity-status bit, assigns an RCA in CMD3, and exposes a standard-capacity CSD with 25 MHz transfer-speed encoding. CMD16 accepts a 512-byte block length. CMD17 and CMD24 take aligned byte addresses and transfer one block. CMD18 and CMD25 support two through eight blocks within the user area. The controller validates the whole range before accepting a transfer.

A batch needs an explicit CMD12 with the stop/abort bit and a zero argument, even after the requested data length has completed. CMD13 reports DATA or RCV while the stop is pending. A successful stop or single-block write gives two busy STATUS samples. CMD13 reports PRG during that interval and returns ready in TRAN afterward. A valid CMD12 can also cancel a batch early. Complete sectors written to the FIFO survive cancellation and reset. A partial sector is discarded.

## Fault injection

Chain fault builders on `EmmcImage::formatted_internal_sd()` before attaching it.

| Builder | Trigger and effect |
| --- | --- |
| `with_stop_timeout()` | The first valid CMD12 returns a response timeout and leaves the batch pending. The host can issue another stop or reset the controller. |
| `with_stuck_busy()` | The first successful stop or complete CMD24 holds STATUS busy and CMD13 in PRG until reset or power-off. |
| `with_data_crc_error(command, lba, after_words)` | The matching data command raises the data CRC interrupt and stops FIFO transfers. |
| `with_data_timeout(command, lba, after_words)` | The matching data command raises the data timeout interrupt and stops FIFO transfers. |
| `with_short_transfer(command, lba, after_words)` | The matching data command signals transfer completion early and stops FIFO transfers. |

The data builders select one fault by command index and starting LBA. The word count is in 32-bit FIFO words and must be below the programmed transfer length. Zero fires at command completion. Match the workload's LBA to leave discovery reads unaffected. Multi-block data faults still require a stop or reset. Faults are one-shot for the attached controller. Reset clears the current transfer and busy state. Faults that have not matched a command remain armed across controller reset. Detaching the image discards the controller's fault configuration.

## Verification and limits

```sh
CARGO_BUILD_JOBS=2 cargo test -p opendac-sim --lib nano::emmc
```

The MMIO tests cover SD discovery and geometry, single-block I/O, two-, four- and eight-block batches, alignment, capacity and user-area bounds, explicit stop, CMD13, interrupted writes, read timeout and short completion, and controller reset and power-cycle recovery. Three MMC regression tests exercise the original fixture.

Busy is driven by STATUS reads and models command ordering. The fixture provides no timing or throughput estimate. Its faults model controller-visible symptoms and whole-sector persistence. The tests exercise SDMMC1 register traffic. Linked USB File replay, removable-media behavior and hardware qualification are outside this lane.

## Linked File replay

With a freshly built player ELF, run `cargo test --offline --locked --release -p opendac-sim --lib -- --ignored linked_music_usb_file`. The internal SD case checks a 24 MHz report and both USB speeds through the same playback, File, DAC and playback sequence used for the 12 MHz MMC control. Both passed with the eb559f5 player. These are digital simulator checks.
