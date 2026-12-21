# Phase 5 on HW 1.0.0

## Nano digital evidence, December 17, 2026

All trials use the native 64 KiB Home menu. The damaged OLED remains deferred. The menu mirror and controls below use Live HID. No SD write operation is available in the firmware.

The Live procedures below document the Phase 5 WAV bench profiles and their screen labels. For current Library selection in the mirror, follow the [v0.2.2 navigation guide](../development/music.md#library-navigation).

- Primary `99794133…`, local readbacks `target/deploy/slots-jkgy7p_5`. The GPIO0 external port read `03fff7fc` with the card inserted, `03fffffc` removed and `03fff7fc` reinserted. Only GPIO0.11 changed. Direction was input, and the mux selected GPIO. No controller transaction was needed for this check.
- Primary `b58f27ef…`, local readbacks `target/deploy/slots-djuingo_`. Both slots verified. The secondary matched stock `20e597ab…`. The menu returned over Live with DAC ID 43 13 10 and all RX64 proofs. First health uptime was 1,300 ms. This includes host enumeration and is not a cold boot measurement.
- SDMMC0 identified 249,737,216 sectors. The Mac reported FAT32 and 249,737,152 sectors for the partition. LBA 0 FNV-1a was `24a3177f` across mounts. Live showed Music, Gracie Abrams, Gregory Alan Isakov, Hozier, Taylor Swift and a second artist page. The Mac directory listing confirmed the folder names. 670 FLAC and 133 MP3 tracks are outside the current decoder. Removal returned to No Card, Retry while absent stayed there, and Retry after reinsertion mounted without a reboot. The owner copied ECHO01.WAV and ECHO02.WAV, both visible on the Nano. The first implementation also displayed AppleDouble sidecars, now filtered.
- The largest successful sector interval observed over these mounts was 6,934 µs using the menu’s 48 cycles/µs SysTick calibration. A typical PCM sector holds only 2,667 µs at the target rate. The stack paint indicated 2,784/4,096 bytes used during browsing. These observations do not bound all cards or workloads.

## WAV on the Nano

The first integrated stream parsed 2,880,000 frames but faulted during startup. The next build split rocker ADC conversion across foreground ticks and kept the pre-unmute check to GPIO. The installed primary for that run was `e9f8d4d7…` (commit `5fa85bd`). Both full readbacks in `target/deploy/slots-azvc_uiu` matched. Loader, Home checksum `c491b213`, RX64 and DAC identity passed.

- Measured from the Mac over Live, entering Music to Card Ready took 246 ms. Opening Folders to seeing Music took 192 ms. From opening Folders through moving to ECHO01 took 369 ms including both framebuffer transfers. Input acknowledgments took 7.77–10.53 ms in this sequence. These elapsed times include host waits and are distinct from internal initialization time or local button response.
- Digital output advanced from ECHO01 (60 s) to ECHO02 (15 s) without a new input. ECHO02 reached 720,000 of 720,000 frames and timed shutdown. Minimum observed TX fill was 13 words and worst refill 3,162 µs on that pass. No media, codec or FIFO fault was reported. A subsequent run held the counter at 589,143 frames during pause, showed volume 14%, resumed and skipped to ECHO02. The stack paint showed 2,960/4,096 bytes. Intermittent HID SET_REPORT timeouts interrupted some observations even as PCM progressed.
- **Scope observation.** The owner reported that ECHO01 looked correct with the scope attached. The source was 1 kHz left and 500 Hz right at 8,192-count peaks. This is qualitative confirmation only. No measured voltage, DC offset, transient envelope, loaded test or independent supply capture was supplied. Keep the jack on the scope and defer listening qualification.

## Earlier page-local firmware limits

The 8,192-byte PCM ring holds 42.67 ms at 192,000 bytes/s. A separate 512-byte staging buffer prevents partial sector publication. Folder and tag scanning stop while the playback queue owns the current page. Click to browse and turn to highlight another entry on that page. Play returns to Now Playing. Switching directories during playback and continuous playback across pages are still open.

Artists, Albums and All Tracks use the current eight-entry folder page, including any folder slots. A page change evicts its tags. The parser consumes only complete INFO lists within the first 512 bytes. Later tags use filename and unknown group fallbacks. Text labels retain up to 31 UTF-8 bytes. Long group suffixes use a 32-bit hash with possible collisions. This bounded view does not provide a card-wide catalog. The firmware never persists metadata to the card.

## RX64 indexed build

The primary `3ae38e62…` passed both slot reads and the RX64 proofs. The owner’s actual card showed Artists → EchoLab → Scope → ECHO01 and ECHO02. Back navigated each parent. Albums → Scope and All Tracks displayed the same tracks. All Tracks playback advanced and completed ECHO02 with a successful timed shutdown. Repeated USB mirror transfers produced 11 SET_REPORT failures in a 66 s sampling window, despite continuing PCM. The direct 440 Hz generator accepted Play afterward. The idle-only SD01 request was rejected during generator activity, returned after the two-second interval, and Live still reported audio available. This establishes digital activity only.

The next scheduler (primary `dae96fa7…`) gives EP0 time to finish pending transfers before an SD read. A stalled USB host cannot block refill below half the ring. Thumb type layouts give 6,008 bytes for media including the 880-byte metadata index, 60 bytes for the shared PCM state and 8,192 bytes for the ring. This leaves 2,124 bytes of the 16 KiB scratch area unused. The linker requires zero bytes of mutable statics. Stack is separate. The load span is 60,400 bytes with 1,040 bytes free before the retained 4 KiB page. The host suite passed 367 tests with two ignored, plus formatting, Clippy, board lint, 12 deployment tests and 8 Phase 5 client tests with two skipped. Linked Thumb replay measured 3,136/4,096 stack bytes for FAT and WAV, and 2,224 for signal Stop.

This build held 9,464 queued frames across two pause samples. After resume, the browser highlighted ECHO02 while the 2,880,000-frame ECHO01 counter continued. Next started the 720,000-frame track, Previous restored the 2,880,000-frame track and Stop returned to ECHO01 with timed shutdown. A mirror read still timed out.

The next change services USB control packets within SD polling and leaves completed commands to the foreground owner. This increases shared PCM state to 204 bytes for 14,404 scratch bytes used and 1,980 free. The RX span is 60,528 bytes with 912 bytes available before the retained page. Linked Thumb replay of a tagged file with a different filename verified Artists, Albums and All Tracks, including Back. Stack paint reached 3,184 bytes for music and 2,236 for signal Stop.

For scope-only regression, create the two fixtures with `cargo run --offline --locked --quiet -p echolab-xtask -- scope-wavs` and place them together on the card. **Historical bench tooling, removed in v0.3.0:** the Python scope-check and timing helpers referenced below were retired; the measurements remain evidence. If a test exits before shutdown, inspect the screen and hold the wheel in Now Playing to stop.

## Concurrent Live and PCM on HW 1.0.0

Commit `b988ca5` installed as primary `2ed8c6a7…` through Loader. Preimages and full post-write readbacks are under `target/deploy/slots-2g8w6aya`. The secondary retained stock hash `20e597ab…`. Home checksum, RX64 proofs and Live DAC identity passed. First health uptime was 1,419 ms, including USB enumeration.

| Observed through Live | Elapsed time |
|---|---:|
| Music selection to Card Ready mirror | 377 ms |
| Opening Folders to first visible directory | 168 ms |
| Opening Folders to first highlighted WAV, including a rotation and two mirrors | 333 ms |
| Play to first nonzero PCM observation | 544 ms |
| Control acknowledgments in the playback sequence | 6.8–21.4 ms |
| Stop acknowledgment | 20.7 ms |
| Stop to observed timed shutdown | 458.9 ms |

Host observations include USB transfers and sampling delays. The first positive sample was already 9,127 frames into the file. The shutdown flag records the end of the protected sequence, not the last audible sample. These are separate from scope timings.

The controls run paused at 9,511 frames, changed volume by one step, resumed, showed ECHO02 while ECHO01 kept advancing, reopened Now Playing and skipped forward and back. Stop returned to ECHO01. The minimum observed FIFO fill was 9 words. No media, codec or PCM error was reported. The 3,229 µs longest observed refill on that run includes time spent servicing PCM and USB.

A second run under repeated Live screen reads reached 2,880,000/2,880,000 and then 720,000/720,000 frames with no intervening input. Both reported zero media, codec and PCM errors. Minimum sampled FIFO was 11 words and worst observed refill 3,231 µs. The largest SD read reported afterward was 3,150 µs. ECHO02 completed timed shutdown. Three SET_REPORT timeouts interrupted host observation. A read-only monitor reconnected without resending inputs. This run demonstrates automatic advance and full frame counts under load, with remaining gaps in USB telemetry. It does not establish glitch-free analog continuity. The physical stack watermark was 3,184/4,096 bytes.

## Recursive catalog

The production scanner traverses directories to depth eight. It saves the position after each completed directory entry, including FAT chain checks. Opening a folder gives it priority over the scan. A metadata step reads at most one sector, and the scanner pauses during playback. The scan continues from saved positions after Stop. Leaving Music preserves the mount and its catalog. Removal invalidates both.

Artists, Albums and All Tracks use up to 32 WAV records and a shared 1,024-byte text pool. Identical strings share storage. A long title or a library with many distinct labels can exhaust the text pool first. A failed insertion rolls back its strings and leaves earlier tracks playable. Folders is independent of both limits. Complete RIFF INFO lists in the first 512 bytes supply metadata. Missing or later tags use fallbacks. The catalog lives in RAM. A persistent cache would require a separate verified nonvolatile region and a way to detect modified files on the same card. Neither the stock slot nor the verification page is available for this.

Live opcode 19 accepts a zero payload and returns 0x93 with IDX1 at bytes 4–7. Five little-endian words at 8–27 report tracks, folders, completion, capacity exhaustion and skipped items. A missing volume returns all zeros. A full index is a partial result. **Historical timing command, removed in v0.3.0:** the retired host timing helper ran from a fresh Home with the two scope fixtures on the card. It used only navigation, diagnostics and mirror reads. Its elapsed times included host transfers. The first observed uptime is distinct from power-on latency.

### First physical scan with the recursive catalog

Primary `459ed3e0…` (firmware commit `9d45ea1`) passed Loader, both full readbacks in `target/deploy/slots-kixzlrgs`, Home checksum `c491b213` and RX64 verification. The Nano reported 14 directories and two indexed WAVs with zero skipped entries and no capacity limit. The directory count includes the root. Unsupported extensions are filtered before counting. The scan was still pending after ECHO01 had been highlighted. Live confirmed Artists → EchoLab → Scope → ECHO01 and ECHO02, Albums → Scope, and All Tracks.

| Host observation on HW 1.0.0 | Elapsed |
|---|---:|
| Select Music to Card Ready | 277 ms |
| Open Folders to visible Music directory | 379 ms |
| Open Folders to ECHO01 highlighted | 622 ms |
| Last incomplete scan sample from Music selection | 1,514 ms |
| First complete scan sample from Music selection | 1,636 ms |
| Reenter Music from Home | 182 ms |
| Reopen Folders to visible directory | 221 ms |

The physical stack watermark was 3,184 bytes and longest reported sector interval was 2,979 µs. An idle control run read 80 coherent Home frames in 19.9 seconds without errors. A full mirror took 225 ms median and 411 ms maximum. This is a host round trip over 16 pages and two status requests. It does not measure local input feedback. Playback stress with the updated EP0 ordering needs a scope run.

### Queue and USB ordering build on HW 1.0.0

Firmware source `446fc6c`, primary `48613d60…`. The readbacks in `target/deploy/slots-bdcilfkm` matched the previous primary and stock secondary before installation, then the new primary and unchanged stock secondary afterward. During reset, the deployment client rejected a USB identity observation. Once the device was fully enumerated, the original port 0x01100000 had a new, unique EchoLab Live instance. The deployment client's device, Home checksum, DAC and RX64 checks passed on recheck. No further flash write was needed. See local `health-rechecked.json`.

| Physical result via Live | Measurement |
|---|---:|
| Music selection to Card Ready | 308 ms |
| Folders to first visible directory | 177 ms |
| Folders to ECHO01 highlighted | 333 ms |
| Last incomplete catalog observation | 1,335 ms |
| First complete catalog observation | 1,592 ms |
| Repeat Music entry | 155 ms |
| Repeat Home to folder page | 308 ms |
| Largest observed sector interval after browsing | 3,096 µs |
| Stack watermark after browsing | 3,152 / 4,096 bytes |

The catalog again counted 14 directories and two WAVs without exhaustion. The device showed nested artist folders, restored Music on Back and found both WAVs through Artists → EchoLab → Scope. Folders restored the prior ECHO01 highlight after visiting Albums and All Tracks. These measurements include HID polling. Neither the initial uptime nor the mirror transfer duration measures cold boot to interaction.

The queue records up to eight entries from a folder page or 32 stable catalog slots, plus the origin needed for Stop. The browser can service directory reads during playback while the queue has a full reserve. Background catalog scans remain paused. Folder order is limited to the captured page and Now Playing keeps a 24-byte UTF-8 title prefix for these rows. The linked image uses 59,468 bytes before the retained page and 15,988 bytes of scratch including the PCM ring. No mutable statics are linked.

**Offline evidence.** The deployment replay queued SET_REPORT after both USB status directions, opened a second folder while the original track continued, verified 1,945 PCM frames, and restored the original folder on Stop. The peak emulated stack was 3,544 bytes. The legacy source, buffer, matrix and edit checks use their own diagnostic builds. The workspace passed 370 tests with two ignored hardware round trips.

**Pending historical checks for this Phase 5 build, removed in v0.3.0.** Reconfirm the scope setup before playing audio. Start in root Folders with ECHO01 highlighted. The retired scope-browse, continuous scope-check and scope-removal scripts were no longer part of the tree in v0.3.0; their described checks were for the independent queue, repeated Live frames through automatic advance, and card removal/reinsertion with the owner ready. Restore the starting highlight between runs. The earlier scope observation and the three earlier USB timeouts belong to the preceding firmware.

## Live observations

Version 1, opcode 17, all-zero payload, returns 0x91 with SD01 at bytes 4–7. Little-endian words at 8–43 are GPIO0 level and direction, GRF +4, +0x20, +0x24 and CRU +0x30, +0x84, +0x98, +0xc4. Words at 44–63 are mount stage, card sectors (low word), worst read µs, LBA 0 FNV-1a and stack watermark in bytes. Stage 4 indicates the last successful mount. During errors the third word gives a failure code and the fourth may hold the last command. Use the current mirror to determine presence. Unavailable during active TX.

Opcode 18 returns 0x92 with PCM1 and eight little-endian words starting at byte 8. They give frames queued, file frames, minimum TX words sampled, media error, longest refill call in µs, codec error, FIFO error and timed shutdown flag. Frame counts are digital evidence. Check the physical jack separately.

## Earlier offline results


The standalone UI and simulator open silently to Music, with Folders highlighted. The board player model uses the same UI for folder browsing, album and artist navigation, track selection, and playback controls. Folder traversal can reveal the first track before indexing completes. The captured list determines playback order when the browser moves or the index changes. See [simulator Music](../development/music.md), [board player integration](../firmware/board-library.md#standalone-player), and [WAV INFO and limits](../firmware/music-index.md).

## Earlier offline verification

- `cargo test --workspace --offline --locked` passed in the merged workspace with 401 tests and 2 ignored hardware round-trip tests. The headless OLED smoke command also produced a 128 × 32 PNG. Host coverage includes the headless Music flow, playback with modeled output, controls and cursor restoration, bounded tag parsing, FAT cycles, and card replacement.
- Formatting, strict workspace Clippy with all targets and all profiles in `scripts/lint-board.sh` passed after integration. The fixed-size queue snapshot has a local exception for `large_enum_variant` because the board has no heap.
- The optimized 4,096-entry fragmented FAT fixture made its first entry available after 2 sector reads and completed after 768. Opening the selected WAV by its entry reached the first PCM in 2 additional reads, compared with 16,642 for the eager diagnostic path on the same large fixture. These are synthetic host measurements. [Fixture and tests](../../board/tests/fat_library.rs)
- Both embedded libraries compiled for `thumbv7m-none-eabi` with Rust 1.96.0. The size-optimized Thumb images below linked with LTO. The spans include alignment padding and exclude non-loadable ELF metadata.

| Diagnostic build | Loaded span | Remaining image space |
| --- | ---: | ---: |
| Legacy menu, 16 KiB, CI `s` profile | 15,004 bytes | 1,380 bytes |
| Phase 4 Live Bench, 32 KiB, `z` profile | 30,068 bytes | 2,700 bytes |
| Phase 4 Live Bench64, `z` profile | 30,472 bytes before the proof page | 30,968 bytes before the 4 KiB proof page |

The 64 KiB build also contains the separate 4 KiB proof page. These are offline linker and size checks. Unicorn and pyelftools were unavailable in that earlier run. See the earlier [Phase 4 offline Bench evidence](../development/bench.md#phase-4-offline-evidence) and [firmware size history](../firmware/firmware-size.md#64-kib-hardware-trial).

The December 17 offline replay of Music-first Home passed the legacy profile (9 frames, 171 transactions) and rocker profile (21 frames, 363 transactions per working-ADC run). Both passed the two display NACK cases. The stuck-ADC rocker run matched 9 frames.

## Remaining gates

- Verify the 32-track catalog limit on physical media with more than 32 WAVs, including continued folder access after capacity is reached. Extend folder playback beyond the current eight-entry queue. The [Thumb player budget](player-budget.md#cortex-m3-memory-and-library-capacity-5c) records the current object-storage and placement constraints.
- On the Nano, measure cold browse and first PCM, stop and refill latency, and underruns under OLED and Live load. Test corrupt-input recovery, removal during playback and reinsertion. Use the [read-only SD interface](../firmware/sd.md), [FAT scheduler and bounds](../firmware/fat.md#scheduling-a-browser), and [Phase 4 buffered qualification](../firmware/stream.md#phase-4-buffered-qualification).
- The menu64 build targets 48 kHz stereo PCM16 WAV. The [menu96-flac candidate](../firmware/board-library.md#native-flac-firmware) adds FLAC in offline replay. The [integrated build](../firmware/firmware-size.md#integrated-player) also includes [MP3 playback](../firmware/board-mp3.md). See the [codec budget and decision](player-budget.md#offline-codec-comparison-5d) and the [Library and control checks](../../ROADMAP.md#library-and-controls).
