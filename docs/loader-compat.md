# Offline loader compatibility

> Keep saved Loader inputs and candidate checks. The initial Hello build command records a retired fixture. [Active builds](build-map.md)

**The corrected one-module slot reaches hello Reset in the two identical NandBoot2 samples.** The previous slot loaded every RX byte but left the loader reading vectors from uninitialized RAM. The only packer change is the empty data destination at file offset `0x218`. It now points at the existing RX vectors. Count, payload, lengths, header, mirror and CLI are unchanged.

## Reproduce

Use the [board Python environment](../board/README.md) with Unicorn 2.1.4 and pyelftools 0.32. Supply an already decoded NandBoot2 file locally. The [replay](../board/image/loader_check.py) checks its whole-file digest and packs the ELF in memory. With `--reference` it also uses the [pinned backup](image.md#read-only-installed-reference). Omit that flag without the backup.

```sh
py=target/board-venv/bin/python
elf=target/thumbv7m-none-eabi/release/hello
PYTHON="$py" ./scripts/hello.sh
for raw in target/ref/NANO_*.img.raw; do
    "$py" -B board/image/loader_check.py "$raw" "$elf" --reference
done
"$py" -B -m unittest discover -s board/image -v
```

The optional loader test looks for `target/ref/NANO_*1.4.0*.img.raw`. It uses synthetic RX, tests a wrong loader digest and the previous destination, and requires a failure return for a damaged signature and for a mismatch in the last mirror byte. Ordinary slot tests run without private fixtures. The replay and tests never fetch binaries.

| Local artifact | SHA-256 |
| --- | --- |
| Factory package labeled HW 1.0 / SW 1.4.0, 20260623_1024 | `a121dff253444d216dcedc5edcf25241be2ffdf97dbfbb1d1ae92e7a84b5ef11` |
| Factory package labeled HW 1.0 / SW 1.5.0, 20260714_1725 | `4677acb6954d7263264161649c4f4ad8dd6d2d530d36ef42bb935c857340f58c` |
| Both decoded NandBoot2 files, 18,432 bytes each | `54ae844a83e21a02008d040801001f02177127efd8c2fc18b05b8ef5c6f76366` |

These represent one loader implementation. The [published 4.15 analysis](https://github.com/pkronstrom/echo-nano-audiobooks/blob/main/docs/factory-loader-analysis.md) identifies the first package and relocation. The second package's filename alone cannot establish device applicability. Neither application backup contains the installed loader.

## Measured handoff

The replay maps the relocated body from raw offset `0x114` for `0x4494` bytes at `0x0304a000`. It starts Thumb routine `0x0304d34c` with R0 zero (slot origin) and SP `0x03090000`. Sector reads at `0x0304cabc` supply one bounded 512-byte sector from the slot. Cleanup at `0x0304ca3e` and logging at `0x0304de80` return success. The real byte reader, signature and mirror comparisons, descriptor loops and handoff execute under Unicorn.

| Slot | VTOR | SP | Thumb pointer in LR | PC after BX | RX verified |
| --- | --- | --- | --- | --- | --- |
| [Installed 1.6.0 backup](recovery.md) | `0x03004000` | `0x03004000` | `0x03058941` | `0x03058940` | 157,412 bytes |
| Previous hello in zero-filled RAM | `0x03004000` | 0 | 0 | stopped before BX | 6,784 bytes |
| Corrected hello, measured build | `0x03050000` | `0x03004000` | `0x03050401` | `0x03050400` | 6,784 bytes |

The check compares all loaded module 0 code bytes against the backup or ELF and executes the final branch only after checking SP and LR. The hello size and reset address come from the current build. The old slot leaves those words unspecified on hardware.

- At `0x0304d3ac` the loader takes the section offset from header `+0x6c` and reads one sector. At `0x0304d3ba` it saves table `+0x18`, module 0's data destination.
- The loops ending at `0x0304d400` and `0x0304d420` process exactly three descriptors for code/data and BSS regardless of the count. Keep file range `[0x228,0x268)` zero. At `0x0304d33e` a zero byte count skips sector I/O. Hello needs only 17 sectors for the measured build, including both headers and the table. The six code/data lengths were 6784, 0, 0, 0, 0, 0. The backup used 157412, 7532, 5852, 128, 0, 0.
- At `0x0304d430` the saved destination becomes R0. The handoff at `0x0304ab58` writes it to VTOR, loads SP and LR from that address and the next word, then branches at `0x0304ab80`. The backup's code prefix at file offset `0xf8c` contains pointer `0x030661a7`. Its data prefix at `0x2b670` supplies the observed initial pointer `0x03058941`. Hello already has a complete aligned table at its code destination.

This isolates one load attempt with synthetic RAM and system registers. No application instructions run. The model omits earlier boot decisions, actual storage, reset and interrupt side effects, other cores, watchdogs and RAM availability. Installed loader identity, hardware boot and [recovery after a crash](recovery.md) remain open. Keep candidates offline.
