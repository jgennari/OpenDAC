# Software return to Rockchip USB Loader

In the connected Mac app, choose **Boot to Loader** and then **Confirm Loader**. Alternatively, close the app and run `opendac-sim --device-loader`. Both use the same Connected Device reboot request. A HID acknowledgement confirms request acceptance. A timeout can still leave the reset pending because the board starts its grace period when it processes the request.

The pinned factory loader recognizes `PMU_SYS_REG3[15:0] = 0x18af`, and stock 1.6.0 writes `0xffff18af` before requesting an AIRCR reset.

| Local evidence | What it establishes |
| --- | --- |
| Installed and retail 1.6.0 application code | The M9 and M21 code ranges match byte for byte. M9+0x4ac selects boot ROM at address zero via M0+0x50b6, and M9+0x4b4 writes zero to VTOR. On the branch where the first argument differs from `0x8c` and bit 1 of the second argument is set, M9+0x4c4 writes `0xffff18af` to `0x5002004c`. M9+0x4ca writes `0x05fa0007` to AIRCR at `0xe000ed0c` (SYSRESETREQ set). M21+0x2f8–0x318 repeats this remap, VTOR and reset sequence. The stores follow stock teardown. [Application fingerprints](../recovery.md#bench-observation-on-the-owners-unit) |
| Decoded NandBoot2 4.15 | `0x0304a5c8` reads `0x5002004c` and zero-extends the low halfword. `0x0304a9bc–0x0304a9d2` matches `0x18af`, sets the service flag and replaces the word with `0xffff18ef`. A subsequent `0x18ef` match at `0x0304a9d4–0x0304a9de` also sets the flag and writes `0xffff0000`. At `0x0304a9f6` the flag bypasses the normal boot call at `0x0304a9fe` and reaches the USB setup at `0x0304aa02`. The descriptor at `0x0304e2fe` encodes `2207:262d`, with interface class/subclass/protocol `ff/06/05` at `0x0304e31e`. USB servicing checks B-valid at `0x0304aa0c`. [Pinned loader and relocation](../history/loader-compat.md#reproduce) |
| RKNanoD TRM 1.0 | §5.4 describes a 32-bit scratch register at PMU+0x4c. §5.6.2 documents retention across power modes. Neither section specifies a Loader magic value or retention across AIRCR reset. §3.10.3 documents the separate CRU global reset key `0xfdb9` at `0x401800f4`. Stock M0+0x4da2 is a store helper for that register. Its presence provides no evidence that the CRU reset preserves the request. [TRM §§3–5](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf) |

## Hardware result

On the HW 1.0.0 bench unit, the primary image SHA-256 was
`e9a0ea2360b6b09d05c7f47d09111b71808f0f9558139e505f702d4c38253533`.
The stock secondary slot matched its backup. With USB attached, the Mac
received the Live acknowledgement, saw Loader enumerate as `2207:262d`
and read chip ID `C262` and 983,040 sectors. Two Loader reset requests
returned the unit to EchoLab Live. The Mac app then displayed the board's
menu. A second cycle using **Boot to Loader** in the Mac app produced
the same acknowledgement, USB identity, chip ID and sector count with
the OLED still disconnected. After two Loader resets the second reset
process timed out during cleanup, after reporting the reset sent.
The Mac saw EchoLab Live again and the open window reconnected automatically.
Neither cycle wrote firmware.

## Offline verification and remaining gap

Verified the whole-file SHA-256 of the installed backup, retail IMG, and both identical decoded NandBoot2 samples against the linked records. A Unicorn replay with synthetic MMIO confirmed the two stock store pairs. A separate replay of NandBoot2 from `0x0304a9bc`, with initialization and logging stubbed and the physical USB service check returning zero, reached `0x0304aa02` for `0xffff18af`, `0x000018af` and `0xffff18ef`. A zero word reached the normal boot call. The replay stopped before either USB setup or application boot.

The factory fixtures contain NandBoot2. The local references do not provide a pinned mask ROM dump or identify the owner's installed loader. The earlier bench observation establishes usable Loader transport after a physical key sequence. Before relying on the experimental command, verify repeated transitions with USB attached. Check that the Mac receives the HID acknowledgement, sees Connected Device disconnect and Loader enumerate as `2207:262d`, and gets a valid chip-ID response through Loader transport. Also verify that the unit can exit Loader and return to normal operation, with physical recovery available if the experiment stalls. [Physical recovery record](../recovery.md#recovery-after-the-interactive-menu)
