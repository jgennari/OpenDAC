# v0.6.0 playback and storage matrix

December 29, 2026. [Installed private player da80e99](v060-installed.md) on one HW 1.0.0 Nano, empty jack, one backed-up 127.9 GB SDXC card, macOS and a single USB Control client. Raw reports stayed private. These are digital observations. See [fixture generation](../development/060-fixtures.md) for file formats, exact counts and host validation.

## Signal tools

| 48 kHz run | Credited / expected frames | NTV1 samples in loop | Start command to observed stop |
| --- | ---: | ---: | ---: |
| Noise | 96,000 / 96,000 | 12 | 3.35 s |
| Sweep | 480,000 / 480,000 | 55 | 11.31 s |
| Bench Test, early Back | 130,080 / 1,440,000 | 14 | 4.31 s |
| Bench Test, full restart | 1,440,000 / 1,440,000 | 155 | 31.30 s |

Host intervals include startup, status polling and cleanup. Early Back included a 950 ms wait. All four terminal reports returned phase 4, zero first fault, underflow, cleanup fault and renderer detail, and timed shutdown (NTV1 word 13 bit 31). The [shutdown path](../../board/src/bin/player/native_output.rs) checks the linked mute register before and after headphone power-down. The [player](../../board/src/bin/player/native.rs) publishes the timed flag on successful retirement. This is indirect readback evidence. The host cannot independently measure analog silence. MSP and PSP readings were 112 and 6,464 bytes on each run.

## USB File

With both disks mounted at 480 Mb/s, created a new SD folder containing the 24 fixtures and three random 8 MiB files. Writes included fsync. After ejecting both disks and remounting, all 27 SHA-256 comparisons passed. Both volumes ejected normally again. Each IO01 report showed SD width 4, internal clock 24 MHz and two reset observations. Internal writes stayed at one sector per call.

| Measurement | File 1 | File 2 | File 3 | Median |
| --- | ---: | ---: | ---: | ---: |
| SD write MB/s | 1.351 | 1.882 | 1.854 | 1.854 |
| SD fresh read MB/s | 4.454 | 4.346 | 4.347 | 4.347 |

The [earlier single-card trials](../development/usb-width.md) measured medians of 2.190 MB/s for one-bit reads and 4.018 MB/s for writable four-bit reads. This run reached 1.98 times the historical one-bit rate. Firmware and file placement differ. The current driver automatically selects four bits on this card. No one-bit override was used. The write median remained below the provisional 4 MB/s target.

The write session completed 84,960 SD sectors in 2,990 calls. The fresh read session completed 97,404 SD sectors in 3,463 calls. These counts include filesystem activity. They show multiblock operation, without tracing individual commands on the bus.

## SD playback

With Auto Advance off, all 14 six-second MP3 files (mono and stereo at 8, 11.025, 12, 16, 22.05, 24 and 32 kHz) reached phase 4 with exactly 288,000 output frames at 48 kHz. The first trial compared output credit against source count in error. The complete matrix then used the manifest's output count. All terminal profiles reported zero misses, faults, underflows and cleanup errors. This checks conversion rate and duration. Sample values and channel mapping require separate evidence.

For each longer fixture, a short run read the OLED repeatedly and sent Back after six seconds. A second run polled NTV1, read the OLED and repeatedly selected the library, moved the cursor in both directions and returned with Play. All three reached exact EOF. The table gives host time from sending Back to first observed phase 4 in the short run and PRF1 counters from the full run.

| Source | Back to phase 4 | Credited frames | Decoder peak | SD peak | Minimum software reserve |
| --- | ---: | ---: | ---: | ---: | ---: |
| 44.1 kHz MP3 | 519 ms | 1,984,500 | 10,505 µs | 2,868 µs | 112,086 µs |
| 48 kHz WAV | 556 ms | 2,160,000 | unavailable | 4,548 µs | 94,250 µs |
| 96 kHz FLAC | 668 ms | 4,320,000 | 231 µs | 8,205 µs | 34,000 µs |

All six runs reported MSP 112 bytes, PSP 6,464 bytes and zero deadline misses. The host timings include USB and polling overhead. Each malformed MP3, WAV and FLAC header displayed Audio Error and left the previous finished NTV1 record intact. Back dismissed each error. A subsequent valid 8 kHz mono MP3 reached the full 288,000 frames.

With Auto Advance restored, the four-file album played three times with status polling and OLED reads. Each pass showed three distinct frame-count starts at 48 kHz with totals of 96,000 each, then a rate change to 44.1 kHz and exact EOF at 88,200 frames. No sampled fault, underflow, cleanup error or terminal miss was reported. This does not establish gapless wire output.

## Catalog navigation

With 44.1 kHz MP3 playing, USB Select switched to browsing. The host navigated from Files to Artists, turned ten steps forward and back, then repeated the exercise in Albums. The host sampled NTV1 before each action and after reading the OLED. All eleven paired observations advanced, from 344,640 frames before the first action to 808,320 after returning to Now Playing. Back stopped at 811,200 frames with no reported fault, underflow or cleanup error. The card had been remounted after both File sessions. Direct catalog RAM contents and clock routing are checked in the [linked simulator](../development/060-core.md). The physical USB observations cannot detect all possible writes to shared RAM.

## USB power transitions during playback

The operator unplugged USB while browsing during playback, moved the list with the wheel and saw the USB icon return on reconnect. The host saw the device disappear for about 13 seconds. BAT1 counted two edges and retained a detached ADC sample of 876, then reported 886 connected. The earlier browsing and playing samples were 1,003 and 965. The last pre-disconnect sample was a running 44.1 kHz MP3. On return the 48 kHz WAV had stopped at 99,840 frames with no fault. Auto Advance was enabled. These snapshots cannot locate the track change relative to unplug. The [Control handler](../../board/src/bin/player/device/usb_control.rs) requests Stop on session loss or bus reset. Playback did not continue across the test.

In a second run the operator started Sine Tone on battery, changed frequency, paused and resumed. USB was absent for about 63 seconds. On return BAT1 counted four cumulative edges, the last detached reading was 882 and the connected reading was 886. The stopped 48 kHz session had credited 1,529,280 frames (31.86 seconds), with no fault. The operator saw tearing during frequency changes and intermittent two-click steps. Repeat on updated firmware for sustained playback and physical controls.

## Card removal during FLAC

USB Control showed 44.1 kHz FLAC progressing to 3,486,240 of 8,572,005 frames. On removal the operator and the OLED mirror both showed Card Removed. Phase 5 retained 3,710,400 frames and first fault 20 (16 plus the [worker SourceFault code](../../board/src/decode_core.rs)). The [status report](../../board/src/bin/player/media/playback.rs) preserves a native error before falling back to the card-removal code 0xf1 recorded in the earlier trial. Underflows, cleanup errors, renderer detail and deadline misses were zero. Decoder and SD peaks were 346 and 8,979 µs, minimum reserve 100,136 µs. The terminal count stayed unchanged across subsequent idle queries.

After reinsertion, both Artists and Albums repopulated. The host returned to Files, opened the SD fixture folder and selected a 48 kHz WAV. Until the explicit start the status remained at phase 5 with 3,710,400 frames. The WAV advanced through 45,120, 72,960 and 102,240 frames. Back stopped it at 135,360 with no fault, underflow, cleanup error or deadline miss. The Nano stayed in the same boot. Together the OLED and USB checks show no automatic queue restart. [Linked removal tests](../development/060-storage.md) check the peripheral teardown and silent wire separately.

## Read-only USB File removal

The host armed IRD1 0x80 and checked macOS media and volume read-only flags on **both** disks before the removal signal. Seventeen uncached 8 MiB SD reads matched the three local files over 32.17 seconds. The operator removed the card during the next read. macOS kept the SD volume mounted and the read remained pending for over two minutes. The SD driver count stayed at 155,776,000 bytes read. A separate uncached read of the internal 20-byte settings file returned in 63 ms. The internal read count rose from 2,164,736 to 2,190,336 bytes. Both drivers reported zero writes. Internal Storage ejected normally. The ordinary SD eject also waited. The host continued to show the same File device instance. This failure differed from the earlier dual-volume stall because the second disk remained usable.

The pending read returned Resource busy at 204.336 seconds from the start of the loop, about 172 seconds after the last success. The script then tried to reopen the already ejected internal disk and found no mount. The separate successful settings read above preceded eject. On USB disconnect macOS recorded 27 SD read errors and zero writes. StorageKit dissented from the SD eject. Both mount points disappeared. Reconnecting brought File back without mounted disks.

Play is ignored in File. A second disconnect with a wheel hold while unplugged still returned to File. The host confirmed no mounted disks and zero I/O on the new device instance before the requested ten-second wheel restart. The operator saw Home. Control reported 8.706 seconds uptime, flags 3, no crash and a cleared IO01 report. No pre-reset firmware counters were accessible during the lock. Keep internal writes at one sector per call.
