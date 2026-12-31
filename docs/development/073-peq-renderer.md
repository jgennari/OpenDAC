# Local playback PEQ renderer

The native renderer applies the shared fixed-point engine after PCM unpacking.
WAV and CAL-decoded music use the same staging path. Only new source frames go
through DSP. DMA backpressure retains staged samples and retries the copy
without applying filters twice. Generated silence and signal tools bypass this
path. Source peaks remain pre-EQ.

The controller prepares banks outside DMA service and passes
`PeqRequest::from_prepared` to `Slot::native_set_peq`. Pass the output rate, a
unique nonzero revision, and the count of enabled, nonzero-gain sections used
to prepare the bank. Effective preamp and safety preamp use tenths of a decibel.
The controller owns approval of any level increase and submits retained
attenuation when a stream starts while it prepares the new rate. The renderer
coalesces edits at block starts, resets filter history at the accepted
source-frame boundary for gapless tracks, and keeps startup, pause, unmute and
codec gain under the existing playback control.

Wait for `Slot::native_peq_status` to report the requested revision. Its
acknowledgement follows DMA retirement of a block whose target has settled.
The I²S FIFO can still hold the tail of a retired block. Clip counts reflect
output saturation measured by the engine. Internal rails are tracked
separately. A rail causes the affected slice and rest of the block to go
silent. The next block starts from retained safety trim and reports ERR.

## Timing and arena limits

At 44.1 and 48 kHz the renderer permits a complete cascade and bounds each
processing slice to eight stereo frames with up to four sections or four
frames with more sections. A measured DSP block exceeding half its nominal
audio time triggers retained trim and SKIP at the next block boundary. The
threshold is held until the session ends. At 88.2 and 96 kHz the renderer
accepts trim-only processing and routes requests for a cascade to retained
trim and SKIP. The scheduling limits are experimental. Hardware timing and
analog output qualification remain open.

The engine and request state occupy part of the codec arena's PCM reserve.
The DMA storage, staging, timer and compressed read-ahead retain their
sizes. The offline memory gate verifies the aligned allocation against the
actual Thumb symbols and requires at least 4,800 packed stereo frames before
staging, DMA banks and compressed input. The retired diagnostic snapshot
reuses the inactive renderer slot so USB can reuse the codec arena after
release. The isolated paired build measured 2,248 bytes of PEQ state and
four bytes of alignment padding, leaving 4,849 packed stereo reserve frames.
Core A had 38,128 bytes from low RX to the high page and the CAL RX image used
39,256 bytes. The build preceded controller integration.

## Diagnostic words

`Slot::native_peq_profile()` returns fourteen little-endian `u32` words for a
separate versioned diagnostic report. PRF1 keeps its existing layout.

| Word | Meaning |
|---:|---|
| 0 | Output rate in Hz |
| 1–3 | Settled revision in the most recently completed staging block, latest DMA-published revision, latest DMA-retired revision |
| 4 | Retired mode in bits 0–7, ramp in progress at bit 8, retired section count in bits 16–19, minimum published unretired source frames in bits 20–31 (`4095` if unavailable) |
| 5–7 | Peak DSP slice, accumulated DSP processing per block, and complete renderer service, in 48 MHz SysTick cycles |
| 8 | Peak direct DMA poll gap in µs |
| 9 | Peak block start-to-publication in µs, including the time an early linked block waits in a private bank |
| 10 | Peak from first rejected publication attempt to DMA block acceptance in µs |
| 11–12 | Cumulative output overloads and internal rail events |
| 13 | Minimum ring plus staging in low 16 bits, deadline-miss flag at bit 16, underruns in bits 17–23, unavailable-publication observations in bits 24–31 |

The published-reserve minimum starts after the first source block retires and
excludes EOF drain. Mode values are Off 0, Wet 1, Dry 2, Skip 3, Error 4. A
failed DMA cleanup keeps the live snapshot accessible. Confirmed cleanup
retains the report while releasing the live status.

Run `CARGO_BUILD_JOBS=2 cargo test --locked -p opendac-board --features
audio-engine-output-irq --test native_pipeline --test native_source` for host
coverage. It includes exact bypass wire fixtures, short final blocks,
pause/resume, revision coalescing, high-rate safe trim and a history reset
inside a gapless block. Run `./scripts/player.sh build` to check the paired
Thumb images and verify arena layout. These checks do not measure physical
playback timing.
