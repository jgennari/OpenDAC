# v0.5.1 listening

Now Playing receives the active queue title and secondary label in slots 0 and 1 of the shared music renderer. Catalog tracks use the performer, falling back to the album artist or the source folder alias when tags are absent. Folder queues retain their FAT folder alias, which stays with the queue while browsing elsewhere. A catalog window eviction keeps up to 15 UTF-8 bytes of both labels per pinned slot.

The fixed transport symbol indicates playing or paused. The bottom line shows elapsed time, the loaded format and total time, with `--:--` for unknown timing. For unusually long tracks the format can use just the codec name to fit between the clocks. Now Playing updates its progress when the displayed seconds or bar pixels change.

Turn the wheel on Now Playing for an absolute 0–100% scale with a mark at the configured cap. The secondary line shows a percentage, MAX at the cap or MUTE at zero. The artist or folder label returns 1.2 seconds after the last turn. The Settings limit clamps the current gain as soon as the new limit is saved.

Host regressions cover queue labels across catalog eviction, clock and progress redraws, the fixed transport symbol, volume cap and mute feedback, and expiry. The linked Nano simulator has corresponding frame expectations in [nano_endurance.rs](../../sim/tests/nano_endurance.rs).
