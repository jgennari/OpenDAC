# v0.5.2 cards and notices

Home, Library, Tools, USB and Settings share the compact heading, selection dots and open chevron from the [Nano interface study](052-review.md). Cards reflect the available destinations and the current tool or setting value. The desktop Tools cards also show the pitch on Notes and Waveform, where the rocker can adjust it before opening the editor.

Settings use a notice for the pending value and show the click-to-save and hold-to-cancel gestures. Sine Tone keeps the pitch and step visible while the playback symbol distinguishes idle, playing and paused. Its footer names the wheel and rocker roles and shows the temporary volume reading. The remaining signal editors continue to expose their settings and playback controls.

Library cards can show transport and progress. When supplied, the first label on a Library card is the queued track title. Recovery notices use the actual mount state and point to insertion, retry or Back as appropriate. Connected USB File mode shows host eject followed by the local hold gesture.

Compare frame checks with `cargo test -p opendac --lib ui::tests`. The expected digests cover the packed 128 × 32 study layout, including live sine at both tuning steps, USB File, missing media and setting edits. These are host framebuffer checks.
