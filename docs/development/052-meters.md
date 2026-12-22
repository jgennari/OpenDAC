# Stereo peak preview

Two segmented rows beside the artist show left above right. They measure digital peaks at the PCM ring output, ahead of codec volume and DMA. They can lead the audible signal and stay active at mute. They cannot establish headphone loudness or analog levels.

The renderer takes the absolute high 16 bits of every stereo frame leaving the ring. Every 125 ms on visible Now Playing it reads and resets both maxima. Each channel uses 12 segments derived from a 60-step scale, square-root scaling, immediate attack and up to four pixels of decay per update. The volume overlay, silence after decay and pause hide the meters. Live tools do not use the music meters.

Run `cargo test -p opendac-board --features audio-engine-output-irq --test native_pipeline peaks_` for sample ordering and signed extremes. Build with `./scripts/player.sh build`, then run `cargo test --release -p opendac-sim --test nano_endurance stereo_peaks -- --ignored`. The waveform gives a quarter-scale left peak and eighth-scale right peak. Expect six and five segments. Verify that the volume overlay temporarily replaces them and pause clears both until resume.

Direct DMA playback unpacks at most 32 frames between service opportunities. On a linked 48 kHz WAV restart a 128-frame unpack with peak calculation exhausted the FIFO after a codec transfer. The short Music → Tools → Music replay, 100-stop loop and full 44.1 kHz FLAC replay in the verified build check this path. High-rate IRQ playback retains the full decoder chunk.
