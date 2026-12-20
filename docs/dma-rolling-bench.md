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

## Verification and engine handoff

`board/hello/live_dma_rolling_verify.py` executes the ARM monitor and its
actual IRQ vector in Unicorn. The fixture models exception entry/return,
a paced FIFO and LLP writeback. At 88.2 and 96 kHz it compares every wire
word, confirms the two bank terminals and stop occur in their recorded
600 µs windows, times the first accepted successor write and checks IRQ
restoration and stack bounds. It also exercises a false short-terminal
witness and late or missing delivery. Run the TXL2 and TXD1 ARM replays
and both Loader layout replays from the existing TXL2 procedure on the
same ELF.

This bench prepublishes a fixed successor. For streaming, the producer
publishes a sealed inactive bank using release ordering, and the IRQ
consumer acquires it and returns free credit only after retirement and
successful rearm. Retain both banks and record the verified terminal or
attempted enable phase on a fault until isolated stop confirms ownership.
Use a permanent silent seed outside reusable source slots. A full
three-source-block bank buys 15 ms of producer time at 96 kHz. The
[continuity design](dma-chain.md) and the IRQ prototype handoff also cover
short EOF and starvation. A regular player needs separate IRQ stack,
reserve, clock ownership and I/O interference qualification.

The ARM fixture models instruction, FIFO and bus timing. Before selecting
the native IRQ path, root needs fixture capture at both rates, including
the short source terminal witness, first actual accepted successor burst,
all LRCK/BCLK/SDOUT words, pad isolation, guard integrity, clean stop,
route rollback and Loader return. At eight observed FIFO words the
arbitrary-phase reserve is only seven word slots, about 36.46 µs at 96 kHz.
Measure latency under real foreground work and verify stack high-water
before allowing concurrent decode or I/O at rearm.
