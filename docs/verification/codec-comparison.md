# Independent codec verification • December 17, 2026

> This record used a historical gain image. The gain build and replay commands below refer to the original revision. [Active builds](../build-map.md)

Objective 2 passed for the offline driver and the independent muted Live build on Nano HW 1.0.0. The external rails and headphone amplifier were simulated only. The physical test kept PDN_HP asserted throughout.

## Reproduce offline

Run from the repository root with the local [stock research environment](../history/stock-options.md). The comparison reads the pinned 1.6.0 backup named by `target/usb/backup-path` or the slot file in `ECHOLAB_STOCK_SLOT`. The firmware build and Rust tests have no such dependency.

```sh
./scripts/compare-codec.sh
./scripts/compare-codec.sh --matrix
cargo test --locked --offline -p echolab -p echolab-board
cargo test --locked --offline -p echolab-board --example codec_trace
env -u ECHOLAB_STOCK_SLOT ./scripts/live-rx-verify.sh --gain
```

The stock exporter (historical script, removed in v0.3.0) runs startup and the active M33 callback in Unicorn. The [host recorder](../../board/examples/codec_trace.rs) runs the Rust rail policy, [receiver](../../board/src/codec/receiver.rs), gain staging and isolated startup against one simulated register bank. It forks that state at shutdown to test both the bus-only executor and the complete rail policy independently. Each branch must stop at its own first failure. The two shutdown sections represent alternative executions.

The comparison (historical script, removed in v0.3.0) checks every stock row against the disassembly and callback contract, then derives the expected Rust sequence from that validated run and the policy below. It checks ordering, values, failure flags and length. Each invocation replaces `target/codec-compare/trace.jsonl` with one JSON record per case. Arrays use decimal integers. Transfer rows carry the register, the byte for writes and receives, and a final failure flag. A failed receive has a placeholder zero. Status is simulated. The mask metadata describes interpreted bits, while writes to F0010 and F0011 contain the actual interrupt mask bytes. Stock delays preserve the service offset and raw argument. Rust waits advance a synthetic microsecond clock. Neither measures hardware time.

### Offline results

Default filter 0, gain 0 and balance 12 produced 87 stock and 298 Rust rows including the 150 µs clock switch wait. Changing register 0x040010 from 1 to 0 in a copy of the Rust trace failed at zero-based operation 59. All 36 combinations of filters 0–5, gains 0–1 and balances 0, 12 and 24 passed, plus 144 injected faults. The Rust suites passed 184 tests and the recorder passed two more, including failure at every receiver transfer and a clock-ready timeout.

| Area | Intentional differences checked |
| --- | --- |
| Supplies | Stock requests Class H twice and drives GPIO1.4 twice, then GPIO2.2 low during cleanup. Rust requires independent isolation, reset, supply order, impedance and voltage evidence. The recorder supplies synthetic values. No physical GPIO mapping is inferred. |
| Clocks and framing | Rust clears stale status, sets mask E7 before crystal bias, polls up to 128 times for ready, selects the source early and verifies the 15 shared format writes. It adds 48 kHz rate 02 and uses the Live receiver's ASP mask 00 in place of 07. The stock delay services provide no calibrated readiness bound. |
| Settings | Filter codes match, including no write for input 5. Rust reports the requested HP gain and B/A balance codes but applies low gain 10 and matched 78 attenuation under mute. It preserves AB with both mute bits set. Stock AC clears them. Channel swap, jack detection, the attempted read-only D0001 write and the unexplained 180000 sequence are excluded from the muted diagnostic. |
| Amplifier | Both models reach F6, B6 and A6 in order. Only the isolated offline model reaches A6 on the Rust side. It checks identity, mode, clocks, levels, mute, supplies and power, uses the temporary 80032 setting and waits 12,000 simulated microseconds before restoration. |
| Power-down | Stock writes 00 to mask 1, 10 to power, FF to status and 40 to power. Rust preserves unrelated bits, holds mute for 150 ms, changes 87 to 86, discards stale status, rechecks mute and power, and writes B6. After an 8 ms guard it requires fresh PDN_DONE within 101 samples before F6 and mask restoration. The simulated event arrives at 10 ms. Only the rail branch continues through high impedance, Class H restoration, vendor cleanup, reset and supply removal. |
| Transfer faults | Each side fails its first write, first selector, first receive or final ASP power-down write in separate runs. Earlier guards make the first native accesses different registers. Stock continues, including receive after a rejected selector. Rust stops with a fault and keeps isolation engaged. Startup exposes the failed phase. Shutdown reports the last verified checkpoint. A partly applied write still requires independent recovery. |
| Stream cleanup | The reference checks dispatch F1/1, all 11 cleanup service calls and GPIO order. Their bodies are intercepted. Live uses its own fade, FIFO drain, I²S halt, receiver and pin cleanup. The ARM test below exercises the actual implementation across repeated starts. |

### Independent Live emulation

The unmodified muted hardware path uses shared framing and bench attenuation. The simulated rail executor and amplifier sequence are excluded from Live. The independent `live-gain` ELF matched the packaged ELF byte for byte. RX used 28,264 of 32,768 bytes. The stack watermark reached 3,064 of 4,096 bytes during the tested boot, playback, fault and Loader paths. This measures changed memory in emulation and gives no worst-case interrupt bound.

The sustained verifier (historical script, removed in v0.3.0) preserved emulated GPIO and I²S state across stops at 5,601 and 12,609 frames. Both faded for 480 frames. The next run completed 144,000 frames. Stop after completion preserved the report. A channel A mismatch returned error 37 with zero TX activity. USB diagnostics, input, framebuffer, invalid-token rejection and acknowledged Loader reset after 200 ms passed. The startup verifier also passed with OLED NACK and receiver faults.

## Nano digital evidence

With the jack empty and other HID clients closed, the [checked deployment](../history/pinned-deploy.md#muted-stereo-volume-check) ran `./scripts/deploy.sh install-gain` followed by `./scripts/deploy.sh test-sustain`. The local packaging and backup checks use stock data separately from compilation. Live acknowledged Loader, which enumerated as 2207:262d. Both full 11,534,336-byte readbacks matched. The identical primary required no flash writes.

| Slot | SHA-256 |
| --- | --- |
| Independent Live primary | `a8b28eb90941a74a0e6c6df9a73414c5f85aad3a20d3f44564aa38e47b4e46d9` |
| Stock secondary | `20e597ab1d62c50039f6977c7a7ee7aa4e1e2f7a576cba181810cbffbfbf3a45` |

Live returned at 1,269 ms uptime with DAC ID 43 13 10 and flags zero. Both early stops ran from frame 7,354 to 7,834. The 512-byte framebuffer checksum remained 29c66f8a during playback. Both full runs completed 144,000 frames with error zero and receiver samples 00/00/00/00. Local results are under `target/deploy/slots-j6ldkmc9` and `target/deploy/test-1g2jlxvh`.

## Measured analog

No analog output was enabled or measured. The [remaining electrical evidence](analog-evidence.md) determines whether a physical isolated amplifier cycle is appropriate.
