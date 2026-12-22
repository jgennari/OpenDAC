# v0.5.1 media recovery

The Nano shows reading status while mounting or waiting for a directory or catalog window. Insert an SD card and click the wheel to mount it. Click again after a recoverable read error. Back leaves an empty folder or a folder that exceeds the eight-level nesting or 65,536 FAT directory-slot limit. Long names also use FAT directory slots.

Card removal retires playback and clears the queue. After a successful mount, the player reopens the selected source at its beginning. Select a track to restart playback. A track that fails to open or decode keeps its title on screen. Use the rocker to skip within the queue or hold the wheel to exit.

Sine Tone labels the wheel step (1 or 100 Hz) and rocker volume during playback. When USB File is connected, eject the volume on the host, then hold the wheel to leave File mode. The prompt stays visible independently of host eject state.

The host tests cover recovery prompts and commands, decode-error controls, and a remount with two reordered directory entries. The firmware target check covers the Cortex-M3 code paths. Physical SD removal, USB eject and analog output remain bench checks. See the [v0.5.1 interface plan](interface-v051.md).
