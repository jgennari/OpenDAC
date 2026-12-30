# Live Nano wheel capture during render

On the combined release baseline (`92fcff4`), a battery-mode Virtual Nano
missed the first detent with no extra delay after the 440 Hz observation
window. The wire still carried 440 Hz when the editor should have reached
540 Hz. A temporary PC trace sampled the baseline at the start of the
800 µs intermediate phase and every 200 µs through it. All five PCs landed
in the per-sample gain and packing loop inlined into native playback.
The 400 µs foreground polling schedule cannot interrupt that loop.

Live playback now captures GPIO phases at the refill service boundary and
every 32 generated frames within a refill. The service boundary also runs
during live panel and codec work between refills. The callback records
ordered GPIO snapshots for delivery on return to the foreground. The
existing quadrature decoder processes them before the next scheduled pin
sample. If the bounded snapshot buffer fills, the decoder rebases from
the next available phase. Button debounce, hold timers and ADC input
still use the regular control poll. Live tools keep the 400 µs poll
target. SD music uses the prior 1,000 µs target to preserve its foreground
budget for SD and display work.

The renderer still fills and submits the same 480-frame block. The
callback runs between samples, and the oscillator, gain ramp, retuning
crossfade and finite source cursor use the same per-block state and
arithmetic. DMA and IRQ service are unchanged.

## Reproduce and verify

Build the linked baseline at `92fcff4` before applying the capture change
and save its ELF. Then run the updated test against that ELF.

```sh
./scripts/player.sh build
cp "$(./scripts/player.sh path)" target/060-capture-baseline.elf

NANO_RX="$PWD/target/060-capture-baseline.elf" cargo test --offline --locked --release \
  -p opendac-sim --test lifecycle live_tools::linked_gpio_detents_in_menu_and_live_sine \
  -- --ignored --exact --nocapture
```

Build and verify the candidate with the following commands. The FLAC
replay requires `flac` on PATH.

```sh
./scripts/player.sh build
elf=$(./scripts/player.sh path)
NANO_RX="$elf" cargo test --offline --locked --release -p opendac-sim \
  --test lifecycle live_tools:: -- --ignored --nocapture
NANO_RX="$elf" cargo test --offline --locked --release -p opendac-sim \
  --test nano_endurance -- --ignored --nocapture \
  live_sine_frequency_refresh flac_navigation_latency
cargo run --offline --locked --quiet -p opendac-xtask -- verify-memory "$elf" --profile player
node scripts/audit-player-panics.mjs "$elf"
./scripts/player-metrics.sh "$elf" target/060-capture-metrics.tsv target/060-capture-size.json
cargo test --offline --locked -p opendac-board --test wheel_power
cargo test --offline --locked -p opendac --lib signal::live::tests
./scripts/check.sh
```

The GPIO replay starts at zero offset, retains the prior 2.5 ms offset
and adds several starting points within the 10 ms audio block. At each
offset it checks two forward and two reverse detents individually against
the decoded PCM, along with wire cadence, signal during retuning and
codec shutdown. The OLED replay uses the original deadline and checks
that sampled frames contain either complete frequency value.

## Results

All six linked Live tests passed. The GPIO replay registered all 36
live detents across nine offsets from 0 to 7.5 ms. The linked OLED model
reached 441 Hz in 194.25 ms and returned to 440 Hz in 182.00 ms.
Both edits met the 220 ms deadline with continuous digital audio.
The FLAC rocker updates took 212.00 ms playing and 190.75 ms paused
against the 225 ms deadline, with zero faults and underruns.

The linked memory gate reported 4,988 B of low RX headroom against a
4,096 B minimum and a 32 B compile-time Scratch gap. The linked restart
workload peaked at 112 of 4,096 B on MSP and 6,520 of 8,192 B on PSP.
The panic audit reported eight direct application sites and three
indirect calls in crash-path functions. The tested ELF SHA-256 was
`2349015315d2e38ecba4159697b34c268041f5b67301f0a2b6a1cba43c72355b`.

## Limits

The replay exercises modeled GPIO, OLED and digital audio. The selected
offsets and 800 µs phase spacing are stress cases. The work does not
establish worst-case capture gaps across all foreground operations or
measure physical contact bounce, OLED scanout or analog output.
