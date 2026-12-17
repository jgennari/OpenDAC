# Nano 1.6.0 USB startup capture

The [bench builder](../board/research/usb_capture.py) makes a local stock-derived candidate from the pinned slot backup. It never opens USB. Run it with the same Python environment as the [offline trace](stock-trace.md).

```sh
target/board-venv/bin/python -B board/research/usb_capture.py "$(cat target/usb/backup-path)/slot-0.bin"
```

This is stock audio firmware with the normal amplifier sequence. Keep headphones disconnected. The Live HID interface is absent. Physical Loader recovery may be necessary.

## Capture format

The USB product string is `ETabcdefg`. The initial value `ET-------` means no captured initialization was visible at descriptor fetch. Read a fresh descriptor after startup. An OS may cache the name from enumeration.

| Position | Observation |
| --- | --- |
| a | Stock write-error counter immediately after the initial B0000=1F attempt. M0+416c clears the counter before this call. Zero means the stock driver reported no write failure. |
| b | Pad sample after that write, before the delay with argument 80. |
| c | Pad sample after the GPIO1.4 high request, before M0+3e86. |
| d | Write-error counter after M0+3e86 returns. Reads have separate failure paths. |
| efg | Cached system clock at 0x03007cd8 in whole MHz modulo 1000. |

For both pad samples, bit 0 is GPIO1.4 and bit 1 is GPIO2.2. The two reads are sequential. Example `ET0230048` would mean no counted write errors, GPIO1.4 low then high, GPIO2.2 high throughout the two samples and a 48 MHz cache. This format carries no elapsed time, electrical rail measurements, per-byte acknowledgements or read status. Repeated initialization overwrites the fields in place.

## Implementation

The [Thumb code](../board/research/usb_capture.S) redirects M0+4174 and +419c through the original callees without extending the stack. It shortens three resident diagnostic strings at +22df8, +22ec8 and +22f24 to empty strings and reuses their storage. M10's string index 2 pointer at slot offset 0x549dc now addresses the resident 20-byte UTF-16LE descriptor. The capture adds no SD writes or custom USB requests.

Offline checks replay both local loader copies, run the stock M10 product selection through its copy call for five request lengths, and compare 32 startup runs against the uninstrumented call sequence. The error injection changes the first simulated transfer return, leaving the simulated register contents unchanged. These checks cover selected paths only.

## Bench readback

With the Nano in normal USB mode, use a Python environment containing PyUSB and libusb. The [reader](../board/research/read_capture.py) requests string index 2 directly without claiming a mass storage interface.

```sh
target/usb/env/bin/python -B board/research/read_capture.py
```

The primary readback matched `9e4af5c5ce5f6b47c87f49ba30a56da207cb9c4386cfbfaeab302714d822a89c`. The secondary matched the stock backup. With USB connected throughout Loader reboot, the Mac enumerated `071b:3203` with product `ET-------`. A fresh GET_DESCRIPTOR confirmed the empty marker. This observation alone cannot distinguish skipped initialization from a reset that cleared an earlier trace.

After the owner entered player mode on battery and reconnected USB, macOS enumerated **ET0230225**. Direct GET_DESCRIPTOR returned the same value. The initial mode attempt left the write-error counter at zero. GPIO1.4 and GPIO2.2 sampled low/high before the delay and high/high before the main initialization. The counter was still zero on return, with cached clock 225 MHz. This is one startup capture. Re-reading the USB descriptor does not repeat initialization.

If the same 225 MHz cache applied at M0+19238(80), the delay loop would run 6,000,000 iterations. The cache was sampled later. No elapsed time or analog voltage was measured. Read failures are not represented in the write counter.

## DAC readback and USB teardown probe

The [second builder](../board/research/usb_readback.py) starts from the same unmodified slot. Its [Thumb code](../board/research/usb_readback.S) reuses the three diagnostic string regions above and shortens the SafePoweroff diagnostic message at M0+233b0. It leaves the setting and its logic alone. This build replaces the ET fields. Decode the raw string with the [reader](../board/research/read_dac.py) because the product name contains private-use characters.

```sh
PYTHONPATH=target/ref target/board-venv/bin/python -B board/research/usb_readback.py \
  "$(cat target/usb/backup-path)/slot-0.bin"
target/usb/env/bin/python -B board/research/read_dac.py
```

The first character is R. The next seven represent M0+3e98, +3eb6, +3fe8, +3ff0, +400a, +4042 and +407e in that order. Each value is U+E000 plus the byte at the destination after the receive call. U+E100 indicates a nonzero return on either the selector or receive call. A dash means the hook did not record a result since the last entry through +419c. The selector status occupies the unused word at SP+8 in the existing stock read wrapper. The return address at SP+28 identifies the caller. No new DAC reads are issued. A successful driver return is the only freshness check here.

The final code unit is U+E000 plus four packed pad pairs, earliest in the high two bits. Each pair uses bit 0 for GPIO1.4 and bit 1 for GPIO2.2. Samples bracket the list walk at +19aee and follow the latch calls at +19b0c and +19b2a. A dash means the sequence was absent. Samples record levels at four software boundaries. They cannot identify every intervening transition, its duration, the cause of a change or the voltages on the analog rails. The USB transition and a full power-off are separate paths.

### HW 1.0.0 readback

Primary SHA-256 `0b42e34d21e027b73dfeb89f1d40fa98cc34adb1d8eba4139d4fd4376ccaf777` matched after installation. The secondary matched the original 1.6.0 backup. Direct USB boot gave `140352002d002d002d002d002d002d002d0000e0` with no startup reads. After battery player mode and USB reconnection, two direct descriptor reads agreed on `1403520000e0f6e010e000e010e0f6e0b6e000e0`. Both reads refer to one capture.

| M0 site | DAC register | Byte |
| --- | --- | --- |
| +3e98 | 0F0000 | 00 |
| +3eb6 | 020000 | F6 |
| +3fe8 | 0F0000 | 10 |
| +3ff0 | 0F0001 | 00 |
| +400a | 0F0000 | 10 |
| +4042 | 020000 | F6 |
| +407e | 020000 | B6 |

All seven selector and receive pairs returned success. The last two power reads agree with the [stock register sequence](codec.md#startup-in-call-order). The next masked write would request A6. There is no subsequent read of that value here.

The last teardown byte was 00 in both boots. Both pads sampled low at all four points in the retained USB transition. Every invocation shifts out earlier samples. This cannot distinguish an earlier transition from a repeated walk after the pads were already low. The [first falling latch probe](#first-falling-latch-writes) below resolves this ambiguity. The full system shutdown path remains unobserved.

## First falling latch writes

The [shutdown builder](../board/research/usb_shutdown.py) verifies the installed 1.6.0 backup, then builds a separate candidate. It reuses the three original log strings and the recording sensitivity, safe power-off and bitrate messages. The [probe](../board/research/usb_shutdown.S) arms at the first M0+419c. Its replacement for M0+8fde performs the original store, compares old and new latch words and records the first 1-to-0 change for GPIO1.4 and GPIO2.2 separately. Repeated requests for an already low latch are ignored. The common GPIO path gains instructions, with 16 additional stack bytes on matching falls. Two sequential pad reads follow the store. There is no extra DAC traffic.

```sh
PYTHONPATH=target/ref target/board-venv/bin/python -B board/research/usb_shutdown.py \
  "$(cat target/usb/backup-path)/slot-0.bin"
target/usb/env/bin/python -B board/research/read_shutdown.py
```

USB product S has three code units per pin and two counters. A dash marks an empty field. Subtract U+E000 from each populated unit. The first two units encode the low and high ten bits of LR within the 0x03000000 region. The [reader](../board/research/read_shutdown.py) compares LR minus five with known Thumb BL addresses. Overlays reuse addresses, and tail calls can pass a different LR. The third unit records GPIO1.4 and GPIO2.2 pad levels in bits 0 and 1, first occurrence across both pins in bit 2, whether the USB list walk and DAC power helper have started in bits 3 and 4, and the stock write-error counter above bit 4. The last two units count entries via M0+19aee and M0+3e64 since arming, saturating at 255.

These are software observations. Changes outside the GPIO helper, simultaneous hardware transitions, supply collapse, elapsed time and any state lost at power-off are outside this capture. A power helper entry does not establish completion or PDN_DONE.

### Observed player-to-USB transition

On HW 1.0.0, primary readback matched `470373ee149c20a2baf2d3eba7824ef7f69047bf084bf82dc645dddf07258c77`. The secondary matched the stock backup. USB-only boot returned S with eight dashes. After battery player mode and USB reconnection, two descriptor reads of the same capture returned `1403530011e3a6e118e019e00de21de002e001e0`.

| First drop order | Saved LR | Verified direct call | GPIO1.4 pad | GPIO2.2 pad | Write errors |
| --- | --- | --- | --- | --- | --- |
| 1. GPIO2.2 | 0x03083419 | M33+2fd4 | High | Low | 0 |
| 2. GPIO1.4 | 0x03069b11 | M0+19b0c | Low | Low | 0 |

The counters report two USB list walks and one entry to the four-write power helper. Both paths had started by the first drop. The M33 callback lowers GPIO2.2 while GPIO1.4 remains high. The resident path then lowers GPIO1.4 and later requests GPIO2.2 low again. A second pass can therefore see both pads low at every checkpoint. The active callback replay followed by a second empty walk reproduces the entire descriptor byte for byte.

This establishes the latch order during this USB transition. It does not establish the physical role of either net, power-down completion, or the behavior of a long power-button shutdown. See the [independent firmware shutdown policy](rails-policy.md).

## Timing and PDN_DONE

The [timing builder](../board/research/usb_timing.py) creates two stock-derived images. T adds no DAC transactions. P adds two reads of Interrupt Status 1 (0x0F0000). The stock F0000=FF operation is a write. It provides no readback. The [CS43131 PCM power-down example, page 65](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=65) checks bit 0 after requesting headphone power-down and before powering down ASP.

```sh
PYTHONPATH=target/ref target/board-venv/bin/python -B board/research/usb_timing.py \
  "$(cat target/usb/backup-path)/slot-0.bin"
target/usb/env/bin/python -B board/research/read_timing.py
```

The [shims](../board/research/usb_timing.S) enable the Cortex-M3 DWT cycle counter before the mask write and take the starting count on return from M0+3e6c (020000=10). They leave SysTick alone. They sample before the tail request for 020000=40, after the M33+2fd4 GPIO2.2 low call, and after the M0+19b0c GPIO1.4 low call. After the first GPIO1.4 sample the probe restores DWT_CTRL and DEMCR. It never resets the count. The two GPIO observations are call returns, without an independent check of pad or rail voltage. The baseline includes instrumentation and any interrupt overhead. The time conversion assumes the core ran at the cached MHz throughout, with no clock stoppage. The cache is checked at both ends. The probe subtracts counts modulo 2³² and rejects elapsed counts of 2²⁴ or more at finish, changes in whole MHz and stock write errors. A full 2³²-cycle interval would be ambiguous. The pre-40 time field uses 64-cycle bins and is omitted if the first GPIO timestamp cannot rule out truncation.

P samples once after unmasking and before the power request, then after the stock F0000 write and before the 40 request. Both selector and receive returns must succeed. A clear bit followed by a set bit is evidence of a fresh event during that interval. A clear second sample cannot exclude a later event. This run changes bus timing and may consume pending status. Neither run measures a full power-button shutdown.

### HW 1.0.0 timing results

The first SysTick probe left the timer alone when it was already configured. Its partial trace had no usable interval. The revised T primary matched `9e6b528afb35c8206d6b3174ef99b489c9814e88d5dcad461a652d623a8cb825` and the secondary matched stock. Two player-to-USB transitions reached the final hook. Both returned zero in every elapsed field. The first flagged a clock-cache change (metadata 0x8E1). The second returned `14035400e1402d002d0000400040004000400040` with a consistent 225 MHz cache. Neither establishes elapsed time. Zero fields cannot be treated as instantaneous shutdown. The reader rejects these T traces and can separately report successful P status reads as `status_only` when timing fails.

### HW 1.0.0 status result

Primary P readback matched `09892b672aef8d2c278a9b7858c647301efbfb145e844ca8f6d122e37f4a7df3` and the secondary matched stock. USB-only boot was empty. After battery playback the Mac read `14035000e1481040104000400040004000400040` once before disconnect. Both transfers succeeded and the stock write error field was zero. Interrupt Status 1 was 0x10 before the 0x10 power request and 0x10 after the F0000 write, just before the 0x40 power request. PDN_DONE was clear at both samples. The clock change and all-zero elapsed fields invalidate timing. No conclusion follows about events between samples or after the second sample. A follow-up should sample after the headphone power request **before** the F0000 write and use a bounded poll with a separately validated time source. Keep the independent audio path muted pending confirmation.
