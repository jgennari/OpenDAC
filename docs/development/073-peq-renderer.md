# Local playback PEQ renderer

CAL renders validated, left-justified stereo PCM once, before publishing its
mailbox slot. FLAC, native MP3, MP3 converted to 48 kHz, and 48 kHz stereo PCM16
WAV use this boundary. WAV uses the same bounded read protocol as the compressed
formats, with SD and FAT still owned by Core A. The reserve packs the rendered
PCM to 24 bits. Core A owns staging, DMA submission, pause and codec gain.
A rejected mailbox offer retains identical samples and metadata for retry.
Silence and signal tools bypass PEQ. Source peaks are measured before PEQ and
reported when a mailbox slot enters the reserve.

`Slot::native_set_peq` accepts a prepared bank, output rate and unique nonzero
revision. The controller approves level increases and queues retained trim
when a track opens. CAL acknowledges readiness while the route is muted and
waits for its first command before reading audio. An active startup bank fades
in from silence, while neutral bypass preserves all source bits. Coefficient
edits fade out under the stricter trim before switching banks. Core A
coalesces edits while a settled revision is still crossing into DMA staging.

CAL publishes the settled revision with the PCM slot. Core A tracks its end
frame through the reserve, including a DMA block that straddles a track
boundary. A same-rate successor starts with fresh filter histories and the
last admitted bank or retained fallback. The old track's queued PCM keeps its
original samples and metadata. Wait for `Slot::native_peq_status` to report the
requested revision after DMA retirement. The I²S FIFO can still hold the tail
of a retired block. Clip counts measure output saturation. An internal rail
silences the affected mailbox slot and the next slot starts on retained trim
with ERR.

## Timing and arena limits

The ten-band kernel is admitted at 44.1, 48, 88.2 and 96 kHz. CAL's local
192 MHz SysTick measures each DSP offer. A cascade that exceeds three quarters
of its PCM production window for a block of at least 32 frames triggers
retained trim and SKIP at the next mailbox boundary. The budget also covers
CAL configuration and source peak work. The check excludes the decoder, and
PRF1 still reports the peak decoder poll separately. The fast Cortex-M3
kernel measured 619 modeled cycles per stereo frame at −6 dB in the isolated
ten-band benchmark. That benchmark excludes decoder bursts, Core A and shared SRAM
contention. Mixed-format Virtual Nano playback and physical timing have
separate qualification requirements.

Core A publishes the latest DMA retirement count after foreground service
and during codec volume callbacks at high rates. The count comes from
the IRQ snapshot and stays continuous across same-rate track handoffs.
Queued PCM is the accepted count minus retired frames. The guard observes
only primed, running PCM. Startup, pause, rebuffering, final drain and stop
are inactive. A new decoder on the same renderer keeps the DMA timeline.

At 88.2 and 96 kHz the ten-section path also compares PCM production with
DMA retirement across full decode bursts. A cumulative loss of two DMA
blocks over at least two losing windows switches the stream to retained
trim and SKIP only if queued audio has fallen below 5,536 frames (one
4,096-frame burst plus three DMA blocks). Startup and pause do not count toward this deficit. This
guard measures supply including input waits. It cannot recover samples
after an underrun.

Core A reads aligned playback sectors directly into the compressed ring.
At high rates it polls for up to 512 µs per foreground slice, or 1 ms
when the ring needs urgent service. CAL requests up to 1,024 bytes of
sequential FLAC data after metadata and can decode buffered samples
while the next request is outstanding.

Run the linked SD stress, rate transition and wire-reference tests with
`NANO_RX="$(./scripts/player.sh path)" cargo test --offline --locked --release -p opendac-sim --test peq_matrix -- --ignored --nocapture`.
The distribution verifier runs the same matrix and the playback editor
tests against the staged ELF.

The ABI 2 context retains its original mailbox offsets. The 2 KiB PEQ
reservation at `0x0100d400..0x0100dc00` follows the decoder workspace in
HIGHRAM0. It contains the fixed-width command cell, per-slot metadata, and CAL's
engine and state. A single atomic flag transfers command ownership, and the
existing PCM-ready flags transfer slot metadata with the samples. The
reservation is initialized while CAL is held in reset. Compile-time checks
separate the vectors, unchanged 8 KiB stack, mailbox, decoder workspace and DSP.
Startup reads back the DSP tail and stack floor guard before releasing CAL.
Retirement checks both guards again after verified reset and scans the
painted stack. For a successful local session, stack-only SD01 replies
include a CAL1 marker at bytes 44–47 and the maximum measured stack use
in bytes at 48–51. Gapless playback keeps the largest measured value across
its workers. MSP and PSP fields retain their existing offsets.
The linked Core A memory check derives the staging and reserve sizes from the
ELF and requires at least 4,800 packed frames before DMA and compressed input.

## Diagnostic words

`Slot::native_peq_profile()` returns fourteen little-endian `u32` words for a
separate versioned diagnostic report. PRF1 keeps its existing layout.

| Word | Meaning |
|---:|---|
| 0 | Output rate in Hz |
| 1–3 | Settled revision in the most recently completed staging block, latest DMA-published revision, latest DMA-retired revision |
| 4 | Retired mode in bits 0–7, ramp in progress at bit 8, retired section count in bits 16–19, minimum published unretired source frames in bits 20–31 (`4095` if unavailable) |
| 5–7 | Peak CAL DSP mailbox slice, CAL DSP time allocated across 480-frame playout blocks, and peak Core A renderer service, all in 48 MHz-equivalent cycles |
| 8 | Peak direct DMA poll gap in µs |
| 9 | Peak block start-to-publication in µs, including the time an early linked block waits in a private bank |
| 10 | Peak from first rejected publication attempt to DMA block acceptance in µs |
| 11–12 | Cumulative output overloads and internal rail events |
| 13 | Minimum ring plus staging in low 16 bits, deadline-miss flag at bit 16, underruns in bits 17–23, unavailable-publication observations in bits 24–31 |

The published-reserve minimum starts after the first source block retires and
excludes EOF drain. Mode values are Off 0, Wet 1, Dry 2, Skip 3, Error 4. A
failed DMA cleanup keeps the live snapshot accessible. Confirmed cleanup
retains the report while releasing the live status.

Targeted host verification:

```sh
CARGO_BUILD_JOBS=2 cargo test --locked -p opendac-board --features audio-engine-output-irq --lib decode_core
CARGO_BUILD_JOBS=2 cargo test --locked -p opendac-board --features audio-engine-output-irq --test native_pipeline --test peq_control
```

The tests cover ten-band results against the shared Engine at all native
rates, injected CAL timing fallback, gate and Stop, history reset, neutral WAV
with fragmented reads, converted MP3 and revisions following DMA retirement.
The linked memory test also checks the absolute HIGHRAM0 reservation and
independently derives PCM reserve bounds from the linked symbols. Use the
paired firmware build and Virtual Nano for linked system coverage. Record the CAL stack watermark and measure sustained 88.2/96 kHz playback under concurrent control
and storage activity, and analog output on the device before claiming
hardware qualification.
