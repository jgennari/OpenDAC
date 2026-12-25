# Gapless playback verification

On December 25, 2026, the [Virtual Nano regressions](../../sim/README.md#gapless-firmware-regression) passed on `cc19b3b`. Two seven-track queues covered all six directions between FLAC, WAV and MP3 at 48 kHz output, including converted mono MP3. Each queue used one DMA start and reported zero underruns. Repeated WAV, 44.1 kHz MP3 and 88.2/96 kHz FLAC passed. Changing output from 48 to 44.1 kHz restarted DMA as expected.

On HW 1.0.0 both full slot readbacks matched the intended primary and preserved stock secondary. The player booted to Home with a clear crash record. Physical gapless playback and analog output remain unverified.

The subsequent USB restart gesture is outside this evidence. The owner confirmed a three-second battery restart on the earlier gapless build. USB shutdown left that build in stage 4 until a forced reset.
