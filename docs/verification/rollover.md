# Linked hardware player replay parity

Run the three pinned playback tests against a locally saved hardware player ELF.
Set `NANO_RX` to its absolute path and run from the repository root.

```sh
export NANO_RX=/absolute/path/to/opendac-hardware.elf
export CARGO_BUILD_JOBS=2
cargo test --release -p opendac-sim --test dual_core \
  linked_irq_full_volume_restart_matches_ffmpeg -- --ignored --exact --nocapture
cargo test --release -p opendac-sim --test audible \
  linked_mode2_unmute_readback_fault_retires_silent -- --ignored --exact --nocapture
cargo test --release -p opendac-sim --test audible \
  linked_mode2_stuck_dma_quarantines_and_mutes -- --ignored --exact --nocapture
```

The restart test also runs the historical 8,193-frame, 96 kHz stereo PCM24
pattern through nominal playback. The synthesized FLAC uses two 4,096-frame
blocks and a final one-frame block. Its source samples are reconstructed from
`df15936:board/hello/live_native_verify.py` in the test and compared slot by
slot. Both fault tests exercise this same short FLAC as well as their existing
19,200-frame FLAC. The unmute test also exercises the prior 9,617-frame
48 kHz WAV case.

Both nominal replays inject 600 µs foreground stalls at the terminal of
each full three-descriptor arm. The 98,305-frame restart fixture keeps enough
source work pending to require executed CAL steps during a foreground stall.
Both replays require at least four effective stalls, zero modeled TX
underruns, a minimum of eight FIFO words at rearm, and at most 25 µs from
IRQ entry to rearm and from
the first post-terminal request to FIFO acceptance. The conservative FIFO
margin uses the firmware's FIFO read in the IRQ and reserves one word for the
slot in flight. The model timestamps requests and accepted FIFO words at
peripheral service boundaries on the 48 MHz clock.

The Python harness used a different CAL and DMA scheduler and different
fault injection triggers. The Rust replay compares the outcomes of unmute
readback and stuck DMA on the equivalent input. Timing bounds apply to
this simulator, whose DMA service can accept words at the same boundary at
which it observes a request. The checks provide simulator evidence only.

On the saved pre-cleanup hardware ELF, unmute readback failed with phase 5
and fault 67, zero source credit and no host PCM. Stuck DMA reached phase 6
with fault 24 and retained channel ownership after the emergency mute. Both
fault tests also passed with the saved Virtual Nano ELF.
The hardware ELF's nominal short replay observed 102 rollovers, five
foreground stalls and 279,974 CAL steps during the stalls. Its maximum
IRQ-to-rearm interval was 712 cycles and its minimum conservative FIFO margin
was 3,882 cycles. Every observed request was accepted at its first service
boundary.

## High-rate playback with low PCM reserve

A v0.5.5 physical Nano report stopped at frame 14,208,480 of 21,443,840 (148.005 s at 96 kHz). NTV1 fault 24 with detail 10 means the IRQ needed a new bank but none was published. The underflow counter includes this condition. The 10,918 µs maximum input transaction is a track-wide maximum. It cannot identify the input latency at the failure or distinguish a slow decoder from an SD delay.

Normally the foreground publishes three 480-frame blocks per bank. If less than one more full block remains buffered, v0.5.6 publishes the complete blocks already available. At 96 kHz this lets the IRQ play 5 or 10 ms of queued audio that would otherwise be private to the producer. A short final block still requires EOF. If no complete block is ready at rollover, playback still faults and mutes.

The register model checks both shortened banks, resumed production and exact retirement. It also checks that true starvation still faults. For full-track simulation set `NANO_TRACK` to a local stereo 24-bit 96 kHz FLAC and install the `flac` command. The optional test checks NTV1 at EOF and compares each digital output slot with the decoded file.

```sh
cargo test --offline --locked -p opendac-board --features audio-engine-output-irq --lib rolling
./scripts/player.sh build
NANO_RX="$(./scripts/player.sh path)" cargo test --offline --locked --release \
  -p opendac-sim --test local_hires -- --ignored --nocapture
```

Virtual SD timing cannot establish whether this fixes the original board. Repeat the same track on a qualified bench unit and retain the complete terminal NTV1 report. No physical or analog result is claimed for this change.
