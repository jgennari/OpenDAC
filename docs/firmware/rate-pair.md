# Native FLAC I²S1 clock profiles

The experimental native route supports stereo PCM24 at 44.1, 48, 88.2 and 96 kHz under both the 48 MHz Loader APLL and the 192 MHz playback APLL. Both profiles feed the I²S1 fractional divider at 48 MHz nominal. The codec uses the same native format settings under either SoC profile. [Native codec](native-codec.md) · [Playback clocks](playback-clocks.md)

| APLL profile | APLL_CON1 | CLKSEL0 | I²S1 prescale | CLKSEL3 masked field |
| --- | --- | --- | --- | --- |
| `Rate::Idle` | `0x9501` | `0x0330` | ÷1 | `0x0100` |
| `Rate::Playback` | `0x9441` | `0x0333` | ÷4 | `0x0103` |

The source is the SoC PLL branch in CLKSEL3 bit 15, with fractional output selected in bits 9:8 and the prescaler encoded as divisor minus one in bits 6:0. TRM Fig. 3-2 shows the prescaler ahead of FRACDIV1. The route programs `147/625` for 44.1/88.2 kHz and `32/125` for 48/96 kHz. I²S1 CKR divides the resulting 11.2896/12.288 MHz by four at base rates or two at double rates for BCLK and uses 64 BCLKs per stereo frame. TXCR selects two 32-bit I²S words. The route gates the external MCLK output. The previously tested muted 48 kHz route used the same fractional branch and external MCLK gating. [Local TRM evidence and stock I²S analysis](../hardware/i2s.md) · [TRM Fig. 3-2 and CLKSEL3](https://rockchip.fr/Rockchip%20RKNanoD%20TRM%20V1.0.pdf#page=22)

The integrated player stages an equivalent doubled ratio on bypass. It then selects the fractional route, verifies the mux and writes the nominal ratio while that route is active. On the Nano, reading back FRACDIV1 after a bypass write could show the new ratio even when DMA ran at the old rate. The player measures silent DMA completions before unmuting. [Clock trials](../history/native-trials.md#integrated-player)

## Integration

1. Select `native_pipeline::Profile` from the native stream metadata and use it for the codec format and DMA rate. Within the reserved quiet boundary, select the clock controller's rate and complete its timing callback before enabling audio or launching Core B.
2. Call `profile.format().configure_i2s_for_rate(registers, rate)` with the controller's confirmed rate. The helper compares the locked APLL, normal mode and core/APB clock tuple to the expected profile before I²S writes. `ClockError::ParentClock` means the requested profile did not match the register readback. The convenience `configure_i2s(registers)` entry point selects idle.
3. For a qualified `native_session::Board` implementation using the boosted hooks, use `native::ClockRestore` as `BoostRestore`. Call the new helper with `Rate::Playback` from `configure_boosted_i2s`. In `restore_boosted_i2s`, delegate to `restore.restore(self.registers())`. Advertise boost support only after the board route qualifies. Prepare the isolated muted receiver with the existing crystal and direct-clock sequence, call the matching `configure_codec`, and bind the matching decoder and DMA profile. [Session](../../board/src/native_session.rs) · [Pipeline](../../board/src/native_pipeline.rs)
4. On setup readback failure, `ClockError::Readback` confirms rollback of the I²S snapshot. `ClockError::Restore` requires retaining the reservation for recovery. At teardown, retire the worker and DMA, verify receiver recovery, and restore the stopped I²S snapshot while the same parent is active. Return the controller to idle once restore verifies. Keep pads disconnected and the receiver isolated through the clock changes. [DMA drain and ownership](../hardware/dma-audit.md) · [Receiver stop](player-stop.md)

## Verification and remaining work

The host tests exercise all four formats under both APLL profiles and use one bank for a real `playback::Controller` transaction and the I²S setup, with a separate mock for the codec control bus. They cover requested/observed parent mismatch, unlocked or partial clock states, setup write faults, failed rollback, and explicit restore retry. The test with the two local recordings checks stereo PCM24 STREAMINFO and configures both profiles for each format.

```sh
CARGO_TARGET_DIR=target/exp-rate-pair cargo test --offline --locked -p opendac-board --test native_codec -- --include-ignored
```

The register model establishes nominal frequencies and configuration sequencing. Oscilloscope measurements on Nano are still needed for both profiles and all four rates, including LRCK/BCLK, jitter, slot alignment, MCLK gating and codec readiness. Hardware qualification also needs the clock transition and timebase, exclusive Core B and DMA memory, worker retirement, storage and scheduler service budgets, and measured muted shutdown. The earlier on-device 48 kHz conversion runs hit the decode guard on both recordings. See the [native playback results](../history/native-trials.md#integrated-player) for frame counts and Stop behavior. [Earlier hardware retest](../history/large-card.md#hardware-retest) · [Core B qualification](../verification/core-qualification.md) · [DMA evidence](../hardware/dma-audit.md)
