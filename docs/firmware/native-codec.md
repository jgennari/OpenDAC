# Native stereo PCM24 on the Nano

The opt-in [native setup](../../board/src/codec/native.rs) programs a muted CS43131 receiver and a stopped RKNanoD I²S1. It covers stereo 24-bit source samples carried in two 32-bit I²S words. The experimental player selects this route for supported 24-bit stereo FLAC. The regular PCM16 path continues to use 48 kHz.

| Source rate | CS43131 rate at 0x01000b | ASP N/M at 22.5792 MHz | SoC fractional divider from 48 MHz | I²S1 bit clock |
| --- | --- | --- | --- | --- |
| 44,100 Hz | 01 | 1/8 | 147/625 | 2,822,400 Hz |
| 48,000 Hz | 02 | 20/147 | 32/125 | 3,072,000 Hz |
| 88,200 Hz | 03 | 1/4 | 147/625 | 5,644,800 Hz |
| 96,000 Hz | 04 | 40/147 | 32/125 | 6,144,000 Hz |

DS1155F2 Table 4-6 gives the receiver ratios and §7.1.7 gives the rate codes. All four rates support the existing direct 22.5792 MHz crystal path and clock-input ASP. RKNanoD TRM Fig. 3-2 and §§3.6–3.7 place the I²S1 prescaler before the fractional divider. It divides by one with the 48 MHz idle APLL or by four with the 192 MHz playback APLL. CKR uses `0x00033f3f` at 44.1/48 kHz and `0x00013f3f` at 88.2/96 kHz for divisors of four and two respectively and a 64-clock frame. TXCR `0x401f` uses the existing MSB-first normal I²S framing with 32-bit words. The divider arithmetic predicts the same nominal frequencies under both profiles. [CS43131 datasheet](https://jp.cirrus.com/docs/ds/cs43131-datasheet.pdf) · [RKNanoD TRM](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf)

In the digest-verified 1.6.0 reference slot, M0+1564a selects rate code 03 at +156d6 for 88.2 kHz and 04 at +15720 for 96 kHz. It writes the stock 32-bit channel sizes before branching on the rate. M0+6700–676c returns CKR `0x00013f3f` for both. The Nano's muted 48 kHz route already uses the SoC fractional-divider branch with the MCLK output gated. The new rates use the same branch while the DAC runs on its own crystal. [Stock codec analysis](../hardware/codec.md) · [Stock I²S analysis and muted bench evidence](../hardware/i2s.md)

## Integration

1. Select `native::Format::from_hz` from the stereo native PCM24 stream metadata. Use the clock controller's confirmed rate after the quiet-window clock transition. Keep that profile stable through I²S restore. [Rate pairing](rate-pair.md)
2. Reserve the transport and disconnect its audio pads. With the headphone stage down and the PCM path muted, call `format.configure_i2s_for_rate(&mut registers, parent)` using the existing `panel_bus::Registers` interface. The original `configure_i2s` entry point selects `Rate::Idle`. Keep the returned `ClockRestore`. Setup verifies the expected locked parent, idle TX/RX, idle FIFO clear, empty FIFOs and disabled I²S DMA. It verifies written fields and attempts to restore its snapshot on a setup readback failure. Treat a restore failure as a transport fault.
3. Use the existing codec startup through crystal ready and the direct-clock switch. While power state reads `0xf6`, call `format.configure_codec(&mut io)` in place of the legacy `FORMAT` and rate writes. The `shutdown::Io` backend confirms isolation, and the helper verifies the power state, mute byte and clock selection before programming. Keep the existing pad, interrupt, HP, gain, and unmute checks around this insertion. On a codec failure use the existing receiver recovery path while holding isolation.
4. Use the current user gain and fade policy at the source rate. `pack_pcm24` converts each signed PCM24 result into the TX word with the same quarter-scale factor as the legacy `i16 << 14` feeder. The `i32 << 6` representation retains all 24 bits after that exact power-of-two attenuation. Configure ASP for 32-bit words so it receives the low two bits that would fall outside a 24-bit slot after attenuation. Write left then right, with one 32-bit DMA beat per sample. The native module leaves the codec's separate volume, gain and mute controls to the existing lifecycle.
5. Hold clocks and feed the established silent tail through mute and verified HP/ASP shutdown. Follow the existing stop path to halt TX, disable I²S DMA, clear the FIFOs and disconnect the pads, then call `restore.restore(&mut registers)` under the same APLL profile. Return the controller to idle after the route restore verifies. Resume legacy playback through its full 48 kHz receiver setup. A full 32-word TX FIFO lasts about 181 µs at 88.2 kHz or 167 µs at 96 kHz. Qualify DMA service through codec transfers and shutdown at the selected rate.

## Verification and remaining gates

The register tests cover exact nominal divisors for all four formats under both profiles, abort on codec I/O and readback faults, entry-state rejection, clock rollback and restore, and equivalent PCM16/native level with retained source precision. The composed test runs the clock controller and the native route on one register bank from idle through boost and back. The local recording test reads both files' FLAC STREAMINFO and exercises the matching setup under both parent profiles in the mock register banks. The 88.2 kHz file has 14,985,173 frames and the 96 kHz file has 16,416,000 frames. Both are stereo PCM24 sources.

```sh
CARGO_TARGET_DIR=target/exp-rate-pair cargo test --offline --locked -p echolab-board --test native_codec -- --include-ignored
```

Firmware integration still needs a verified isolation backend and an authoritative transport lifecycle shared with DMA and the clock owner. Hardware qualification needs measured LRCK/BCLK, serial data alignment and ASP status at all four rates, followed by output level and mute/stop checks. The previous 48 kHz shutdown retest used the timed fallback, so fresh physical power-down completion remains open. Decoder throughput, refill headroom, and high-rate end-to-end playback remain separate checks. [48 kHz shutdown evidence](player-stop.md)
