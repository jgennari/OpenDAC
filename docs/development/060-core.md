# v0.6.0 linked Virtual Nano core and catalog qualification

The replays executed the supplied IRQ player ELF in Virtual Nano. Its SHA-256 was
`217904d214974e256f6055117710a1463893c1f771b5370da02d6451a3e9bd05`.
The simulator and fixture baseline was `b867223`. All 15 selected linked
replays and the host suite (`./scripts/check.sh`) passed.

The offline memory verifier passed for this ELF. The 131,072-byte catalog
starts 9,216 bytes above the 72,704-byte codec arena and ends 49,152 bytes
below RX. The CAL worker reservation is 54,272 bytes in HIGHRAM0. Its
225,280-byte RX mirror is in HIGHRAM1.

## Coverage and invariants

| Check | Linked evidence |
| --- | --- |
| Core B mailbox and retirement | The [direct worker replay](../../sim/src/nano/dual_tests.rs) checks the CAL mirror against the linked RX image and preserves the word on each side. It parks Core A, services compressed input requests up to 1,024 bytes and drains published PCM slots of at most 128 frames through the FLAC's declared EOF. Full-player [dual-core replays](../../sim/tests/dual_core.rs) exercise foreground and worker together. Retirement checks require CAL reset and gating, the original CAL clock registers, idle SD, TX and DMA off, closed IRQ delivery, empty output FIFOs, codec asleep, headphone rail off and intact Core A stack floors. |
| Shared RAM handoff and quarantine | The [session replays](../../sim/src/nano/session_tests.rs) check Music → USB File → USB DAC → Music, with active 96 kHz FLAC before the handoff and replacement 88.2 kHz FLAC afterward. USB File zeroes the 32 KiB overlay shared with native playback. USB DAC initializes the overlay for its queue. The tests check 19,712 seeded words across the three reserved spans around the codec and catalog. With stuck DMA, phase 6 retains Music ownership and the overlay, leaves DMA channel 5 enabled with IRQ delivery closed, mutes the codec and rejects Loader entry. |
| Startup and worker faults | The [dual-core replays](../../sim/tests/dual_core.rs) distinguish an undefined CAL reset instruction (fault 8, detail 14), a missing startup acknowledgment (fault 8, detail 15), and a corrupt first FLAC frame (fault 21). Each credits zero frames and retires silently with zero cleanup fault. The [CAL panic replay](../../sim/src/nano/crash_tests.rs) enters the linked panic shim during live output. Core A observes fault 10 with software latch detail `0x30000001`, asserts CAL reset, stops TX and DMA, mutes output, and preserves the preexisting Core A crash marker. |
| Mixed-rate clock changes | The [rate-change replay](../../sim/tests/dual_core.rs) captures modeled host sample rates and live route registers for 48 kHz WAV → 44.1 kHz MP3, with two DMA starts and restoration of the original idle route. Wire PCM is checked against the synthesized WAV and pinned MP3 reference. The [mixed album replay](../../sim/tests/nano_endurance.rs) repeats 48 kHz FLAC → 48 kHz WAV → 44.1 kHz MP3 on one boot, including two power-downs on the second pass. |
| Recovery under load | The [deadline replay](060-recovery.md) stalls Core A foreground for 60 modeled ms during 96 kHz FLAC. It checks one underflow, one PRF1 deadline miss, IRQ detail 10, fault 24, and zero cleanup fault. No host PCM is admitted after emergency mute. After Back and explicit Play, one new DMA start delivers the full 100,000-frame fixture from frame zero through clean EOF, with zero deadline misses. The [SD removal replay](060-storage.md) verifies retirement during live FLAC and explicit restart from a replacement card on the same boot. |
| Catalog RAM under playback and remount | The [catalog replay](../../sim/tests/nano_endurance.rs) checks the 128 KiB SYSRAM0 reservation `0x03024000..0x03044000` directly. It verifies all 32 distinct artist tags in RAM while WAV TX and DMA are active, after traversing the first and last Artists pages, Albums, and the active file. After ejection, the replacement card publishes exactly three different artists on the OLED with corresponding tags in the same reservation. No new DMA transport starts during eject and remount. |

## Measurements

The modeled clock route changed as follows. CRU columns are offsets from the
clock and reset unit base. The gate column records its low four bits.

| State | Rate from modeled I²S | CRU + 0x20 | CRU + 0x54 | Gate + 0x84 |
| --- | ---: | --- | --- | --- |
| WAV TX | 48,000 Hz | `0x0103` | `0x0020007d` | `0x4` |
| MP3 TX | 44,100 Hz | `0x0103` | `0x00930271` | `0x4` |
| Retired | TX off | `0x0202` | `0x0003000d` | `0x0` |

The WAV contributed 9,617 exact source frames. MP3 finished at 27,342 of
27,342 frames with zero reported fault, underrun and cleanup fault.

The 96 kHz starvation replay credited 1,440 of 100,000 source frames before
retiring. Emergency mute arrived 2,936,184 modeled cycles after the hold
began (61.17 ms at 48 MHz). The subsequent 54,858 clocked I²S slots were
all zero. Back left NTV1 and PRF1 unchanged and caused zero DMA arms or
starts. Explicit Play cleared the miss counter and reached exact EOF.

After live FLAC card removal, the OLED showed NO CARD on the 11th
million-instruction slice. The wire carried 768 further signal frames,
excluding pre-eject USB traffic. The session retired with fault 241 and
zero underruns or cleanup faults. The replacement FLAC reached exact
12,289-frame EOF after explicit Play.

The catalog replay checked 330,000 WAV stereo frames across 165 navigation
slices. Each slice contained 2,000 frames with the fixture's expected
channel relationship. The same arena then held the three replacement tags
while the OLED showed only the replacement artists.

Both stuck DMA fixtures reached phase 6 with output fault 24 and cleanup
fault 66. This path preserved ownership and prevented another output start.

## Scope

Virtual Nano supplies modeled time, memory, peripheral registers and digital
I²S samples. Catalog checks observe tag presence and current-mount publication.
Catalog invalidation permits obsolete bytes to remain in the reservation.
The seeded guards detect changes at their checkpoints. These checks leave
physical SRAM aliasing, other hardware masters, cache visibility, clock
settling and jitter, physical SD timing, and analog output unmeasured.

## Reproduce

Build the linked player and run from the repository root.

```sh
./scripts/player.sh build
export NANO_RX="$(./scripts/player.sh path)"
shasum -a 256 "$NANO_RX"
cargo run --offline --locked --release -p opendac-xtask -- verify-memory "$NANO_RX" --profile player
cargo test --offline --locked --release -p opendac-sim \
  --lib --test nano_endurance --test dual_core --test audible -- --ignored --nocapture \
  linked_player_profile_counts_a_pcm_deadline_miss linked_core_b_ \
  linked_gapless_rate_change_restarts browse_full_catalog_during_playback \
  eject_during_flac_play_and_reinsert mixed_album_auto_advances_and_restarts \
  nano::session_tests linked_crash_cal_panic linked_mode2_stuck_dma_quarantines_and_mutes
./scripts/check.sh
```
