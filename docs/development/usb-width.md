# Removable SD bus width

The hardware player uses the same SDMMC0 setup for library access, playback and USB File. Use `./scripts/build-dist.sh --verify` before bench deployment. No setting is required. SDMMC1 internal storage is unchanged.

After identification, the player selects 24 MHz and reads the SCR. A valid one-bit-only card stays narrow. For a capable card the driver reads LBA 0, rejects a uniform baseline, sends CMD55 and ACMD6(2), sets and reads back CTYPE, then requires the same 512 bytes before exposing the volume. Normal close drains pending playback reads within the existing command and data budgets and reverses the sequence with ACMD6(0). Removed or invalidated media receive no further commands. An ambiguous switch fails the session. Remove and reinsert the card before retrying after a width fault.

For a read-only comparison, send Control opcode 0x20 with IRD1 and byte 8 set to 0x80, tail zero. The next USB File session write-protects both disks. Confirm host write protection before measuring reads. After eject, byte 58 of the [IO01 report](0513-hs.md#file-storage-timing) gives the negotiated SD width (0 absent, 1 or 4). Check both error counters and hashes after fresh mounts. The simulator models a write-protected card and independent card and controller widths. Linked handoff tests check library access, playback, File transfers and return to one bit.

## Evidence and open questions

- The stock trace maps SDMMC0 CMD, CLK and DAT0 to GPIO1.5–.7 and DAT1–DAT3 to GPIO1.8–.10. Stock selects all six mux functions and initializes CTYPE for one-bit signaling. OpenDAC uses the same SD mux fields. The GPIO1A mask preserves the lower audio fields. The GPIO1B mask `0x003f` preserves GPIO1B3, which the internal eMMC driver uses for reset with mask `0x00c0`. [Stock trace](../hardware/audio-hardware.md#from-a-card-to-sectors) · [SD bring-up](0513-sd.md#bus-width)
- The SCR advertises card support. The model checks the eight-byte wire-order record for SCR structure zero and the mandatory one-bit capability, then uses SD_BUS_WIDTHS bit 2 for four-bit support. The fake packs the first wire byte in the low byte of each FIFO word, matching the sector driver's byte order. The isolated probe confirmed this byte order on one physical controller.
- The trial established functional DAT1–DAT3 signaling. Pull configuration, signal levels, board revision differences and automatic card reset remain open. Checked controller retirement verifies reset and clock-gate readback. It may clear PWREN when idle, but readback of those controller registers cannot establish card power loss or that the card reset its bus width.
- The existing HW 1.0.0 File trial measured 2.209 MB/s SD reads and 1.547 MB/s writes at one bit. At 24 MHz, the raw four-bit ceiling is 12 MB/s before overhead. See the [integrated hardware comparison](#integrated-four-bit-sd-on-9e579d7). [Bench results](../firmware/usb-modes.md#internal-clock-bench-on-eb559f5)

## Offline verification

After normal identification and CMD13 ready/transfer status, the model sends CMD55 with the selected RCA and checks APP_CMD before ACMD51. It programs BLKSIZ and BYTCNT to eight and checks FIFO length, DTO, final status and errors. A valid one-bit-only SCR keeps the current session. With four-bit capability, a fresh RCA-addressed CMD55 precedes ACMD6 with argument 2. The host changes CTYPE only after a successful card response, then checks a known sector against the one-bit reference in scratch memory. The native-profile success test keeps the 24 MHz clock across both reads.

The register fake covers rejected CMD55 and ACMD6, response timeout after a possible card switch, SCR CRC, short or extra FIFO data, missing DTO, a stuck data state, a latched removal/reinsertion edge, and a sector mismatch. The model invalidates the handle on failure and issues no further card command on that session. Recovery requires checked retirement, independent simulated card reset evidence, fresh one-bit preparation and identification, and a matching known sector. Lost reset or clock-gate writes block recovery. Identification still writes only CTYPE=0, preserves neighboring mux fields and uses 512-byte blocks for sector reads and writes.

```sh
CARGO_BUILD_JOBS=2 cargo test -p opendac-board --lib sd::
CARGO_BUILD_JOBS=2 cargo test -p opendac-board --lib --features audio-engine-output-irq sd::
```

## Read-only qualification plan

1. Review socket continuity and pin ownership, pulls and voltage for the exact board revision. Establish a way to verify that the card physically resets to one bit independently of controller reset. The first isolated trial used the stock four-bit path as evidence of pin ownership and physical card removal for reset. No schematic or electrical measurements were available.
2. Use a backed-up test card in an isolated read-only probe. Record several known sectors at one bit and 24 MHz. Confirm SCR byte order and card capability, then negotiate in card-before-host order and compare the same sectors at four bits and 24 MHz. Keep writable USB storage out of the probe.
3. Stop the session on timeout, CRC, media change, data mismatch or any other ambiguous result. Verify retirement and card reset, initialize from scratch with CTYPE=0, then reread the known sectors at 24 MHz. Stop if retirement, reset or comparison fails. Repeat the read checks across cards, resets and removal/reinsertion before considering writes. Measure throughput separately from correctness.

## Stock four-bit path on HW 1.0

I followed the removable SD path beyond identification in the preserved secondary slot. The whole 11 MiB image matched the [stock SHA-256](../recovery.md). Offsets are hexadecimal relative to M0 at file offset 0xf8c, as in the [stock SD trace](../firmware/sd.md#stock-160-evidence).

| M0 offset | Observation |
| --- | --- |
| +7324, +7340–7344, +1239e–123e2 | Setup calls +1239e with both arguments zero. Controller 0 gets current width 1 at record byte 8 and maximum width 4 at byte 9. The other setup selects 8. |
| +12004–12072, +12118–12126 | Controller 0 uses the existing six SD mux fields and starts at one bit. +11a30 changes PWREN and clock gating without measuring the socket supply. |
| +12c42–12cb8 | The SD path checks card status after CMD55 and ACMD42. A set response bit 25 skips the call to +12cca. |
| +12cee–12d3c, +12d60–12da0 | CMD55 and an eight-byte ACMD51 (descriptor 0x2373) read the SCR. Stock reverses its bytes and tests bit 2 of byte 6, equivalent to bit 2 of FIFO byte 1. It skips width switching for record word +4 equal to 0x200 or an unsuitable maximum width read through +11a52. |
| +12dac–12de2, +122bc–122fc | After CMD55, descriptor 0x2146 with argument 2 selects four bits on the card. On success stock calls the width setter with 4, writing 1 to CTYPE at controller offset 0x18. |
| +12de8–12e62 | Stock reads the SCR again. Success sets a flag in record word +0x2c. One failure path attempts CMD55, ACMD6(0) and a one-bit host setting. |

This is a conditional four-bit transfer path in the exact stock image. Static code cannot show which branches ran on this unit or establish pull resistances and rail timing. For the isolated read experiment keep the same mux, supply settings and clock. Do not drive the extra data pins as GPIO. Compare reads in RAM, explicitly restore one bit after success and verify the same data again. On ambiguous failure retire the controller and physically remove and reinsert the card with the device off before further use. Never rely on controller reset alone to change card width.

## Isolated hardware diagnostic on 596b04a

The private feat/width-bench build temporarily replaces scrolling menu cards with static labels to leave 4,368 bytes free in low RX. It passed 1,393 host tests. A first distribution run missed the browser audio-clock tolerance on the repeated WAV playback check. An unchanged rerun passed all 18 checks with no skips. All 23 artifact hashes matched. Both full slot checks before and after installation matched the expected images, with stock recovery unchanged.

The Control diagnostic requires exclusive ownership before starting. On this unit the idle Player had already preloaded the removable card. The first selector 1 request returned 0xff with diagnostic state still zero. That response is a refusal before any test command, not evidence of a failed SD transfer.

On HW 1.0.0, the GPIO0.11 removal observation lasted 7.34 seconds. Checked retirement released the preloaded session. With the same SDXC card reinserted, Control selector 1 completed a fresh one-bit initialization, 24 MHz CMD17 reads of LBAs 0, 1 and 2 and ACMD51. The wire-order SCR was `02 45 84 43 00 00 00 00`. The low nibble of byte 1 was 5, advertising both one-bit and four-bit transfers.

Selector 4 repeated the baseline in a new session, then performed CMD55 and ACMD6(2), read back CTYPE, compared each 512-byte sector against its RAM copy, issued CMD55 and ACMD6(0), and compared all three sectors once more. Neither probe exposed USB mass storage or sent media writes.

| Hardware observation | Result |
| --- | --- |
| Control state, final stage, error, flags | 5, 14, 0, 0x0f |
| CTYPE before, during, after | 0, 1, 0 |
| One-bit read, four-bit match, restored match masks | 0x07, 0x07, 0x07 |
| Pairwise difference mask | 0x03. LBA 0 differed from both 1 and 2. LBAs 1 and 2 were identical. |
| Variation within LBA 0 | OR of word differences was 0xffffffff |
| Control after probe | Health flags 3, no crash record, PSP peak 4,848 bytes, uptime advanced without reboot |

This establishes functional DAT1–DAT3 signaling for short reads on this unit and card. It does not measure signal margin, other board revisions, sustained throughput or write reliability. The isolated image kept one-bit defaults. The integrated trial below covers multi-sector reads and writes on this card.

After the experiment, the primary was restored to the verified 9fa3a15 image. Both complete slots matched the pre-experiment images byte for byte. OpenDAC Live returned with flags 3, an empty crash record and SD01 reporting 249,737,216 sectors with no mount error.

## Integrated four-bit SD on 9e579d7

The clean release worktree passed 1,390 host tests and all 18 distribution checks with 4,456 bytes free in low RX. All 23 artifacts matched their checksums. The linked simulator checked four-bit library access, playback and File transfers, a return to one bit on exit, and exact sustained FLAC playback through 210 seconds. Full primary and secondary readbacks matched before and after installation on HW 1.0.0. The stock secondary was preserved.

One 127.9 GB SDXC card, both disks mounted at 480 Mb/s on the same Mac. Each row gives the median and range in decimal MB/s for three 8 MiB files. Writes include fsync. Reads used a fresh mount and SHA-256 comparisons.

| Firmware and session | Read | Write |
| --- | ---: | ---: |
| 9fa3a15 one-bit control | 2.190 (2.185–2.197) | 1.307 (1.170–1.496) |
| 9e579d7 four-bit, both disks protected | 4.417 (4.408–4.455) | — |
| Same files, second protected mount | 4.431 (4.429–4.436) | — |
| 9e579d7 four-bit, new files on writable SD | 4.018 (3.889–4.436) | 1.478 (0.465–1.496) |

Both protected runs recorded zero writes. The SD driver reached 7.875 and 7.880 MB/s across all session reads. The file results include USB and host overhead. One four-bit write took 18.035 seconds. The range and small sample make write acceleration uncertain. The six files matched again on the last mount before deletion. All five four-bit sessions reported width 4, two USB reset observations, zero host I/O errors and automatic return after both disks ejected. The SD mount took 4.44–5.29 seconds and internal storage 26.51–26.88 seconds.

After File exit, the device browsed SD folders and played a 44.1 kHz track. Across 61 status samples the frame count rose from 272,160 to 3,121,920. Stop reached phase 4 at 3,123,360 frames. First fault, underflow, cleanup and renderer error fields stayed zero. The PSP high-water mark was 6,464 of 8,192 bytes. Artists displayed 24 entries. Home returned with health flags 3 and an empty crash report. This digital check did not measure analog output or time a full catalog rebuild.

Physical coverage is limited to this card and board. Other cards, hardware Full-Speed fallback, electrical margin and interruption recovery under load need separate testing.
