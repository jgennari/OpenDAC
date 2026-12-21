# Native SD reads during DMA playback

At 88.2 and 96 kHz, 16 queued I²S words cover about 91 and 83 µs respectively. The regular player's sustained bench run recorded a 2.415 ms peak sector read. Its one-bit 12 MHz transfer takes about 341 µs for the 512 payload bytes alone. A synchronous CMD17 can therefore span a DMA completion even on a responsive card. Stock dispatches DMAC1 completion from an interrupt. The experimental native transport polls on Core A. [Bench timing](player-stop.md#sustained-sd-playback-result) · [SD controller](sd.md#protocol-and-bounds) · [Stock DMA completion](../hardware/dma-audit.md#completion-and-ownership)

## Integration

1. Identify the card with `OwnedCard::init_owned` while audio is idle. Wrap it in `sd::StreamingCard::new`, mount it with `OwnedFat32`, select one `FileCursor` and read STREAMINFO. The wrapper delegates to the existing synchronous sector implementation during setup.
2. Interleave transport service with one `Track::poll_sd(&mut volume, &mut cursor)` per visit. For a native session, use `session.poll_input(|offset, dst| native_pipeline::poll_sd_file(&mut volume, &mut cursor, offset, dst))` between calls to `session.poll()`. The helper switches the card to polled reads on its first call. Keep that mount dedicated to the same file cursor across pending reads.
3. The adapter advances idle/issue, response, or one bounded FIFO poll per call. The target controller reads up to 16 words per FIFO poll. Pending SD and FAT steps leave the mailbox request outstanding, and the same offset is retried. The card retains a private 512-byte sector until clean completion, then copies it into FAT's sector cache. Removal, controller faults and timeouts invalidate the card. The audio and SD paths use separate mutable borrows, and no mailbox or FAT destination borrow survives a pending read.
4. Stop scheduling storage after cancellation or a terminal outcome. After playback has finished with the mount, call `volume.into_device().shutdown()` to abort any unfinished command and recover the host. The controller powers down the slot request as part of abort. Prepare the recovered host and mount again before using it for another track.

## Evidence and qualification

The native pipeline test mounts a modeled FAT32 card, decodes a 24-bit 96 kHz FLAC and inserts a 6 ms data wait on one CMD17 while DMA is active. The 32 µs foreground cadence lets DMA rearm while the request is pending. The test checks one CMD17 for the delayed sector, all 36,864 packed PCM frames, clean EOF and zero modeled underflows. SD unit tests also verify that partial data is withheld on removal, controller fault and timeout.

```sh
export CARGO_TARGET_DIR=target/exp-sd-rearm
cargo test --offline --locked -p echolab-board --lib sd::
cargo test --offline --locked --release -p echolab-board --test native_pipeline -- --include-ignored
cargo check --offline --locked -p echolab-board --lib --target thumbv7m-none-eabi --features live-player
```

The PCM checks with the two original recordings use fragmented memory reads. On the Nano, measure the longest gap between DMA service calls and the actual residual TX FIFO depth at both rates with SD, UI and USB active. Measure the longest gap between SD FIFO polls and confirm it can sustain the selected wire rate and avoid controller timeouts. A CMD17 can still outlast the buffered PCM reserve and cause starvation even when polling keeps DMA rearm timely. Keep the experimental route gated on these checks and the clock, Core B, DMA and codec qualification. [Pipeline qualification](native-pipeline.md#nano-qualification-still-open)
