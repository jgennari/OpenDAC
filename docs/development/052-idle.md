# Music idle return

While music is playing, five seconds without input returns Home, the library menu, or a folder or track listing to Now Playing. The return keeps the current playback queue, progress, and library cursor. It issues no playback or storage command. Clicking Now Playing reopens the previous library screen.

Hold the wheel at the library root to reach Home during playback. From Now Playing, click to browse, then hold Back through the folder levels and library root. At Home, hold the wheel to return directly to Now Playing. Selecting Player reopens the library. Holding the wheel on Now Playing still stops playback and returns to the queue's listing.

Interaction starts a fresh five-second interval. Holding the wheel defers the return until five seconds after release, unless the gesture has already changed the screen. The return applies only to active music while the display is awake in the Player or on Home. Paused music, display sleep, tools, settings, and USB audio or file mode take precedence. The screen timeout remains independent.

Run the host checks from the repository root.

```sh
cargo test --locked -p opendac --lib ui::
cargo test --locked -p opendac-board --test library_player
```
