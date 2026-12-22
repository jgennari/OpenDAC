# Stereo peak preview

The two strips above the timeline on Now Playing show the left and right channels in that order. They measure digital peaks at the PCM ring output, ahead of codec volume and DMA. They can lead the audible signal and stay active at mute. They cannot establish headphone loudness or analog levels.

The renderer takes the absolute high 16 bits of every stereo frame leaving the ring. Every 125 ms on visible Now Playing it reads and resets both maxima. Each half uses 60 pixels, square-root scaling, immediate attack and up to four pixels of decay per update. Pausing hides both strips. Live tools do not use the music meters.

Run `cargo test -p opendac-board --features audio-engine-output-irq --test native_pipeline peaks_` for sample ordering and signed extremes. Build with `./scripts/player.sh build`, then run `cargo test --release -p opendac-sim --test nano_endurance stereo_peaks -- --ignored`. The waveform gives a quarter-scale left peak and eighth-scale right peak. Expect 30 and 21 pixels across a volume change, silence on pause and both levels on resume.
