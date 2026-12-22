# v0.5.2 cards and notices

Home, Library, Tools, USB and Settings share the compact heading, selection dots and open chevron from the [Nano interface study](052-review.md). Cards reflect the available destinations and the current tool or setting value. The desktop Tools cards also show the pitch on Notes and Waveform, where the rocker can adjust it before opening the editor.

Settings use a notice for the pending value and show the click-to-save and hold-to-cancel gestures. Sine Tone keeps the pitch and step visible while the playback symbol distinguishes idle, playing and paused. Its footer names the wheel and rocker roles and shows the temporary volume reading. The remaining signal editors continue to expose their settings and playback controls.

Nano Library cards cycle through Folders, Artists and Albums. The desktop Library keeps its Files card. The linked Nano replays check catalog browsing during playback, duplicate-title hints under Albums, and paging through Folders and Albums.

Library cards can show transport and progress. When supplied, the queued track title follows the transport state in the Library card caption. Recovery notices use the actual mount state and point to insertion, retry or Back as appropriate. Connected USB File mode shows host eject followed by the local hold gesture.

Overflowing Nano navigation titles keep the doubled card font. Captions keep
the small font and can scroll the full queued title on the Library root.
The label starts compact, shows its full start after 750 ms, then moves left
by one pixel every 32 ms. It holds the aligned end for 24 ticks before
returning to the compact label. Changing selection restarts the delay.
A wheel hold freezes the label, and the marquee requests a redraw only when
the visible offset changes.

Compare frame checks with `cargo test -p opendac --lib ui::tests`. The expected digests cover the packed 128 × 32 study layout, including live sine at both tuning steps, USB File, missing media and setting edits. These are host framebuffer checks.
