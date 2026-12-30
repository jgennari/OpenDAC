# Nano USB modes

The player firmware (`virtual` and `hardware`) offers **USB** on Home. Use the wheel to highlight a mode, then click to select it. In USB DAC, hold the wheel for Back or press and release Play to return to USB Control. In USB File, eject both volumes on the host and wait for automatic return. If the display says Ejected, hold the wheel for Back. File ignores Play and blocks Back while the host owns the media. Each change briefly disconnects the device so the host can enumerate the selected interface. USB Control is the boot default.

| Mode | Host interface | What the Nano does |
| --- | --- | --- |
| USB Control | OpenDAC Live vendor HID | Serves the Connected Device controls, display mirror, and software Loader command. Local playback remains available. |
| USB DAC | Echo Nano DAC, USB Audio Class 1.0 | Receives stereo PCM16 at 48 kHz through an adaptive isochronous OUT endpoint. The host selects the audio output and starts playback. |
| USB File | Echo Nano File, USB Mass Storage | Shares microSD (LUN 0) and the [validated internal FAT32 partition](../development/internal-storage.md) (LUN 1) with synchronous sector writes. The card’s write-protection flags take precedence. |

Selecting DAC or File releases the local player and closes its SD session. The DAC waits for an active streaming alternate setting and buffered host PCM before opening the output. On entry, USB DAC inherits the current player gain, including any reduction from Volume Limit. It uses the same guarded DAC startup and mute sequence. Initial host packets can be dropped while the codec powers up. The stereo queue compensates for small differences between the USB and I²S clocks. Stopping the stream, suspension, cable removal or leaving the mode silences output. Leaving File disconnects the USB disk and releases the SD controller. Eject all mounted volumes on the host before leaving File or removing the card. File waits at least 750 ms after the last accessed disk finishes ejecting. Once every offered disk has ejected, it returns to the USB menu in Control between commands. Status polling does not restart the timer. Unmount alone may leave a disk attached. If a second disk was never mounted, the manual wheel exit remains available after all accessed volumes have been ejected. A reset before the eject status completes does not count as an eject. While the host owns a disk, the normal wheel exit and standby hold are disabled. See [transfer and eject tests](../development/scsi.md). An unavailable disk reports no medium. Insert a missing card and re-enter File to open it.

Turn the wheel while connected or streaming to adjust the shared player volume. The [volume overlay](../development/055-ui.md) shows the limit and current percentage. The stereo meters and peak markers show the input before the gain ramp. Hold the wheel to leave USB DAC.

Loader recovery is still available through the USB Control command and the Nano's physical Loader entry. The alternate modes use USB class requests and must be exited before sending the Loader request. See [Loader return and recovery](usb-loader-return.md).

After leaving DAC, run `target/debug/opendac-sim --device-dac` in USB Control to read [DAC1](../development/070-dac.md). Record it before restarting or entering DAC again. For a [timed run](../development/070-hostdac.md), start the qualifier in Control before selecting DAC. At the return prompt, tap Play and release while the host is still streaming. Control must return within two minutes.

USB Control can report this boot's successful idle and forced settings saves. See the [CFG1 report layout and verification](../development/060-idleproof.md).

![USB menu, mode choices, hardware status examples and local previews](../simulator/screens/usb-modes.png)

## Verification

The host tests cover descriptor lengths, PCM queue behavior and SCSI command parsing. The [linked ARM replay](../development/055-audio.md) checks gain changes and uninterrupted digital output during OLED redraws. It exercises USB Control to USB DAC re-enumeration, UAC alternate settings, stereo USB PCM in the I²S slots, codec remute and the guest's return to USB Control. The model substitutes for the Nano PHY, codec and SD hardware. One Mac enumerated the physical DAC and scheduled 48 kHz audio. [Host observations](../verification/v070-matrix.md) do not establish continuous output from the Nano. Windows and Linux physical USB checks remain open.

```sh
cargo test --offline --locked -p opendac-board \
    --features player --test usb_personalities
```

The DAC interface follows [USB Audio Class 1.0](https://www.usb.org/sites/default/files/audio10.pdf). The polled DWC2 OUT recovery follows the global OUT NAK and endpoint disable sequence documented in the [Linux DWC2 peripheral driver](https://kernel.googlesource.com/pub/scm/linux/kernel/git/bpf/bpf/+/d1f854ac240ea3928a99294390048e9b2aa6fa0e/drivers/usb/dwc2/gadget.c).

## DAC error recovery

A packet timeout while streaming shows E90 after the route has muted and retired cleanly. Click to return to waiting for PCM. A fresh stream can also recover automatically. A lost USB session after connection prompts a cable check. Startup and output faults offer no retry and display a diagnostic code when available. Hold the wheel to exit any error. The fixed-rate descriptor has no sample-rate control, so the device cannot infer a host rate mismatch from missing packets. The [rate guidance](../development/056-usb-dac-errors.md) is tested with an explicitly supplied cause.

The linked replay above also stops sending packets with the streaming alternate selected, checks mute, TX shutdown and the E90 frame, clicks retry, then checks resumed stereo samples and exit. The host UI tests cover retry enabled and disabled for the same code and hold-to-exit across all four screen layouts.

## File transfer timing

The original build enumerated on macOS as Nano SD Reader with a 127.9 GB FAT32 card. FSKit timed out after 20 seconds during volume activation, before Finder could show the disk. This observation does not establish filesystem damage.

File selects the native 24 MHz SD clock after initialization and attempts [High-Speed negotiation](../development/0513-hs.md). Each 512-byte OUT transfer accepts eight Full-Speed packets or one High-Speed packet. Two 16 KiB banks share the idle codec arena. The next OUT sector can enter the RX FIFO while storage programs the previous bank. IN transfers copy up to one sector into the TX FIFO before fetching the next bank. Fixed layouts and small TX FIFOs retain single-packet IN submissions at Full-Speed.

[SD batches](../development/0513-sd.md) use up to 32 sectors, with CMD17 or CMD24 for a single remaining sector. The [internal File path](../development/internal-storage.md#file-transfers) uses a single sector per call. The host receives success only after media completion. Reset discards incomplete banks. A synchronous media transaction already started can finish before reset is serviced. A failed batch counts as unconfirmed in the residue and retires the disk. A partial write may have reached media.

For hardware qualification, time three cold mounts of the same card, check the mount point with `diskutil info`, and compare a large file checksum against an external reader. Record elapsed time and throughput, then eject before leaving File. The host packet-count tests do not measure physical throughput.

### Nano bench results

On macOS, ac11f76 mounted the 127.9 GB SD card writable. A 256 KiB test file passed an immediate SHA-256 check after fsync. A background sync process held the volume open and the disk was force-ejected after sync. On dea453e, the SD card mounted 22.3 seconds after selecting File. The 256 KiB read took 0.686 seconds and matched the original SHA-256. The test file was removed and normal eject succeeded after stopping automatic sync. Pause automatic music sync during testing. The second disk enumerated without a medium. See the [internal controller measurements](../development/internal-storage.md#controller-and-boundaries).

The host suite and all 18 distribution checks passed on dea453e. The private backup test read four root entries. These results do not establish physical transfer speed, internal writes or reliable ejection. After testing the internal source on 5fd1deb, a software Loader request returned a USB device with bcdUSB 0x0200 instead of the verified 0x0201. The installer stopped before writing. Use the [physical recovery procedure](../recovery.md) if the expected Loader is unavailable.

On dd8fdc5 the host suite and all 18 distribution checks passed. After switching between sources in Files, macOS recognized both writable media, a 127.9 GB SD card and 262.1 MB ECHO NANO. Neither mounted in that session. The Mac recorded 2,208,256 SD bytes and 2,065,920 internal bytes read before progress stopped. FSKit activation timed out, USB re-enumerated repeatedly and both disks disappeared. No internal test file was created. Simultaneous mounting and internal writes remain unverified.

A clean boot of f1486b5 with automatic music sync disabled reproduced the stall without visiting Files. All 18 distribution checks passed before installation. The primary readback matched the candidate and the recovery slot matched stock. At 13.65 seconds after selecting File, macOS reported 2,122,240 SD bytes and 2,065,920 internal bytes read. It also recorded one 16 KiB internal filesystem write in 94 ms with no reported write error. This occurred during activation, before any test file was created. Both counters then stopped and the USB device re-enumerated. Neither disk mounted. The internal disk ejected and the SD disk disappeared. Avoid using this build for file transfers pending a successful dual-volume test.

On a second f1486b5 run the Mac mounted ECHO NANO after 14.4 seconds with both media present. The SD disk delivered 2,490,880 bytes but failed to mount. Internal storage delivered 2,127,360 bytes and completed six writes totaling 26,624 bytes before progress stopped. USB re-enumerated and the disks disappeared before normal eject completed. This rules out a consistent failure on the first internal write. No test file was created on internal storage.

On 84d59df with the SD card removed, macOS mounted ECHO NANO 8.36 seconds after selecting File. A 256 KiB write and fsync took 2.60 seconds. The immediate SHA-256 comparison passed and normal eject succeeded. A fresh read after reattachment is required to verify persistence. The host suite and all 18 distribution checks passed, and both application slots matched the expected readbacks. See [internal write completion](../development/internal-storage.md#controller-and-boundaries).

On 84d59df the original internal checksum matched after reattachment. With both disks connected, macOS mounted ECHO NANO after 14.37 seconds but timed out activating the SD volume while Spotlight was busy. Retrying the SD mount once traffic settled succeeded twice. With both mounted, 256 KiB writes and fsync took 1.83 seconds on SD and 3.64 seconds on internal storage. Both SHA-256 checks matched after normal eject and reconnection. Both files were removed and both disks ejected normally.

To avoid overlapping the two FAT scans during initial activation, cards over 64 GiB get a 24-second head start from entry to USB File. Both readers enumerate immediately. Internal reports no medium during the delay, then becomes available to polling hosts. Ejecting the card during this interval cancels the pending insertion for the session. Smaller cards and internal-only sessions have no delay. The threshold is a heuristic based on the 127.9 GB bench card. Test both automatic mounts and eject both volumes before leaving File.

On 22e9635 the host suite and all 18 distribution checks passed. Primary and stock recovery slot readbacks matched. With the same 127.9 GB card and automatic music sync disabled, macOS mounted NO NAME at 22.21 seconds and ECHO NANO at 39.00 seconds after selecting USB File. Both appeared without manual mount commands. With both mounted, 256 KiB writes including fsync took 1.82 seconds on SD and 2.06 seconds internally. Both immediate checksums passed and both disks ejected normally. These small-file times include filesystem activity and do not measure sustained throughput.

The 22e9635 OLED alternated between Ejected and Eject on host during polling after successful ejection. The revised status waits for the eject acknowledgement and remains steady during subsequent readiness and sense commands. A second accessed disk still blocks exit until ejected.

On 296fbf2, the second automatic mount took 22.27 seconds for SD and 38.74 seconds for internal storage, measured from selecting File. Both 256 KiB files from 22e9635 matched their original SHA-256 values after eject, restart and the primary-slot update. The reads took 0.86 seconds and 0.71 seconds respectively. Both files were removed, macOS ejected both disks normally and the owner confirmed a steady Ejected display. The host suite and all 18 distribution checks passed. The primary readback matched the candidate and the recovery slot matched stock. These measurements cover one Nano and one macOS host with automatic music sync disabled. Other hosts may differ in how they poll for newly available media.

### v0.5.13 transfer measurements

On HW 1.0.0 with the installed 755c1ad baseline, macOS reported a 12 Mb/s link. The 127.9 GB SD volume first appeared at 21.14 s. The host started the SD write while internal activation was in progress. Internal storage required a manual mount retry. Both volumes ejected normally.

| Baseline volume | 8 MiB write including fsync | Decimal MB/s |
| --- | ---: | ---: |
| SD | 41.906 s | 0.200 |
| Internal | 45.654 s | 0.184 |

On the next two entries to File, automatic mounts took 21.12/36.45 s and 20.99/38.94 s (SD/internal). These were fresh host mounts after leaving File, with USB power connected throughout. The first fresh reads took 18.999 s on SD (0.442 MB/s) and 21.076 s internally (0.398 MB/s). Both SHA-256 checks matched on both remounts. The third session removed the verified files. Both disks ejected normally each time. Cached reads are excluded. The earlier 296fbf2 measurements used 256 KiB files, with automatic mounts at 22.27 s and 38.74 s. Retain the 24-second delay until repeated simultaneous mount tests support changing it.

For each build and link speed, pause automatic sync, time three fresh File sessions from selection and record the negotiated link speed. On macOS inspect `ioreg -p IOUSB -l -w0` for the File device’s `UsbLinkSpeed`. Wait for both real mounts in `mount` before starting I/O. An empty directory under `/Volumes` can appear during activation. Write a unique random 8 MiB file per volume, time through fsync, eject both, exit File and re-enter. Time each first sequential read and compare SHA-256 with the saved source. Remove only verified test files and eject normally. Use a Full-Speed-only connection for fallback testing.

### First v0.5.13 candidates

On aab3000 the Mac negotiated 12 Mb/s. The 8 MiB SD write including fsync took 24.196 s (0.347 MB/s) and the fresh read took 17.725 s (0.473 MB/s). Internal storage took 23.776 s (0.353 MB/s) and 20.382 s (0.412 MB/s) respectively. Both hashes matched on two reconnects. Both files were removed and both disks ejected normally. Automatic mounts took 20.36/35.95 s and 21.77/36.04 s (SD/internal). On the third session internal mounted at 34.89 s. SD needed a retry after internal eject. The host was also running verification during that session.

On ea253e8 the Mac enumerated File at 12 Mb/s. A File-mode diagnostic request during activation reported overflow, a subsequent request timed out and the device disappeared. Both transfer counters stayed at zero. Neither disk mounted. Avoid that image for File use. The next revision moves the diagnostic request to Control and restores single-packet Full-Speed IN submissions on fixed layouts.

On c2eae53 the full primary readback matched the verified image and secondary matched stock. Control returned the [fixed FIFO geometry](../development/0513-hs.md). Echo Nano DAC enumerated at 12 Mb/s and macOS Core Audio returned 304 ten-millisecond buffers of silent PCM16 stereo at 48 kHz. The operator reported no OLED error and Control resumed. This checks digital host streaming only. File still selected Full-Speed with the old 148-word threshold. Automatic mounts took 16.50/30.39 s. The 8 MiB writes including fsync took 21.174 s on SD and 24.887 s internally (0.396/0.337 MB/s). Both disks ejected normally. On re-entry, automatic mounts took 16.81/30.03 s. Fresh reads took 13.934 s on SD (0.602 MB/s) and 16.562 s internally (0.506 MB/s). Both hashes matched, both test files were removed and both disks ejected normally. This intermediate build had two File sessions.

The corrected 147-word threshold on 1b078a1 passed the host suite and 18 distribution checks, including both browser runs and linked ARM File replay. Earlier verification attempts on preceding candidates encountered intermittent Chromium playback underruns and a native pause timeout. The suite retained the same timing limits. The mixed-album test now counts WAV polarity across the gapless transition independently of display timing.

### High-Speed bench on 1b078a1

The primary slot matched the verified candidate and the secondary slot matched stock on full readback. Control returned after reboot. On the same HW 1.0.0 Nano and Mac, File negotiated 480 Mb/s. These are decimal MB/s from one 8 MiB file per volume. Writes include fsync and reads use the first remount. The baseline SD write overlapped internal activation, while this run waited for both mounts.

| Volume | Write time | Write MB/s | Read time | Read MB/s |
| --- | ---: | ---: | ---: | ---: |
| SD | 16.656 s | 0.504 | 6.360 s | 1.319 |
| Internal | 24.682 s | 0.340 | 9.317 s | 0.900 |

Neither SD direction reached the provisional 1.5 MB/s lower target. Internal write speed barely changed from c2eae53. That build wrote one internal sector per operation and up to two SD sectors. These wall times include host filesystem activity and do not isolate controller latency. The earlier 12 Mb/s runs used different builds. No Full-Speed-only hub was available to exercise fallback on this image.

All three File sessions negotiated 480 Mb/s. Automatic mounts took 9.02/27.79 s, 9.03/28.01 s and 8.95/28.80 s (SD/internal) with USB power connected throughout. SD mounted about 12 seconds earlier than the baseline. Internal storage mounted about 9–11 seconds earlier than on the two baseline sessions that needed no retry. Both disks ejected normally each time.

Both SHA-256 values matched on both remounts. The third session repeated the reads in 6.391 s on SD and 9.328 s internally before removing both files. Retain the 24-second delay for cards over 64 GiB. The current setting allowed both volumes to mount reliably here. A shorter delay remains untested, particularly on slower links.

### Eight-sector bench on 2976d76

The full primary readback matched the verified image and the recovery slot matched stock. Control returned with zeroed [storage counters](../development/0513-hs.md#file-storage-timing). The Mac used the same HW 1.0.0 Nano, card and 8 MiB procedure as on 1b078a1. Writes include fsync. Reads use the first remount. Rates are decimal MB/s.

| Volume | Write time | Write MB/s | Read time | Read MB/s |
| --- | ---: | ---: | ---: | ---: |
| SD | 6.622 s | 1.267 | 4.243 s | 1.977 |
| Internal | 19.912 s | 0.421 | 9.375 s | 0.895 |

Compared with 1b078a1, SD reads were 1.50× faster and writes 2.52× faster. Reads reached the 1.5–2.5 MB/s target. Writes remained below it. That build used one sector per internal call. Its write timing varied between runs, so the difference cannot be attributed to SD batching.

The first session recorded 19,069 SD sectors written in 2,396 calls (7.96 sectors per call) and 5.766 s inside successful SD writes (1.693 MB/s). Internal writes took 30.636 s for 21,385 sectors in 21,385 calls (0.357 MB/s). These totals include mount, filesystem and eject activity outside the timed copies. They cannot be subtracted from the file times to estimate USB overhead.

On the first remount the controller reported 39,242 SD sectors read in 4,970 calls over 8.262 s (7.90 sectors per call, 2.432 MB/s). Internal reads took 11.082 s for 21,420 single-sector calls (0.990 MB/s). Both directions on SD were close to the eight-sector ceiling for average batch size.

All three sessions negotiated 480 Mb/s. Automatic mounts took 6.73/27.92 s, 6.61/27.69 s and 6.73/28.12 s (SD/internal). The 24-second internal delay was unchanged. Both SHA-256 values matched on both remounts. On the third session reads took 4.249 s and 9.349 s respectively. Both test files were removed. Both disks ejected normally in every session.

### Interrupted File session on aeb4e4a

This revision increased removable transfers to 32 sectors and internal transfers to eight. It also added conditional 24 MHz internal SD operation. The host suite passed 1,313 tests and all 18 distribution checks passed. The full primary readback matched and the recovery slot matched stock. Linked replay used simulated MMC and did not establish physical compatibility.

On HW 1.0.0 the Mac negotiated 480 Mb/s and mounted SD at 6.60 s and internal at 26.87 s. Host disk identification then stalled and USB re-enumerated repeatedly. SD counters stopped at 12,025,344 bytes read and 845,824 written. Internal counters stopped at 2,140,160 read and 27,648 written. The Mac reported SD read errors and internal read and write errors. Neither normal eject completed successfully. Both disks disappeared. The benchmark stopped before creating any test file, but the OS had issued filesystem writes. No throughput or data-integrity conclusion can be drawn. Avoid this build for File until the failure is isolated.

The operator reported Eject on host and needed a ten-second restart. No warm crash record or counters remained. The exact earlier 2976d76 image passed Loader and replay verification again. Its restored primary and unchanged stock secondary matched full readbacks. Both volumes mounted again. After unmounting them, macOS diskutil verifyVolume ran fsck_msdos with -n and returned zero on each. Both disks ejected normally. This checks FAT structures, not individual file contents. The next build isolates removable SD batching with the 2976d76 internal driver.

### Removable SD bench on b6794dc

With the internal driver restored to 2976d76, the player uses up to 32 sectors per removable SD call. All 1,313 host tests that ran passed, 123 were ignored and 18 distribution checks passed. The verified image had 5,068 bytes free before the proof page. Both slots matched the expected candidate and stock readbacks.

Using the same 8 MiB test procedure with both volumes mounted, the SD write through fsync took 5.926 s (1.416 MB/s). The fresh read on the second mount matched SHA-256 and took 3.790 s (2.213 MB/s). That is about 12% faster in each direction than 2976d76. Session one recorded 18,492 SD sectors written in 685 calls (27.00 sectors per call) in 4.248 s. The controller rate of 2.229 MB/s covers all successful SD writes in the session. It excludes time outside those calls. The host also issued 5,403 internal sector writes during this session.

In session two, 43,515 SD sectors read in 1,761 calls took 8.094 s (2.753 MB/s inside the driver). With internal storage ejected, a second 8 MiB file took 5.328 s to write through fsync (1.575 MB/s). Its first fresh read on the third mount, also after internal eject, took 3.800 s (2.208 MB/s). These single trials do not establish a causal effect of ejection. The original file matched again in 3.824 s with both mounted. Both test files were removed after verification.

All three sessions negotiated 480 Mb/s. SD/internal automatic mount times were 6.90/27.94 s, 6.48/28.28 s and 6.57/28.86 s. Both disks ejected normally each time. This isolates a working configuration without identifying the cause of the earlier stall.

### Internal clock bench on eb559f5

On the same HW 1.0.0 Nano, File retained 32-sector SD batches and single-sector internal commands. Control reported a nominal 24 MHz internal clock after the first session. The full primary readback matched the verified build and the secondary matched stock. The host suite passed 1,315 tests with 123 ignored. All 18 distribution checks passed on the unchanged rerun. Earlier runs had browser WAV and native playback underruns and a native Pause timeout. No test thresholds changed.

Both volumes were mounted for these 8 MiB transfers. Writes include fsync. Reads use the first remount. Rates are decimal MB/s.

| Volume | Write time | Write MB/s | Read time | Read MB/s |
| --- | ---: | ---: | ---: | ---: |
| SD | 5.422 s | 1.547 | 3.797 s | 2.209 |
| Internal | 23.680 s | 0.354 | 6.308 s | 1.330 |

Compared with 2976d76, SD reads improved 12% and writes 22%. Internal reads improved 49%, while the timed internal write was 16% slower. Internal writes varied across runs. Session-wide internal write throughput inside the driver rose from 0.357 to 0.379 MB/s across 22,724 single-sector calls on the new build. These counters include filesystem activity. This trial cannot establish the clock's effect on write performance.

On the first remount the internal clock report again showed 24 MHz. Driver reads reached 2.748 MB/s for SD (39,263 sectors in 1,608 calls) and 1.698 MB/s for internal (26,140 single-sector calls). At one bit per 24 MHz cycle the raw limit is 3 MB/s per bus. SD reached 92% inside the driver and 74% in the timed file read. Internal reached 57% and 44% respectively. The two measures cover different sets of reads.

All three sessions negotiated 480 Mb/s. Automatic SD/internal mounts took 6.67/27.18 s, 6.74/26.98 s and 6.64/27.14 s. Both SHA-256 values matched on each remount. Third-session reads took 3.811 s and 5.795 s. Both test files were removed and both disks ejected normally in every session after testing. The earlier stall remains unexplained.

### Repeated eb559f5 baseline

Three distinct 8 MiB random files per volume alternated SD then internal on the same HW 1.0.0 Nano. Writes include fsync. Each file was read once per remount and matched SHA-256 twice before removal. Values below are medians and ranges in decimal MB/s. Trials share a mount and do not measure run-to-run variation across boots.

| Volume | Write | First remount read | Cleanup read |
| --- | ---: | ---: | ---: |
| SD | 1.418 (1.355–1.439) | 2.059 (1.915–2.210) | 2.181 (2.070–2.201) |
| Internal | 0.458 (0.453–0.460) | 1.401 (1.350–1.449) | 1.450 (1.439–1.450) |

Mounts took 6.64/27.00, 6.46/27.24 and 6.25/27.15 seconds for SD/internal at 480 Mb/s. Both disks ejected normally each time. The first two Control reports indicated 24 MHz internal. The first remount averaged 2.774 MB/s SD and 1.708 MB/s internal inside the drivers across all reads. Earlier single-file results fall outside several of these ranges, so retain matched controls for hardware comparisons.

### Automatic return and internal timing on 69f6bd1

The host suite passed 1,355 tests with 124 ignored and all 18 distribution checks passed. Earlier da7d2af browser checks reported WAV underruns and FLAC timeouts during concurrent builds. Native and both browser passes succeeded on 69f6bd1. No timing limits were relaxed. The full primary readback matched and secondary stayed stock. A second Loader reset restored Control.

Using the repeated baseline procedure on HW 1.0.0, all three sessions negotiated 480 Mb/s and mounted both volumes at 6.27/27.27, 6.66/26.96 and 6.65/27.26 seconds. Every SD eject left internal available. Every final eject returned to Control without wheel input. Both remounts matched all six SHA-256 values. The checks below used the same files for subsequent trials.

| Volume | Write MB/s | First remount read MB/s | Second remount read MB/s |
| --- | ---: | ---: | ---: |
| SD | 1.284 (1.276–1.478) | 2.197 (2.125–2.197) | 2.189 (2.065–2.201) |
| Internal | 0.461 (0.422–0.464) | 1.355 (1.336–1.420) | 1.418 (1.418–1.418) |

All sessions reported 24 MHz internal, two reset or epoch observations and no recorded internal fault. The write session included 54,823 internal writes over 66.408 seconds inside the driver. Session-wide internal timing showed 47.309 seconds busy (maximum 162.934 ms), 18.575 seconds FIFO and 1.007 seconds command. Busy includes idle waits for other commands, so these are not additive components of the timed writes. On readback the OS still issued 7,504 and 3,014 internal sector writes. Busy time across those sessions was 24.060 and 10.768 seconds. See [counter definitions](../development/usb-internal.md#control-snapshot).

### Read-only internal baseline on 43060e1

All 1,381 active host tests and 18 distribution checks passed. The first distribution attempt timed out waiting for the browser sine-tone editor to resume. The unchanged rerun passed both browser runs. Complete primary and secondary readbacks matched the new candidate and stock recovery. Control returned after a second Loader reset.

The one-sector IRD1 trial negotiated 480 Mb/s. SD and internal mounted in 6.43 and 27.18 seconds. macOS reported the internal disk and volume read-only and recorded zero internal writes. All three 8 MiB internal files matched in 5.930, 5.927 and 5.927 seconds (median 1.415 MB/s). Both disks ejected without reported errors. Control did not reappear automatically. The Mac's successful eject alone cannot establish exactly which SCSI commands reached the device. The OLED state and device timing report were unavailable at this point.

Code review found that trailing status requests could restart the 750 ms timer. The change in c98b234 lets the grace period run after safe eject and still checks for a gap between commands. The 2f8381e build passed 1,381 host tests and 18 distribution checks including linked handoff, with 5,884 bytes free. The [read-only retest](#internal-read-caps-and-return-timer-on-2f8381e) passed at all four caps.

### Separate experiments

The combined prototype on 7805bb2 left 3,332 bytes below the proof page, short of the required 4,096 bytes. Its successful packet and handoff tests did not qualify it for hardware.

The isolated SD read overlap trial c09bdc8 on feat/usb-sd-trial retains single-sector internal I/O and removes the internal read selector. It fills an unpublished bank one bounded storage step per File poll while the previous bank drains. Reset discards an unfinished bank before another command can start. The host suite passed 1,391 tests and all 18 distribution checks passed with 5,196 bytes free. The [hardware comparison](#sd-read-overlap-on-c09bdc8) ruled out this implementation.

The isolated two-sector write trial 783eec3 on feat/usb-write-trial passed 1,383 host tests and all 18 distribution checks, including linked replay for both USB speeds. It left 4,916 bytes free before the proof page. The [physical trial](#paired-internal-writes-on-783eec3) stalled. Four-bit operation remains gated on the [physical wiring and reset evidence](../development/usb-width.md#evidence-and-open-questions).

The clean 2f8381e, c09bdc8 and 783eec3 manifests each recorded 18 passing checks with no skips. All 23 artifact hashes in each bundle matched the files on disk. Each replay receipt matched the corresponding unstripped ELF. These checks cover the separate candidates only.

### Internal read caps and return timer on 2f8381e

The verified primary and unchanged stock secondary matched full readbacks. A second Loader reset returned Control. Using the same three 8 MiB files on HW 1.0.0 with both disks mounted, each one-session read cap was requested through Control. macOS reported write protection for internal storage. Each read matched SHA-256. All sessions used 480 Mb/s and a reported internal clock of 24 MHz. Rates are decimal MB/s.

| Sectors per request, maximum | SD/internal mount seconds | Median read (range) | Internal driver rate | Calls for 53,738 sectors |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 6.64/27.08 | 1.403 (1.398–1.405) | 1.670 | 53,738 |
| 2 | 6.59/27.07 | 1.645 (1.639–1.645) | 1.996 | 26,894 |
| 4 | 6.61/26.87 | 1.902 (1.900–1.904) | 2.382 | 13,473 |
| 8 | 6.64/26.47 | 2.061 (2.058–2.062) | 2.637 | 6,766 |

Eight sectors improved median file reads 47% over one. The controller reached 88% of the 3 MB/s raw ceiling across all session reads. There were zero internal writes. The next ordinary mount at 6.27/27.05 seconds restored writable single-sector operation. All six original test files matched again before removal. For all five sessions, SD eject left internal available and final eject returned Control automatically. Each reported two reset or epoch observations, no host I/O errors and no recorded internal failure. The recovered one-sector report from 43060e1 also showed zero internal writes and no internal failure. These observations do not isolate the cause of the earlier aeb4e4a stall.

### Paired internal writes on 783eec3

The primary and preserved stock secondary matched both rounds of full readback. In normal single-sector mode, three alternating 8 MiB files per volume gave the following medians and ranges at 480 Mb/s with both disks mounted. Each file matched SHA-256 on both fresh mounts before cleanup.

| Volume | Write through fsync (MB/s) | First fresh read (MB/s) |
| --- | ---: | ---: |
| SD | 1.216 (1.178–1.299) | 2.191 (2.185–2.199) |
| Internal | 0.427 (0.366–0.434) | 1.402 (1.386–1.408) |

Mount times in seconds were 6.35/27.17, 6.27/27.16 and 6.59/27.27 (SD/internal). All returned automatically after eject. Spotlight delayed ejection and unmount. Normal retries and read-only filesystem checks succeeded. Internal writes spent 75.251 of 96.845 driver seconds waiting for busy to clear across 61,195 sectors, with a 164 ms maximum. Session totals include filesystem traffic.

With paired writes armed, both disks mounted at 6.44/27.01 seconds. The host recorded 37,376 internal bytes written while the test was still identifying the disks. USB repeatedly re-enumerated and a normal eject failed. No benchmark files were created. Both disks disappeared and the Nano needed a ten-second restart. The reboot cleared the counters, so the failing command is unknown. Reject paired writes and keep internal File writes single-sector.

After restart, ordinary File mounted both disks and the counters confirmed single-sector internal I/O. Spotlight briefly held internal storage. A normal unmount retry succeeded. Both unmounted volumes passed `fsck_msdos -n` with exit code zero, both ejected normally and Control returned automatically.

### SD read overlap on c09bdc8

The isolated one-bit [overlap prototype](../development/usb-performance-plan.md#usb-pipeline) passed full primary and stock secondary readback. With both volumes mounted at 480 Mb/s, three alternating 8 MiB writes through fsync gave SD 1.253 (1.239–1.321) and internal 0.414 (0.411–0.436) MB/s. First fresh reads gave SD 0.836 (0.831–0.839) and internal 1.377 (1.304–1.383) MB/s. All hashes matched. The median SD read fell 62% from the synchronous control's 2.191 MB/s. The driver reported 1.299 MB/s across 72,188 SD sectors, excluding waits between polls. The distribution verification suite was running on the Mac during this trial. Keep synchronous SD transfers. This result applies to this cooperative implementation only.

Mount times in seconds were 6.95/27.36, 6.80/27.26 and 6.81/27.18. All six files matched again before removal. SD cleanup reads took 10.024–10.088 seconds per file. A Spotlight hold on the first internal eject cleared on normal retry. All three sessions returned automatically with two reset observations each, no host errors and no internal driver fault.

### Writable eight-sector reads on 9fa3a15

The clean main build passed the host suite, three linked File handoff tests and 18 distribution checks with no skips. All 23 artifact checksums matched. Low RX had 5,820 bytes free against the 4,096-byte minimum. Full preimages and postimages matched, including the stock recovery slot. A second Loader reset returned Control.

On HW 1.0.0, File used 480 Mb/s USB, synchronous one-bit SD and validated 24 MHz internal SD. Only internal reads changed from the single-sector control. Three alternating 8 MiB files per disk with both mounted gave the following decimal MB/s medians and ranges.

| Volume | Write through fsync | First fresh read |
| --- | ---: | ---: |
| SD | 1.286 (0.524–1.407) | 2.151 (2.101–2.186) |
| Internal | 0.443 (0.413–0.449) | 2.010 (1.954–2.037) |

Internal reads gained 43% over the 1.402 MB/s writable control. The driver read 55,178 internal sectors in 7,055 calls at 2.627 MB/s during fresh verification. SD writes varied, including a 16.013-second outlier. Internal writes spent 62.898 of 83.265 driver seconds busy across 58,267 single-sector calls, peaking at 164 ms. The 0.8 MB/s write target remains unmet.

SD/internal mount times in seconds were 6.40/26.80, 6.66/26.34 and 6.69/26.83. All six files matched SHA-256 immediately and after both remounts. The last pass removed them. SD eject left internal storage available. Spotlight delayed the final internal eject until a normal retry. All three final ejections returned to Control automatically. Each session reported two reset observations, zero host I/O errors and no internal driver fault.

After File, 44.1 kHz SD playback advanced from 156,000 to 207,840 frames and stopped in phase 4 at 231,360 frames. Fault, underflow, cleanup and renderer error fields stayed zero. Echo Nano DAC enumerated and Core Audio returned 304 ten-millisecond buffers of silent stereo PCM16 at 48 kHz. After wheel exit, OpenDAC Live returned with health flags 3, uptime 664,951 ms, playback stopped and an empty crash report. These are digital checks. Analog output was unmeasured. Full-Speed fallback passed linked replay only because no Full-Speed-only hub was available. A [later isolated experiment](../development/usb-width.md#isolated-hardware-diagnostic-on-596b04a) tested four-bit reads separately.
