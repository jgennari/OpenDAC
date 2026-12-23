# v0.5.3 RAM qualification log

## Scope

One HW 1.0.0 Nano on USB power, user-confirmed unloaded jack. This log distinguishes direct digital observations from simulation. No analog measurements. The existing [recovery limits](../recovery.md) still apply. Private candidate files, receipts, snapshots and full readbacks remain in the local bench archive.

## Ownership audit

- The [startup code](../../board/src/bin/player/device.rs) installs the OpenDAC vector table at 0x03050000 and initializes the two stacks before sampling. Reset masks interrupts. The external DMAC1 handler is at IRQ 6. The [audio driver](../../board/src/bin/player/native/irq.rs) opens interrupts for the armed interval and checks disarm. Its descriptor storage starts at the native arena. The [chain](../../board/src/i2s/dma/chain.rs) writes audio to TXDR.
- The [linker](../../board/player.ld) puts the process stack below 0x0300a000. The crash region ends at 0x0300b000 with the [fault handler](../../board/src/bin/player/crash.rs) switching to a descending stack. USB and codec workspaces start at 0x03010000. On the observation ELF the native DMA, staging and timer interval is 0x03010000 through 0x0301798b. The CAL worker uses HIGHRAM0.
- On Loader return the player selects ROM remap, sets VTOR to zero and requests reset via AIRCR. The [Loader trace](cache-20k-handoff.md) found no use by the simulated OpenDAC load. Earlier boot stages and the actual installed Loader still require empirical checks. Stability within a boot can detect some writers. It cannot exclude readers or prove the absence of aliasing.

## Observation build

The normal build at `cac455a` passed distribution verification. Its separate [RAM1 probe](053-probe.md) had 5,220 bytes free before the high page. Both complete preimages matched the saved installation. Loader C262 wrote the primary only. Full readback matched the diagnostic candidate and stock secondary. After two Loader resets Home returned with flags 3, DAC ID 43 13 10 and route 2.

The initial sample before DAC setup matched the idle, Player, Files, nested directory, post-playback and Home samples across all three fields. During 44.1 kHz SD playback the diagnostic returned busy as intended. Credited frames advanced from 21,600 to 72,960 and stopped at 91,680 with zero fault, underrun, cleanup and renderer detail counters. The post-stop stack report gave 0 and 4,232 bytes. The first value provides no evidence of interrupt stack use for this sample.

The linked observation build passed 56 simulator cases plus a seeded USB report test and four private replay checks. A prior simulator assertion assumed exactly 2,000 stereo frames per drain. Adjacent drains spanning 2,000,001 then 1,999,999 cycles delivered 2,001 then 1,999 frames. The [revised test](../../sim/tests/nano_endurance.rs) requires a consistent 48 MHz clock phase across all cumulative 48 kHz frame counts, correct channel pairs and polarity inversion every 120 frames.

## Guarded build

The combined [display compaction](053-display-size.md) and Rust compilation changes leave 7,188 B free in the standard build. That recovers 3,084 B against the original 4,104 B and leaves 3,092 B above the minimum. The [linker bounds](053-layout.md) add no loaded bytes. A binary comparison before and after exporting the symbols was identical. All 15 memory tests passed.

The private [guarded pattern image](053-pattern.md) at `ad863ed` retained 5,760 B free before the proof page. The standard bundle passed all 17 distribution checks. Both private variants passed the four replay checks, the 56 linked player cases, the USB personality handoff and three simulated crash cases. The guarded simulator also tested full restoration, injected alias failures, invalid requests and refusal during active sessions. No simulation result alone authorizes production RAM allocation.

## Guarded hardware results

Both full slot readbacks matched the intended images after the primary-only install. All five 4 KiB pages returned RPT1 status zero, including restoration. The RAM1 checksum and boundary words matched the boot tuple before and after each page. The stack report was 0 and 4,248 B. Subsequent samples matched after these user-operated checks on the same USB-powered boot.

- Wheel standby, wake and removal and reinsertion of the stopped player's SD card, sampled together.
- USB File and return to Control. macOS enumerated the read-only Nano SD Reader with a FAT32 partition. The partition was unmounted and the disk was ejected successfully. This checks the ownership transition only.
- USB DAC and return to Control without an audio stream.

The two installations exercised Loader reset. The checks did not include a true battery cold boot or a physical crash. Standby leaves power applied. No verified power-off method was available. The bench unit still ran the pattern image at the end of this test. Do not enable the [indexed trial](053-index.md) in normal firmware on this evidence alone. Check cold start, fault recovery and handoff with the range populated before production use.

## Warm restart with retained SRAM

The [simulated crash test](../../sim/src/nano/crash_tests.rs) now copies the crash page and all 20 KiB of adjacent RAM into the fresh CPU model. During 96 kHz FLAC playback it captures all 5,120 words before injecting a panic, verifies that the panic path leaves them unchanged, then checks both seeded 256-byte boundaries after restart and reads the retained crash record. All three linked crash tests passed on the index trial, guarded diagnostic and earlier standard distribution. The fresh CPU and peripheral models do not reproduce an electrical reset.

A later read of the connected guarded unit still returned status zero and the original RAM1 tuple. No new hardware writes or resets were requested for this check.
