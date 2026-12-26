# Internal storage: stock 1.6.0 evidence

This is an offline inspection of the owner's installed application slot, not a hardware test. The private `slot-0.bin` was located through the main worktree's `target/usb/backup-path`; its whole-file SHA-256 is `20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45`, matching the [recovery record](../recovery.md). No sectors were read from a device. The observations below use little-endian Thumb disassembly of module 0, whose code begins at file offset `0xf8c` and executes at `0x03050000`. `+` offsets are relative to that code start.

## Controller and initialization

The storage dispatch has two 0x28-byte records [traced previously](../hardware/audio-hardware.md#from-a-card-to-sectors). The record at file `0x249b4` has ID high half 3 and setup/read pointers to M0+11ec8/+11250; the record at `0x249dc` has ID high half 4 and setup/read pointers to +7320/+1172e. The latter passes controller **0** to +1239e and uses `0x60020000` for the removable SD path. The first calls +120d2 with controller **1** at +11ee6–11eee. At +123da–123e2, nonzero controller selects `0x60030000`. Thus controller 1 is the stock internal-storage controller candidate, distinct from SDMMC0. The stock code also selects different clock and mux setup for controller 1 at +12016–1203c. Pin mux, controller identity and code reachability do not establish actual eMMC wiring or availability on a particular unit.

At +11ec8–11f9a, setup initializes controller 1 and searches up to six two-sector header reads. Candidate physical LBAs are `0x40 + n × 0x400` for `n = 0..5`. Each candidate must pass two marker comparisons at buffer offsets `0` and `0x20a`. On a match it stores header halfwords at offsets `0x216` and `0x220`, and computes a region size from the halfword at `0x202` shifted left 11. The meaning and validity range of those fields are not established. It compares that size with controller capacity minus `0x2000` sectors. If no candidate passes, setup exits without a usable header; the code does not prove which candidate is present on the owner's internal device. The scan is read-only in the inspected branch.

## Address mapping and limits

M0+11250 is the record's read operation. It accepts selector 0–3, a logical start, sector count and destination. It adds accumulated region sizes for selectors 1–3 (+11268–1128c), checks the resulting end against controller 1 capacity less `0x2000` (+1128e–112a4), and calls the underlying read at physical LBA **`0x2000 + logical start + preceding region sizes`** (+112aa–112b0). Selector 0's size comes from the matched header; selector 2 uses the sum of earlier sizes. The observed initialization clears the other stored region sizes (+11f60–11f68), so the disassembly alone does not establish a populated partition table or a usable music volume. `0x2000` is a stock access offset, not an MBR/GPT partition claim. The header search at `0x40...` lies outside this mapped data area.

The generic controller read at +115da–1161a checks controller state and capacity, chooses sector versus byte addressing from state flags, then calls its installed read pointer. The logical read path does not visibly validate 32-bit addition overflow before `start + count` or before adding region sizes. A new reader should use checked 64-bit arithmetic, require a positive count and a known capacity, and reject any range whose end exceeds both the selected region and physical device. Never infer safety from the stock comparison alone. No filesystem format or actual partition contents were verified here.

## Bench mapping

On 2026-12-23 the HW 1.0.0 unit enumerated in Loader as C262 with 983,040 sectors. Repeated read-only probes found an MBR at Loader LBA 462848 and one FAT32 partition at relative LBA 64 with 511936 sectors. The primary and backup boot sectors at Loader LBAs 462912 and 462918 agree on 512-byte sectors, one sector per cluster, 320 reserved sectors, two FATs of 3936 sectors and root cluster 2. The first root sector at 471104 contains the ECHO NANO label. The active primary slot matched the verified build of 85b7aae. The secondary matched the preserved original.

## Controller and boundaries

The [controller](../../board/src/emmc.rs) uses the eMMC clock fields, GPIO0A1–3 and SDMMC1 registers in the [RKNanoD TRM](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf) chapters 3, 4 and 11. The clock starts at 400 kHz and rises to 12 MHz. The first hardware trial on ac11f76 reported no internal medium. The revised setup follows stock M0+12016–1203a for the power, command, clock, D0 and reset pin functions and releases the SD reset without asserting it over a live SD session. It checks the selected eMMC user area, addressing mode, capacity, write protection, sector size and cache state.

The stock 8192-sector mapping predicts a physical MBR at 471040. A raw Loader mapping would place it at 462848. Initialization accepts exactly one matching MBR and verifies the primary and backup FAT32 boot sectors at its fixed offsets. The exposed range is exactly 511936 sectors beginning at physical 471104 or 462912 according to that check. Both controller and partition adapter enforce the selected range. USB LBA zero maps directly to the FAT32 boot sector. The MBR, firmware slots, settings and recovery region remain outside the exported partition. The controller sends no partition-switch or erase commands. Reformatting the FAT volume can invalidate these checks.

Run `cargo test -p opendac-board --lib emmc` for host tests. For an offline disk image starting at the MBR, run `OPENDAC_USER_IMAGE=/private/path/internal.bin cargo test -p opendac-board --lib inspect_user_backup -- --ignored --nocapture`. This checks geometry and root traversal through the firmware FAT reader. It does not exercise the physical controller.


The USB Control SD01 report carries the last internal mount stage in word 0 of its metrics. Stages 0x100–0x102 cover controller presence, reset and clock setup, 0x103–0x10a cover identification through EXT_CSD, 0x10b–0x10e check configuration, capacity and transfer clock, and 0x10f–0x113 verify the mapping. On failure the remaining words hold sector count, raw interrupt status and controller status. No directory contents are exposed.

On hardware, 5fd1deb reached CMD1 and got a response timeout (stage 0x104, interrupt 0x100). Stock M0+12190–12286 probes SD before MMC. The internal driver now checks CMD8 and CMD55 (stages 0x120–121), negotiates SD power with ACMD41 (0x122) when APP_CMD is acknowledged, and uses the assigned RCA for selection and write status. Only standard-capacity SD with byte addressing is accepted on this path. MMC still requires the EXT_CSD checks. Both paths must pass the same fixed physical window validation.

The SD CMD8 response is an R7 echo of 0x1aa. Applying the MMC R1 error mask rejects this valid echo. The data-bearing MMC CMD8 still checks R1. Run the emmc unit tests above for both response forms.

On dd8fdc5, Library → Files → Internal Storage opened the validated 511936-sector FAT volume on hardware (stage 4). The filtered listing showed Empty Folder. Switching to the SD card displayed the card folders and audio files. Internal playback and a nonempty internal music listing still need testing. See [USB bench results](../firmware/usb-modes.md#nano-bench-results).

The SDMMC1 read path drains up to 32 occupied FIFO words per status sample. It checks the remaining sector length before reading, requires exactly 128 words and rejects transfer faults. The host FIFO test simulates short, oversized, faulted and complete transfers. Physical timing still requires a Nano retest.

An internal-only run on f1486b5 read 2,066,432 bytes and completed five host writes totaling 66,048 bytes before USB re-enumeration. The card reader transferred zero bytes. This reproduces the stall independently of simultaneous card traffic. No test file was created.

The revised controller allows up to 500 ms for programming after the last word, retaining the 100 ms FIFO feed limit. It polls CMD13 through programming or transfer without ready, fails closed on other states and errors, and never retries CMD24. The host register test simulates busy, ready, error and timeout responses. The cause of the physical stall remains unconfirmed.

## File transfers

The active driver uses single-sector commands for File. Only internal SD reporting CSD speed 0x32 can use 24 MHz after the original 12 MHz validation. File checks the divider and both FAT boot sectors again at the new rate. MMC, other SD cards and local use retain 12 MHz. The following experiment on aeb4e4a is disabled after an [interrupted dual mount](../firmware/usb-modes.md#interrupted-file-session-on-aeb4e4a).

### Experimental internal batches

The File session validates the original partition at 12 MHz. Only an SD device reporting a 25 MHz transfer speed (CSD TRAN_SPEED 0x32) and the expected divider can switch to the 24 MHz crystal. The driver reads back the new divider and validates the boot sector again before exposing that volume. MMC and local playback retain 12 MHz. The [Control counters](0513-hs.md#file-storage-timing) report the nominal internal rate after leaving File.

The partition adapter checks the full logical range. The controller checks both physical endpoints and limits each transfer to eight sectors. One sector uses CMD17 or CMD24. Larger requests use CMD18 or CMD25 and an explicit CMD12 before checking readiness with CMD13. A failed batch retires the volume. Neither retries nor partial success are reported. The host must treat a failed batch as potentially modified.

Run `cargo test -p opendac-board --lib emmc` and `cargo test -p opendac-sim --lib nano::emmc`. The [linked replay](../verification/session.md) uses sector-addressed MMC. It does not qualify the faster clock or byte-addressed internal SD on hardware.
