# v0.5.1 hold preview and wake routing

The Echo Nano’s existing GPIO2.5 press and GPIO2.14/15 wheel phases feed the same decoder in the player and the virtual Nano. GPIO2.1 still supplies Play and the ADC ladder supplies the rocker. The existing startup release filter and hardware power hold remain in force. [Wiring and board evidence](../firmware/controls.md)

After both edges pass the 10 ms debounce, gesture time is measured from the first sample of each confirmed edge. At 220 ms the OLED replaces its top line with Back, Stop, Cancel or Exit and the first segment of a four-step strip. Further segments appear at 302.5, 385 and 467.5 ms. Releasing before 550 ms selects, including while the strip is visible. At 550 ms a hold commits once. A completed detent during the press clears the preview and consumes the wheel action. The decoder supplies the preview deadlines to the idle planner. During native playback, the player transfers just the header page for each preview step and services audio between OLED bytes and inside the bus writer.

The OLED blanks after the selected 15, 30 or 60 second timeout. Always On and the running Bench Test exception are available. The player keeps servicing audio and storage while the OLED is blank. Play wakes and pauses running local audio, preserving the displayed view and Library cursor. Play with paused or silent output only wakes. A waking wheel press consumes the rest of that gesture. A turn or rocker press on its own wakes without moving the cursor.

In the desktop and browser emulators, holding the wheel or Return supplies a guest GPIO press and release. Esc and Backspace still provide a one-tap Back shortcut. A lost pointer or keyboard capture releases the guest wheel. Desktop Device mode continues to send its existing USB Select and Back commands.

Run the focused checks from the repository root.

```sh
cargo test --locked -p opendac --lib ui::
cargo test --locked -p opendac-board --lib
cargo test --locked -p opendac-board --test wheel_power --test navigation
cargo test --locked -p opendac-sim --bin opendac-sim input
cargo check --locked -p opendac-sim --target wasm32-unknown-unknown
./scripts/player.sh build
cargo test --locked --release -p opendac-sim --test dual_core -- --ignored
```
