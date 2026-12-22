# Stereo peak preview

Two segmented rows beside the artist show left above right. They measure digital peaks at the PCM ring output, ahead of codec volume and DMA. They can lead the audible signal and stay active at mute. They cannot establish headphone loudness or analog levels.

The renderer takes the absolute high 16 bits of every stereo frame leaving the ring. Every 125 ms on visible Now Playing it reads and resets both maxima. Each channel uses 12 segments derived from a 60-step scale, square-root scaling, immediate attack and up to four pixels of decay per update. The volume overlay, silence after decay and pause hide the meters. Live tools do not use the music meters.

Run `cargo test -p opendac-board --features audio-engine-output-irq --test native_pipeline peaks_` for sample ordering and signed extremes. Build with `./scripts/player.sh build`, then run `cargo test --release -p opendac-sim --test nano_endurance stereo_peaks -- --ignored`. The waveform gives a quarter-scale left peak and eighth-scale right peak. Expect six and five segments. Verify that the volume overlay temporarily replaces them and pause clears both until resume.

Direct DMA playback unpacks at most 64 frames between service opportunities. At 32 frames the revised player ran out of queued audio during sustained 44.1 kHz FLAC playback. On a linked 48 kHz WAV restart a 128-frame unpack with peak calculation exhausted the FIFO after a codec transfer. The short Music → Tools → Music replay, 100-stop loop and full 44.1 kHz FLAC replay in the verified build check this path. High-rate IRQ playback retains the full decoder chunk.

The linked 96 kHz FLAC restart test exposed a starvation fault during a volume ramp. When the interrupt handler owns DMA rearming, the player now accepts a second ready block from the decoder after successfully buffering the first. The direct path keeps the original single poll. Run `cargo test --release -p opendac-sim --test dual_core linked_irq_full_volume_restart_matches_ffmpeg -- --ignored` against the current player to compare all 98,305 frames with FFmpeg.

For the direct-folder build, accumulate the two peak values locally and write them back once per chunk. The full-volume 96 kHz restart replay caught an underrun with per-frame writes. Keep the split-pop peak test and exact restart replay together when changing this loop.

The Virtual Nano must invalidate a candidate sleeping loop when Core A writes a word CAL has already sampled, even before sleep starts. The 88.2 kHz FLAC replay exposed a lost wakeup during this interval. Run `cargo test -p opendac-sim --lib spin_` and the linked audible rate tests to check both timing cases.
