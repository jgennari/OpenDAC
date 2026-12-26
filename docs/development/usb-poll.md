# Cooperative SD reads for USB File

The removable SD adapter `BatchReader<R>` owns an `OwnedCard<Controller<R>>`
and is available with `audio-engine-output-irq`. Construct it with
`BatchReader::new(card)`. Cooperative state lives with File storage and uses
no space in the playback card handle. The [USB performance plan](usb-performance-plan.md)
describes where the File pipeline can overlap a media read with USB transmission.

## Adapter contract

1. Reserve an inactive, exclusively owned USB bank. Call
   `begin_read_batch(lba, sectors)` with 1–32 sectors. This validates the range
   and reserves the SD controller. The first command is issued by the poll.
2. Call `poll_read_batch(&mut bank[..sectors])` with the same bank on each
   scheduler pass. The driver retains only transfer progress. While the result
   is `Ok(Poll::Pending)`, service USB and keep the bank unpublished. Release
   the bank to USB only after `Ok(Poll::Ready(()))` for the current USB command.
3. On USB reset, command abort or File exit, call `cancel_read_batch()` before
   returning an active bank. Invalidate any bank completion associated with
   the abandoned USB command. Cancellation retires the card when a batch is
   active, even if the read command has yet to be issued. The next SD operation
   requires a freshly prepared and identified session. Cancellation with a
   healthy idle card is a no-op.
4. A poll error discards the whole bank and invalidates the SD session.
   `cancel_read_batch()` or `into_host().power_off_checked()` reports any
   latched retirement failure. Preserve that result in the adapter's release
   status. Use `card_mut()` for synchronous I/O and media checks between
   batches. During an active batch it returns `Error::BatchInProgress`.

## Scheduling and checks

A regular poll runs one command step or handles up to 16 FIFO words. FIFO
backpressure and card busy yield to the scheduler. The 16-word cap uses the
existing single-word controller primitive, with its MMIO and timer cost per
word. Keep the active bank available and poll promptly during USB service.
The hardware phase timers keep running between calls. The controller applies
its existing 20 ms response, 100 ms read data and 500 ms post-stop busy limits,
with the card's poll budget as a fallback for stalled progress.

A single sector uses CMD17. Larger batches use CMD18, validate the exact FIFO
length and transfer-over event, then issue CMD12 and wait for DAT0 before
checking CMD13 for ready transfer state. The polled and synchronous paths share
the controller checks and R1 validation. Fault and cancel cleanup use checked
reset and clock-gate retirement without issuing card commands. That cleanup has
the existing bounded reset settling wait, up to 1,024 timer samples for a
10 microsecond interval.

## Verification

- `CARGO_BUILD_JOBS=2 cargo test -p opendac-board --lib sd::` passed 50 tests.
- `CARGO_BUILD_JOBS=2 cargo test -p opendac-board --features audio-engine-output-irq --lib sd::`
  passed 55 tests.
- `CARGO_BUILD_JOBS=2 cargo test -p opendac-board --features audio-engine-output-irq --test usb_file`
  passed 13 tests on the existing File path.
- Release-mode player Clippy for `thumbv7m-none-eabi` with
  `audio-engine-output-irq` and `-D warnings` passed, including the playback
  memory-layout assertions.

The register model compares bytes and register writes with synchronous reads
for every bank size. It also covers FIFO backpressure, timer wrap and elapsed
time between polls, cancellation across command and data steps, short and extra
data, CRC faults, removal, bad stop and status replies, and failed retirement
readback. USB wiring, linked replay of the polling path, firmware size and
hardware throughput remain to be verified at integration.
