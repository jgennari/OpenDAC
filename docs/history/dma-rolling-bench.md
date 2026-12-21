# TXR2 disconnected-pad IRQ bench

TXR2 is an additional command in the standalone `live-dma-trial` RX64
monitor. TXD1 and TXL2 retain their selectors, caches and finite transfers.
Use the same standalone Loader handoff, CALB-first sequence, and isolated-pad
fixture documented for [TXL2](dma-linked-bench.md). Both I²S1 pinmux routes
must remain disconnected. The monitor never turns on the DAC or amplifier.
An internal marker stream supplies evidence for the independently isolated
capture path.

TXR2 uses the existing guarded 15,520-byte TXL2 reservation. It seals two
banks before the first channel enable. Bank 0 contains 480 and 401 source
frames. Bank 1 contains 463 source frames and 480 silent frames. CTL_H
uses stereo word counts. The first bank ends on the short source descriptor
with SAR `0x0301bba8` and count 802. The second ends on the silent descriptor
with SAR `0x0301dc20` and count 960. A dedicated silent frame inside the
immutable terminator seeds both LLP arms. The descriptor audit allows the
existing count/DONE updates and checks every immutable descriptor word,
every payload word and both guards after verified halt.

Cortex-M3 external IRQ 6 uses vector 22. Thread mode validates that DMA,
I²S and inherited IRQ state are quiet. It primes and starts the serializer,
publishes a short-lived IRQ context and enables only channel-5 transfer and
error delivery. The context pointer is scrubbed after PRIMASK is restored.
Polled USB, CAL and Loader code execute under their original interrupt
policy. TXR2 checks the same isolation, clock, reset, VTOR, memory,
quarantine and route restoration gates as TXL2. The TXR2 command initializes
its caches at `[0x03007240, 0x030072b0)` and uses
`[0x03007300, 0x03007308)` for the dispatch record. These ranges sit
between existing handoff state and the CAL marker.

At the first terminal IRQ, the controller checks that the DMA arm retired,
acknowledges the events and arms the sealed successor with TX still running.
When disabled CFG reports FIFO_EMPTY low, the active terminal descriptor's
exact end SAR and word count must match with no software suspension, LLP
zero, RAW_BLOCK and RAW_TFR asserted, and the serializer still running.
The firmware allows up to eight terminal samples and uses an 8 µs settle
deadline. It checks for at least eight words in the I²S FIFO after programming
the successor and sets a 25 µs limit from IRQ entry to confirmed rearm.
The final IRQ waits for FIFO empty and two additional frame periods, then
locks out delivery and completes the existing bounded cleanup. Clock
rollback and all immutable memory audits happen in Thread mode. An expired
or invalid terminal proof routes through bounded isolated halt and existing
quarantine.

Thread mode spends at least 600 µs in each of two SysTick-only wait windows.
The first must contain IRQ entry and successor rearm. The second must
contain final IRQ entry, terminal proof and completion of stop. The window
start is 430 µs before each predicted wire endpoint. A window that misses
its event fails the evidence check. External IRQ delivery stays open.
A successful report covers two arms and two retirements, 1,344 source
frames and aggregate wire time for 1,824 frames.

## Live protocol and cached evidence

Use opcode `0x16`, selector `0x52` at byte 8 and a little-endian rate in
bytes 4–7. The command uses one attempt per rate per boot. Rate 0 reads the
latest TXR2 result. The reply uses the TXL2 field layout and magic `TXR2`.
On success, detail is the shorter of the two measured stall windows, in
48 MHz cycles.

Rate-zero selector `0x57` reads `TXRW`. Its twelve u32 values are rate,
handoff begin/end, final begin/end, handoff IRQ entry, rearm, final IRQ
entry, EOF proof, verified stop, raw SysTick origin and minimum gap cycles.
The unused last two words are zero. Timing values are elapsed Core A cycles
relative to the raw origin. An unobserved timing event is `0xffffffff`.
An all-zero payload represents an unpopulated cache. The existing TXLD/TXLH
register caches apply to the latest claimed linked attempt.

The host decoder supports `--rolling --status`, `--rolling --snapshots`
and offline `--replay FILE`. An authorized fixture operator can use
`--rolling --isolated-device RATE` on the verified standalone slot.

## Physical 88.2 and 96 kHz register results

The standalone TXR2 monitor passed both programmed rates on Echo Nano
HW 1.0.0 with both I²S1 pad routes disconnected. The install record
`target/v02/txr-install.log` records matching primary and stock 1.6.0
secondary readbacks, return from Loader to Live, the expected RX64
startup proof and eligible CAL validation. The primary candidate SHA-256
was `683075d2ea256593b9c429b9daec25eeaa7d415ff59b5e0ddac25ec71e320148`.
The ELF SHA-256 was
`c54c59d6d7452d0816b2c348ff223b2b395f7b291848639b68de54a337ff8b36`.

Start and cache results matched for both rates. Each reported `complete`
and `restored`, 1,344 source frames, two terminal events, 24 prefill and
peak FIFO words, zero DMA error and TX status, and zero final FIFO and
channel enable. Flags were 7 and the report passed the memory checks.
Both failure caches were empty. Offline replay decoded the saved raw
reports in `target/v02/capture/r88-{start,cache,snapshots}.json` and
`target/v02/capture/r96-{start,cache,snapshots}.json`.

| Programmed rate | Reported TX cycles (nominal for 1,824 frames) | Handoff / final foreground window | Handoff IRQ to confirmed rearm | Final IRQ to EOF proof / verified stop |
| --- | ---: | ---: | ---: | ---: |
| 88.2 kHz | 993,112 (992,653) | 28,816 / 28,816 cycles (600.33 / 600.33 µs) | 912 cycles (19.00 µs) | 547 / 9,000 cycles (11.40 / 187.50 µs) |
| 96 kHz | 912,374 (912,000) | 28,816 / 28,812 cycles (600.33 / 600.25 µs) | 912 cycles (19.00 µs) | 547 / 8,412 cycles (11.40 / 175.25 µs) |

TXRW puts handoff IRQ entry and confirmed rearm inside the first window,
and final IRQ entry, EOF proof and verified stop inside the second.
The 48 MHz SysTick measurements put confirmed rearm 6 µs inside the
25 µs firmware limit. The successful runs leave the raw terminal
registers, including FIFO_EMPTY at acceptance, unobserved.

Before installing TXR2, the corrected finite TXL2 monitor also passed
after reboot in reverse order, 96 kHz then 88.2 kHz. The saved
`target/v02/capture/c96-*.json` and `c88-*.json` reports replayed as
`complete` and `restored`, with one terminal event per rate, a
576,000-cycle foreground gap (12 ms), and empty failure caches. The
reported TX times were 912,406 and 993,024 cycles respectively.
See the [earlier finite runs](dma-linked-bench.md#physical-882-and-96-khz-register-results).

The physical pass qualifies the disconnected-pad register path and the
observed IRQ timing for a fixed successor. Independent LRCK/BCLK and
bit-exact SDOUT capture, the first actual accepted successor burst,
analog output and induced hardware fault recovery remain open. The install
log establishes the Loader transition into this monitor. A post-trial
Loader return is a separate check.

## Verification and engine handoff

**Historical verification, removed in v0.3.0.** The retired Python/Unicorn linked verifier executed the ARM monitor and its actual IRQ vector. The fixture modeled exception entry/return, a paced FIFO and LLP writeback. At 88.2 and 96 kHz it compared every wire word, confirmed the two bank terminals and stop occurred in their recorded 600 µs windows, timed the first accepted successor write and checked IRQ restoration and stack bounds. It also exercised a false short-terminal witness and late or missing delivery. The TXL2 and TXD1 ARM replays and both Loader layout replays were run from the existing TXL2 procedure on the same ELF.

This bench prepublishes a fixed successor. For streaming, the producer
publishes a sealed inactive bank using release ordering, and the IRQ
consumer acquires it and returns free credit only after retirement and
successful rearm. Retain both banks and record the verified terminal or
attempted enable phase on a fault until isolated stop confirms ownership.
Use a permanent silent seed outside reusable source slots. A full
three-source-block bank buys 15 ms of producer time at 96 kHz. The
[continuity design](../firmware/dma-chain.md) and the IRQ prototype handoff also cover
short EOF and starvation. A regular player needs separate IRQ stack,
reserve, clock ownership and I/O interference qualification.

The ARM fixture models instruction, FIFO and bus timing. At eight
observed FIFO words the arbitrary-phase reserve is seven word slots,
about 36.46 µs at 96 kHz. Before selecting the native IRQ path, capture
the short source terminal witness and successor burst independently at
both rates, measure latency under real foreground work, verify stack
high-water and exercise physical recovery. A fixed two-bank pass leaves
repeated publication, bank reuse and continuous playback under SD, UI and
Live load open.
