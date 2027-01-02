# Cortex-M3 overlay proof

Both modules are fixed-address, freestanding Thumb-2 images for Cortex-M3.
Copy a raw image to `0x03022000` in the 4 KiB window
`[0x03022000, 0x03023000)`. The codec ends at `0x03021c00` and the companion
starts at `0x03024000`. The callable Thumb address for either image is
`0x03022001`.

| Raw file under `target/overlay-proof/` | Bytes¹ | ID | Operation | Result for `(i32::MIN, i32::MAX)` | Result for `(12, -5)` |
| --- | ---: | ---: | --- | --- | --- |
| `overlay-a.bin` | 16 | 1 | Stereo to mono, rounded toward negative infinity | `0xffffffff` | `3` |
| `overlay-b.bin` | 24 | 2 | Stereo peak magnitude, including full negative scale | `0x80000000` | `12` |

¹ Sizes measured with Rust 1.96.0. Use the lengths emitted by your build.

ABI 1 is `unsafe extern "C" fn(left: i32, right: i32) -> u32` under the
Thumb target's C ABI. The inputs are signed PCM samples in r0 and r1. The
return value is in r0. Interpret A's result as an `i32` bit pattern and B's
result as an unsigned magnitude. Each call returns to resident code. Neither
module requires persistent RAM, a runtime, or an imported symbol. Use each
raw file's exact byte length as the copy length. The proof script prints both
lengths after building the files.

The test's simulated flash record begins with six little-endian `u32` words,
followed immediately by the raw module bytes.

| Offset | Field | Value |
| ---: | --- | --- |
| 0 | Magic | `0x3152564f` (bytes `OVR1`) |
| 4 | ABI | `1` |
| 8 | Module ID | `1` or `2`, as selected by the resident caller |
| 12 | Payload length | Exact raw binary size in bytes, even and 2–4096 |
| 16 | Thumb entry | `1`, a window-relative offset with the Thumb bit set |
| 20 | Payload checksum | CRC-32/ISO-HDLC (reflected polynomial `0xedb88320`, initial and final XOR `0xffffffff`) |

The resident validates the descriptor, copies the raw payload into the
window, zeroes the remaining bytes, and checks the copied payload before
issuing `DSB SY` and `ISB SY`. An invalid module clears the window and returns
an error without calling it. The CRC detects accidental corruption.

## Reproduce and inspect

Use Rust 1.96.0 with the `thumbv7m-none-eabi` target and
`llvm-tools-preview` component. From the repository root run:

```sh
./scripts/overlay-proof.sh
```

The script keeps the two raw modules, their ELFs, and `resident.bin` and
`resident.elf` in `target/overlay-proof/`. Each module links independently.
The linker bounds the image to 4 KiB, checks the fixed Thumb entry symbol and
rejects writable data. The host test puts the raw payloads into two separate
read-only simulated flash slots. Only Thumb code copies bytes into the
execution window. The sparse bus rejects writes beyond the window and
stack, except for the reporting port.

The test runs A/B/A for both vectors above on the repo's `opendac-thumb`
Cortex-M3 core. It checks the entry PC on every switch, the actual bytes
and zeroed tail in the window, the DSB/ISB sequence after writes, and each
return value against a host reference. It then faults B after successfully
calling A, using bad magic, ABI, identity, length, entry, CRC, saved payload,
or a corrupted destination write. Each rejected load leaves a zeroed
window, executes neither B nor stale A, reports the rejection and halts.
The tests also check the CRC against the standard `123456789` vector.

| Module | Load instructions / modeled cycles | Call and report instructions / modeled cycles | In the overlay instructions / modeled cycles |
| --- | ---: | ---: | ---: |
| A, both loads | 17,439 / 25,818 | 20 / 28 | 6 / 10 |
| B | 17,943 / 26,402 | 26 / 32 | 12 / 14 |

Measured on Rust 1.96.0 (Apple Silicon host), with a 416-byte resident image.
The load interval begins after the start report and ends after the ready
report. It includes descriptor checks, the copy, the full window tail clear,
CRC and barriers. The call interval runs from there through the result
report. These are core-model counts with a synthetic flash bus. SDMMC
transfer time, silicon memory stalls and hardware cache behavior are outside
the measurement.

## Production integration boundaries

The caller needs exclusive ownership of the window from copy through return.
Keep the loader, its stack, interrupt code and callers resident outside the
window. Treat an entry pointer as valid for one synchronous call and
discard it before any swap. Modules must keep imports, writable globals,
and callbacks out of ABI 1. A production loader also needs a trusted
catalog binding module identity to the intended bytes if the backing store
can be modified by an untrusted source.

Qualify the window's ownership across Loader handoff, playback, DMA and
recovery before using it on hardware. The
[recorded stock data at `0x03022fc8`](../../docs/development/057-memory.md#sysram0-ownership)
overlaps this proof window. The harness starts with synthetic SRAM and
does not establish when that data can be overwritten. Production also
needs platform-specific memory visibility and cache checks, interrupt and
cross-core exclusion, and storage failure handling.
