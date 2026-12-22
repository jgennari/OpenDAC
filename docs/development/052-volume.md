# v0.5.2 Now Playing volume wheel

On Now Playing, the first wheel detent changes volume by one percentage point.
Each following detent in the same direction within 100 ms increases the step
by one point, up to four points per detent. A gap of 100 ms or more, a change of
direction, or an intervening player action returns the next step to one point.
An input that reports several detents at once applies its original count and
ends the streak, since the UI has no timestamps for the individual detents.

Volume stays between zero and the configured Volume Limit while playing or
paused. The Now Playing rocker still changes tracks, the live tool rocker
still adjusts volume by one point, and Library navigation uses the original
wheel counts. The existing volume feedback duration is unchanged.

Run the focused host UI tests from the repository root.

```sh
cargo test --locked -p opendac --lib ui::
```
