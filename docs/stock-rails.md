# Echo Nano 1.6.0 stock DAC rails

**GPIO2.2 is the early codec-readiness control candidate. GPIO1.4 is the stronger candidate for enabling the external VCP_FILT supplies.** The latter could also control output isolation or be part of combined circuitry. The evidence supports tracing both nets before enabling headphone power. See the [stock GPIO sequence](audio-sequence.md) and [codec register trace](codec.md).

## Hardware evidence and interpretation

- On USB-powered HW 1.0.0, the earlier GPIO diagnostic retrieved all three CS43131 ID bytes (`43 13 10`) over I²C at address `0x33`. The diagnostic drives GPIO1.4 low, raises GPIO2.2, checks both pad levels, and leaves their outputs in those states for the reads. A direct active-low CS43131 RESET connection to GPIO1.4 is inconsistent with the observed response under those conditions. The result permits an indirect control or other reset circuitry. The original NACK and the later successful reads also differed in time since boot, so the comparison does not isolate GPIO2.2. [ID result](audio-bus.md#three-byte-identification) · [Pin sequence](../board/src/bin/hello/ack/wake.rs)
- M11 and M33 raise GPIO2.2, wait with arguments 2, 1 and 8, and enter M0+4162. At M0+4174 the firmware attempts `0x0b0000 = 0x1f` (including EXT_VCPFILT and HV_EN), ignores the return code, waits with argument 80, and raises GPIO1.4 at +4198. The next call starts the codec register transcript, which repeats the mode write at +3fb4 with GPIO1.4 already high. This is the direction and relative order expected if GPIO1.4 enables the external bipolar supplies after setting the codec mode. The trace establishes attempted writes and GPIO latch values. Successful programming, rail voltage and polarity, the physical RESET net and any external mute remain unmeasured. [CS43131 datasheet §4.3.4](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf#page=36)

## Overlay entry and exit

M33's initialized record at `0x0302315c` points to M33+234a at +8 and to M33+2f80 at +0x10. M0+99ec unlinks a matching record and invokes its +0x10 callback at +9a4a. M0+9a50 walks the list and invokes the same field at +9a72 and +9a84. This connects previously isolated GPIO callsites with the audio teardown.

| Path | Evidence |
|---|---|
| M22 takes over from M33 | Both M22 branches check for the M33 record and invoke its removal (M22+4e2 and +53e) before driving GPIO2.2 low (+500 and +612). The second branch jumps from +552 to +608. M22 does not clear the audio-init byte on these spans. If that byte stays set, M33 skips its power-register helper and GPIO2.2 drop, yet M22 still drives GPIO2.2 low. |
| M28 removes M33 | M28+11b8 and +12d2 remove the same record before driving GPIO2.2 high (+11d6 and +12f0). M33's callback can already have driven it low if its separate guards passed. Both transitions are conditional on list and state at runtime. |
| Other audio entry | M13+6c raises GPIO2.2 before switching shared state through M0+179f8(1). M13+8e calls the empty M0+3c1a. Its tail goes to M13+830, which checks the M14 record at `0x0300e714`. If absent, it drains the list and registers M14 by M0+99ae, whose +99e6 calls the record's +8 entry (M14+444). M14+276 calls its stream setup at +6bc, which attempts CS43131 rate setup through M0+1564a at +744. The M60 startup callback (record `0x03029320` +8 → M60+b58) attempts rate programming at +c5c, **before** its own GPIO2.2 high write at +caa. The intervening +15646 and +1580e calls return immediately. GPIO2.2 may already be high on entry. These paths show reuse of the same pin across audio modes and leave the previous electrical state relevant. |
| USB-related exit | M0+19ae8 clears the init byte before walking the list at +19aee. If M33 is registered and its stream halfword is nonzero, its teardown can run **before** M0+19b0c lowers GPIO1.4. In that case M33 itself can already have lowered GPIO2.2. The final resident latch writes at +19b0c and +19b2a alone give an incomplete shutdown order. |
| System power-off | M0+1411c lowers GPIO2.2. The nominal follow-up at +14120 calls the immediate-return M0+1563c, also called by M9+392 and M21+240. The delay with argument 1000 at +1416e is **after** the GPIO2.2 write and before the GPIO2.6 power-hold candidate drops. This span has no direct GPIO1.4 transition or codec shutdown handshake. |

In M33 teardown, the halfword at `0x0300d85c` must be nonzero. A zero init byte at `0x0300d0cc` permits the four-write helper M0+3e5e. That helper attempts `0x020000 = 0x10`, writes `0xff` to status `0x0f0000`, and attempts `0x020000 = 0x40`, which clears PDN_HP if accepted. The status write supplies no PDN_DONE observation. M33+2fa2 also dispatches event `0xf1` with argument 1 through +20b4 → +2144 → +1cf4. With stream state zero this attempts digital level mute and can poll for TX stop before resetting I²S. M0+9b50(5) polls DMA channel enable bit 5 at `0x600003a0` (TRM §6). There is a fast path without polling delays. M33+2fb6 retests the init byte before lowering GPIO2.2. The callback has no explicit GPIO1.4 disable or verified external-rail shutdown sequence. [Codec power bits](codec.md#what-the-registers-establish) · [CS43131 datasheet §5.8.1](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf)

### Observed USB teardown on HW 1.0.0

The [first-drop trace](usb-capture.md#observed-player-to-usb-transition) recorded the M33+2fd4 GPIO2.2 fall before the M0+19b0c GPIO1.4 fall. The DAC power helper had started before both. The second USB list walk explains the earlier all-low sample. This confirms the active callback branch on that transition only. A zero stock write-error counter cannot replace a fresh PDN_DONE observation. Do not infer rail voltages or reset polarity from the pad levels.

## Delay implementations

Both routines read the same cached system-core clock in Hz at `0x03007cd8`. M0+4534 selects a core source at `0x40180014` bit 3, sets bits 2:0 for the divider and stores source Hz divided by the actual selected divisor at +4576. M0+460a uses that cache to derive PCLK. The earlier 48 MHz loader handoff is a separate clock observation. [RKNanoD TRM §3.4](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf) · [Loader clock snapshot](audio-hardware.md#usb-handoff-on-hw-100)

| Routine | Implementation and interpretation |
|---|---|
| M0+19238 | Initial count `N = (arg × floor(cached_hz / 3000)) mod 2^32`. `subs; bne` runs N iterations for positive N (zero wraps). If the cache matches the executing core and iterations average three cycles, the argument approximates milliseconds. At 48 MHz, argument 80 is 1,280,000 iterations. Even at two cycles per iteration that is about 53 ms in this model, so 80 is compatible with a minimum 8 ms guard after a successful mode write. For arguments 2+1+8 the same three-cycle model gives about 11 ms. |
| M0+19214 | Computes `N = floor(((arg × floor(cached_hz / 1000000)) mod 2^32) / 5)` using the high half of a multiply by `0xcccccccd` shifted right two more bits. Returns early for N=0, else tail-branches to the `subs; bhi` loop at +1920c. With matching clock and five cycles per iteration, argument 100 would be about 100 µs. At 48 MHz it is 960 iterations, with elapsed time still dependent on fetch, branch and interrupt behavior. The two pairs of 100 calls in codec startup use this routine. |

These are instruction counts and conditional timing models. The cached and executing clocks at those calls, branch refill cost, interrupts, pad delays and transaction success were not measured.

## Recommendation

Keep headphone power disabled pending board-level identification of GPIO1.4, GPIO2.2, RESET and both VCP_FILT rails. The most discriminating future observation is a stock startup and shutdown capture on those nets alongside I²C. Determine whether the first `0x0b0000 = 0x1f` transaction is acknowledged while GPIO1.4 is low, whether GPIO1.4 rising brings up both bipolar rails, and whether GPIO2.2 falling removes DAC power or asserts reset. For any later implementation, use the datasheet's VP/RESET order, acknowledged mode write and ≥8 ms guard before external rail enable, and verify both rail thresholds before headphone power. On exit verify PDN_DONE and the ≥8 ms guard before removing the external supplies, then confirm high impedance before clearing EXT_VCPFILT and HV_EN. [Amplifier prerequisites](codec.md#stock-scope-reference-and-amplifier-prerequisites)

See [stock audio instrumentation](stock-trace.md) for executable startup and teardown checks with simulated controller results.

## Reproduce offline

Run from the repository root with the saved slot backup and local Capstone setup. The script verifies the full slot SHA-256, resolves the callback records in their owning modules' initialized data, and scans all module code ranges for selected immediate branches. Its GPIO argument pass recognizes the local three-move pattern, including the M0+41be tail call. Review the disassembly around candidates. A halfword scan can match literal data or the second half of an instruction, and the search does not cover computed branches, register arguments outside the local pattern or inlined GPIO writes.

```sh
slot="$(cat target/usb/backup-path)/slot-0.bin"
PYTHONPATH=target/ref python3 -B board/research/stock_rails.py "$slot" \
  0:99ae:9a94 22:4a4:558 22:608:634 28:1190:1200 28:12aa:130c \
  13:3a:ac 13:830:860 0:179f8:17a2c 0:3c1a:3c1c 14:260:280 14:6bc:750 \
  60:b58:b70 60:c5a:cb6 0:1563c:15664 0:1580e:15810 \
  0:19ac4:19b2e 33:2f80:2fd8 0:3e5e:3e86 33:20b4:20e0 \
  33:2144:215a 33:1cf4:1d58 0:140c0:14188 9:36a:3ac 21:222:25a \
  0:4534:459e 0:460a:463e 0:1920c:1924c 0:4162:41c2 0:3f98:3fba 0:9b50:9b62 \
  11:6d0:6ee 33:23c2:23e0 0:4042:40a6
```
