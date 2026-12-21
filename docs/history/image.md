# Echo Nano hello application slot

**Offline experiment for HW 1.0.0 / SW 1.6.0.** The Rust [slot tool](../../xtask/src/nano.rs) (`echolab-xtask nano`) builds one 11 MiB RKnanoFW application slot from the EchoLab hello ELF and synthetic metadata. The packer starts with zeros and reads only the ELF. No vendor modules, resources, loader, update wrapper or retail CRC trailer are included. The [offline loader replay](loader-compat.md) reaches Reset with the corrected slot. Installed loader acceptance, execution on hardware and recovery after a crash remain unverified. See [recovery evidence](../recovery.md).

## Run from the repository root

Use Rust 1.96.0 and the workspace `echolab-xtask` crate. The commands assume a built [hello ELF](../../board/player.ld).

```sh
xtask='cargo run --offline --locked --quiet -p echolab-xtask --'
elf=target/thumbv7m-none-eabi/release/hello
$xtask nano pack "$elf" -o target/hello.candidate
$xtask nano verify target/hello.candidate "$elf"
$xtask nano unpack target/hello.candidate -o target/hello.rx.candidate
cargo test --offline --locked -p echolab-xtask
```

Outputs must be new files directly under this checkout's `target/` with suffix `.candidate`. The examples show the default names. Choose fresh names with `-o` for another run. The CLI refuses existing paths, including symlinks. Tests use synthetic bytes and, when the ELF exists, exercise the real ELF and CLI in subprocesses with temporary candidates. Check for skipped tests if the ELF is missing.

- **pack** checks a little-endian ARM ELF32 executable with Armv7-M Thumb-2 attributes and one RX PT_LOAD. Physical and virtual addresses must both be `0x03050000`. File and memory sizes must agree. The default hello profile fits 16 KiB, `--profile menu` allows 32 KiB and `--profile menu64` allows 64 KiB. Use the same profile for packing, unpacking and verification. The dedicated [64 KiB Live builds](../firmware/firmware-size.md#64-kib-hardware-trial) use the full range. The segment starts with 256 vector words, SP `0x03004000` and Thumb reset equal to the ELF entry. Active exception vectors must target Thumb code in `.text`. The packer checks its own round trip before writing.
- **unpack** returns just the raw RX bytes. It checks the slot layout, validates vectors and compares the entire slot with a fresh encoding of the extracted bytes. This rejects hidden resources, nonzero padding and alternate layouts. ELF symbols and debug sections are absent from the slot.
- **verify** additionally compares every RX byte with the supplied ELF. Use this check for payload integrity. An instruction change may leave a structurally valid slot. The printed SHA-256 values support reproducibility checks. They cannot authenticate the input ELF or establish what its code does. The retired Hello execution verifier was part of the removed Python bench tooling; current linked execution checks use the Rust simulator.

## Read-only installed reference

On the bench workspace, run `cargo run --offline --locked --quiet -p echolab-xtask -- nano reference`. This separate command reads `target/usb/backup-path` and only `slot-0.bin` in that directory. It requires the [recorded whole-slot SHA-256](../recovery.md#bench-observation-on-the-owners-unit) before decoding. It checks both magic strings, the mirror, the table, all nonempty module code and data source ranges, and the module 0 prefix. It emits a summary only. No backup is needed to build, extract, verify or run tests. The optional loader test uses a separate local NandBoot2 fixture.

The installed slot has 91 entries. The last occupied module source ends at file offset `0x1522fc`, exactly `0x200 + 0x1520fc` from the header pair at `0x6c`. Module 0 starts at file offset `0xf8c`, spans 157,412 code bytes and begins with `0x03004000`, `0x030661a7`. Its data destination is `0x03004000`. The replay starts via its data vectors, with Thumb pointer `0x03058941`. The header repeats at `0xa58000` and the remaining slot bytes are zero. These measurements agree with the [community table description](https://github.com/maaraneasi/nanitecfw/blob/e16fe09008f05988db6a93b28335959c00c35bbf/tools/rknano_fw.py) for the fields used here.

## Candidate layout

All numbers are little-endian. Offsets in the left column are file offsets in hex. Unlisted bytes are zero. Let `N` be the exact RX byte count and `end` be `0x400 + N` rounded up to four bytes.

| Offset | Contents and rationale |
| --- | --- |
| 000 | Fixed BCD date 2000-01-01 for reproducibility, independent of the installed date |
| 00c, 010, 030 | Observed constant `0x76543210`, format marker `Rockchip`, own label `EchoLab hello` |
| 050 | Observed word 4 followed by three empty offset/length pairs `(0x200, 0)` |
| 06c | Module section `(0x200, end - 0x200)` |
| 19c | Observed word 1, meaning unknown |
| 1f4, 1f8 | Mirror offset rounded up from `end` to 16 KiB, then `RKnanoFW` |
| 200 | Base `0x03050000`, count 1 |
| 208 | Code source `0x03050200`, destination `0x03050000`, length `N` |
| 214 | Empty data source `base + end - 0x200`, destination `0x03050000` for loader VTOR, length 0 |
| 220 | Empty BSS at `0x03004000`, length 0 |
| 228–267 | Two zero-filled descriptors consumed by the sampled loader despite count 1 |
| 400 | RX bytes, including vectors. Source conversion is `file = 0x200 + source - base` |
| Mirror | Exact copy of the first 512 bytes, followed by zeros to `0xb00000` |

The [loader replay](loader-compat.md) explains why the empty data destination matters. Earlier candidates pointed at the stack top, where no vectors were loaded. The historical `scripts/hello.sh` wrapper was retired with the Python tooling; the CLI rejects the older layout. Use `echolab-xtask nano pack` for current slot generation. Header constants and alignment remain conservative encoding choices. The sampled loader ran with one module, no resources and empty data/BSS. Hardware compatibility remains unverified.
