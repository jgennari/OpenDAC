# Read-only SDHC and SDXC sectors

[board/src/sd.rs](../board/src/sd.rs) implements `crate::fat::BlockDevice` in `no_std`. Only the tests supply a host. There is no register backend, card access, firmware entry point or write operation. SDXC describes the card transport here. Filesystem support, including whether a given card can be mounted, is a separate question.

## Using the model

Call `Card::init(&mut host, Limits { polls, attempts })` with a prepared native one-bit host at identification speed. The returned card borrows that host exclusively. The command set covers SD memory initialization and CMD17 single-block reads. It excludes byte addressing, MMC, SDIO probing, voltage switching, bus widening, DMA and multi-block transfers.

1. CMD0 requests initialization clocks. CMD8 must echo voltage code 1 and pattern 0xaa. Each power-up attempt requires a successful CMD55 with APP_CMD asserted, then ACMD41 with argument `0x40ff8000`. Once ready, the OCR must indicate high capacity, a common voltage window and no 1.8 V switch.
2. CMD2 requires a long CID other than all zeros or all ones. CMD3 must return a nonzero RCA and no R6 error. CMD9 uses the RCA in bits 31–16. Only CSD structure 1 with READ_BL_LEN 9 and capacity above 2 GiB is accepted. The model checks fields needed for reading, without attempting full CID or CSD conformance.
3. CMD7 selects the card. The idle wait before CMD13 includes the select busy interval. CMD13 must report transfer state and READY_FOR_DATA. R1 errors and locked cards fail closed.
4. `sectors()` returns the cached count. An LBA outside `0..sectors()` fails before host access, preserving the session. A valid LBA goes directly into CMD17. The transport stages 128 little-endian words in a 512-byte local buffer and publishes them only after an explicit clean completion. Budget this extra sector in addition to the caller's output and filesystem buffers.

Each idle wait, response, individual word and final completion gets at most `polls` calls. The ACMD41 loop gets at most `attempts` pairs. Initialization has at most `7 + 2 × attempts` commands. One read takes at most `131 × polls` polling calls. Zero allows no work in the corresponding wait. These limits count iterations. A real host would need independent elapsed-time limits, command spacing and measured clock and latency budgets.

All host operations must be bounded. The host must latch removal or replacement even if the slot is occupied again before the next poll. The transport checks presence before and after polling, including the final completion. An initialization failure calls `abort` and returns no card. An in-flight read failure calls `abort`, reports zero sectors and permanently invalidates the handle. Drop stale filesystem state and prepare a fresh host session before reinitializing. The model cannot observe a swap that the host misses.

## Stock 1.6.0 evidence

Static Thumb inspection of the local slot matching the [recorded SHA-256](recovery.md) beginning `20e597ab`. M0 starts at file offset `0xf8c` and executes at `0x03050000`. All offsets below are hex relative to M0 unless labeled otherwise. The [prior storage trace](audio-hardware.md#from-a-card-to-sectors) records the retail code comparison. Register meanings follow the [RKNanoD TRM](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf), §2.1, chapters 3–4 and chapter 10, especially §10.4.2 and tables 10-2 and 10-3.

| Evidence | Interpretation |
|---|---|
| +1b7dc and +1b7f6, file record 0x249dc | ID high half 4 dispatches through record +4 to +1172e. Setup +7320 calls +1239e with controller 0. That routine selects `0x60020000` at +123de. Controller 1 at `0x60030000` is the separate eMMC interface. |
| +1204a–12072 | CRU +0x30 receives `0x009f009f`. GRF +0x20 and +0x24 receive `0xfc005400` and `0x003f0015`, selecting function 1 on GPIO1.5–.10 for CMD, CLK and D0–D3. Pin selection alone does not establish the active bus width. |
| +117c0 → +11a64 → +9abc | GPIO0.11 is sampled twice. The second low sample reports present. +11a64 tracks changes and query 2 clears the latch. +117d4 invalidates absent media. This is a software detect candidate, with no proof of debounce or detection between samples. |
| +12300–1238a | CTRL reset mask 7, FIFOTH `0x300f0010` (RX watermark 15), CTYPE 0, TMOUT `0xffffff40`, raw status clear, INTMASK `0x283c`, controller 0 callback +1192c and CTRL interrupt enable. +11fd2 maps controller 0 to vector 0x14, consistent with IRQ 4. |
| +738c → +120d2 | +11a30 controls PWREN and calls +114c0 for CRU +0x84 bit 8. +122bc(0,1) selects one bit. +11934 takes 400, consistent with the TRM's 400 kHz identification rate. +119ea updates CLKDIV and +11dc0 updates CLKENA using clock-only command `0x80202000`. Actual rail sequencing and clock rates remain unverified. |

### Command path

Stock +12152 sends descriptor `0x8100` for CMD0 and +12196 supplies `0x1aa` to CMD8. Stock also probes CMD5. The SD path at +12964 selects `0x41ff8000` or `0x00ff8000`, checks APP_CMD at +129b8, submits ACMD41 at +129ce and caps retries at 0x7f8. The model deliberately clears the voltage-switch request, requires high capacity and uses caller-supplied limits. It skips stock's CMD16 at +12c30 because the supported cards use fixed 512-byte sectors. The explicit CMD13 check is a model choice based on the TRM's data-transfer guidance.

+12a96, +12abc, +12b24 and +12c0a identify CMD2, CMD3, CMD9 and CMD7. +11d5a copies RESP0–3 in ascending order. +12b78 tests the top two bits of RESP3. +12baa combines RESP1's upper half and RESP2's low bits, then scales in 32 bits. The model masks C_SIZE bits 69–48 explicitly and computes `(C_SIZE + 1) × 1024` sectors in u64. The maximum count is 2³² sectors (2 TiB). The final LBA still fits in u32.

+12178 installs the Thumb pointer to +11528. +1172e checks bounds and chooses an address shift of zero or nine from flags masked by 0x84. +11574 passes both lengths as 512 and descriptor `0x2351` for one block. The following observations define the boundary for a possible future host.

| Stock path | Controller behavior the host must account for |
|---|---|
| +11aa8–11b68 | Wait for STATUS +0x48 bit 9 to clear when requested. Check CMD +0x2c bit 31 and FIFO empty (STATUS bit 2). A stale FIFO may require a separate reset. |
| +11b86–11bb2 | BLKSIZ +0x1c, BYTCNT +0x20, CMDARG +0x28, then CMD +0x2c. Stock strips descriptor bit 16 and adds start and hold bits `0xa0000000`. CMD17 becomes `0xa0002351`, with data expected and write clear. Bit 16 in CMD7's `0x12147` triggers a software busy wait at +11cfe. Hold timing depends on clock phase. |
| +11840–1192a | MINTSTS +0x40 bit 5 triggers 16 word reads from `0x60020200`. Bits 2 and 3 signal separate command and data events. Stock acknowledges via RINTSTS +0x44. Command acceptance, command completion and data completion are distinct. |
| +11c56–11d98 and +11e00 | Stock checks raw status, including response timeout and read mask `0xa280`. The tail loop checks FIFO empty and remaining word count. TRM pp. 200 and 208–209 explain why transfer-over can precede FIFO drain. |

A host must preserve errors across acknowledgments, including response errors, CRC, timeout, FIFO, lock and framing faults, and surface them even alongside completion. `Data::Complete` means clean transfer-over **and** drained FIFO. The mock assumes that contract. IRQ ordering, reset recovery, power, pull resistors, timing and sustainable throughput all require independent validation.

## Reproduce offline

Use the verified retail IMG and Capstone environment from the [board map](board-map.md#reproduce-offline). These ranges isolate the SD path and avoid the literal pool at +11c00.

```sh
"$work/venv/bin/python" -B board/research/board_map.py "$IMG" \
  0:7320:734e 0:12300:12424 0:1204a:12074 0:9abc:9adc 0:11a64:11aa8 \
  0:120d2:121c8 0:121fe:12208 0:12964:12bba 0:12bf6:12c42
"$work/venv/bin/python" -B board/research/board_map.py "$IMG" \
  0:1172e:11776 0:11528:115ae 0:11aa8:11bd0 0:11c56:11d9a \
  0:11840:11934 0:11e00:11eac
cargo test --offline --locked -p echolab-board --lib sd::
cargo check --offline --locked -p echolab-board --lib --target thumbv7m-none-eabi
cargo clippy --offline --locked -p echolab-board --lib --tests -- -D warnings
```
