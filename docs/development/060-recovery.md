# v0.6.0 linked PCM deadline recovery

The [linked regression](../../sim/tests/dual_core.rs) starts 96 kHz FLAC
playback and holds Core A foreground for 60 ms of simulated time. The
[deadline regression](060-deadline.md) describes the fault injection and
PRF1 reporting.

- The hold produces a modeled TX FIFO underrun and one PRF1 deadline
  miss. Playback reaches NTV1 phase 5 (failed) with output fault 24, one
  underflow, IRQ detail 10 (`Starved`), partial source credit and zero
  cleanup fault.
- The codec writes emergency mute within 80 ms of the start of the
  hold. The simulator admits zero further host frames after that write,
  and all remaining I²S words are zero during the guarded shutdown.
- The terminal probe shows TX off, DMA disabled, IRQ delivery closed,
  empty I²S and DMA FIFOs, idle SD and CAL, restored clock routing,
  codec asleep and headphone rail off. Stack guards remain intact.
- The [failed screen deliberately ignores Play](../../src/ui/music.rs). A logical Back through
  USB Control restores the selected library row. The idle window around
  that dismissal produces zero wire words, host frames, DMA arms and
  DMA starts. NTV1 and the retired PRF1 counters survive Back.
- Play from the restored row starts one new DMA transport on the same
  boot. The complete I²S source matches the fixture from frame zero,
  followed by silence, with clean EOF and full retirement. The new
  native session reports zero PRF1 deadline misses during playback and
  after EOF.

The stuck-DMA control reaches phase 6 (quarantine), mutes and refuses
restart while ownership remains unverified. These tests use the unchanged
player ELF and cover simulator behavior. Physical output and timing margin
remain unmeasured.

Run from the recovery worktree with the supplied release ELF (SHA-256
`217904d214974e256f6055117710a1463893c1f771b5370da02d6451a3e9bd05`).

```sh
cd /Users/joey/Source/EchoLab-060-recovery
export NANO_RX=/Users/joey/Source/EchoLab/target/player/thumbv7m-none-eabi/release/player
cargo test --offline --locked --release -p opendac-sim --test dual_core linked_player_profile -- --ignored
cargo test --offline --locked --release -p opendac-sim --test dual_core linked_irq_full_volume_restart_matches_ffmpeg -- --ignored
cargo test --offline --locked --release -p opendac-sim --test audible linked_mode2_stuck_dma_quarantines_and_mutes -- --ignored
./scripts/check.sh
```
