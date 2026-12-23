# v0.5.4 wheel controls and animation

On Now Playing, a negative wheel detent raises volume and a positive detent lowers it, including while paused. Same-direction detents less than 100 ms apart still ramp from one to four percentage points per detent. A direction change or a pause of 100 ms resets the ramp. Batched detents still apply their count directly. Menu scrolling retains its direction.

The wheel hold preview fills its first bar at 220 ms, then adds one bar every 33 ms. The tenth bar fills at 517 ms, giving the completed indicator 33 ms before the hold action at 550 ms. A release before 550 ms still clicks. See the [hold and wake behavior](051-input.md).

The SD wait pulse starts at 250 ms and steps every 100 ms. At 1.5 seconds the pulse moves to the divider beside `READING SD` at its current phase. The next step is due at 1.55 seconds. The retained body stays visible until the operation completes, fails or is cancelled. Hold feedback takes priority, and synchronous storage work can delay updates until the next service opportunity. See [waiting for storage](music.md#waiting-for-storage).

Run from the repository root.

```sh
cargo test --locked -p opendac --lib ui::
cargo test --locked -p opendac-board --lib controls::
cargo test --locked -p opendac-board --test wheel_power --test navigation
./scripts/player.sh build
```
