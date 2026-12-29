# v0.6.0 linked SD removal during FLAC playback

The [Nano endurance tests](../../sim/tests/nano_endurance.rs) cover SD
ejection during WAV and FLAC playback. The FLAC case starts the first track
of a mixed album and waits for audible 48 kHz I²S, active DMA and Core B, and
nonzero source frame credit before halfway. The simulator ejects the card while
that session is active.

The linked ELF showed **NO CARD** on the 11th simulation step (1M
instructions per step). The wire carried 768 signal frames between ejection
and that screen, below the 2,000-frame test limit. All subsequent capture
while the card was absent was silent. USB Control NTV1 moved from playing
(phase 2, 480 of 23,040 source frames) to removed (phase 5, code `0xf1`,
1,440 of 23,040 frames). Underruns and cleanup faults were both zero.
The board probe independently checked stopped I²S TX, disabled DMA channels,
an empty FIFO, idle SD, reset and gated Core B, intact stack floors, and
powered-down codec and headphone rail.

The same Nano instance mounted a replacement card with one different FLAC
in a new folder. The new catalog appeared on the OLED. From insertion
through track selection, the wire stayed silent, no new I²S DMA start was
observed, and NTV1 retained the removal report. A new Play request started
the replacement source and NTV1 advanced from 1,440 to 3,360 of 12,289
frames while I²S carried audio. At EOF, NTV1 reported phase 4, full frame
credit, and zero playback faults, underruns and cleanup faults. The
replacement browser row and idle peripheral state persisted without
another DMA start or any signal from the original album queue.

Run from the storage worktree using the existing player ELF.

```sh
cd /Users/joey/Source/EchoLab-060-storage
export NANO_RX=/Users/joey/Source/EchoLab/target/player/thumbv7m-none-eabi/release/player
shasum -a 256 "$NANO_RX"
cargo test --offline --locked --release -p opendac-sim --test nano_endurance \
  eject_during -- --ignored --nocapture
cargo test --offline --locked --release -p opendac-sim --test nano_endurance \
  mixed_album_auto_advances_and_restarts -- --ignored --exact --nocapture
```

Both ejection tests and the mixed-album playback and restart test passed
with ELF SHA-256
`217904d214974e256f6055117710a1463893c1f771b5370da02d6451a3e9bd05`.
The existing WAV case showed **NO CARD** on step 11 with 887 signal frames
after ejection and restarted on step 13 after a new Play request. These
results cover modeled digital output and peripheral state. Physical SD
removal and analog output remain unmeasured.
