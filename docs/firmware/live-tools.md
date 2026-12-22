# Live Signal Tools

On the IRQ Nano player, highlight a tool in **Tools** and press **Play** to start output and open its editor. You can also press Play from the tool's editor. The bottom right shows **Playing** or **Paused**.

| Tool | Turn the wheel | Click the wheel | Run time |
| --- | --- | --- | --- |
| Sine Tone | Tune from 20 Hz to 20 kHz | Switch between 1 Hz and 100 Hz steps | Until stopped |
| Note to Hz | Select a note from A0 to C8 | Copy the selected note's frequency to the sine tone setting | Until stopped |
| Waveform | Change shape or tune its frequency | Cycle through shape, 1 Hz steps, and 100 Hz steps | Until stopped |
| Noise | Select white, pink, or brown noise | | 2 seconds |
| Sweep | Select a linear or logarithmic sweep | | 10 seconds |
| Stereo Check | Select left, right, in phase, or inverted right | | Until stopped |
| Bench Test | | | 30 seconds |

Press **Play** to pause or resume. You can change settings while playing or paused. Press **Previous** or **Next** to change the shared music volume by one percentage point within **Settings → Volume Limit**. The OLED briefly shows the new percentage. Hold the wheel for **Back** to stop output and leave the edited settings in place.

The screen timeout applies during playback and pause. Playback continues when the screen blanks. Play wakes and pauses a running tool. Other waking inputs leave settings and transport unchanged. Bench Test keeps the screen awake while playing and shows the active stage, elapsed time, and progress. A finished test shows **Complete**. Press Play to start a new run.

See [Echo Nano controls](controls.md#echolab-behavior) for button timing. The host UI tests cover focused editing, pause, volume feedback, wake, and bench progress. Run them with `cargo test --offline --locked -p opendac --lib ui::tests`.
