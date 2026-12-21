# Offline OLED updates

[DisplayPower](../../board/src/display_power.rs) consumes [Power::display](power.md) and the shared 128×32 framebuffer after input and rendering. The default UI timeout is off, and a zero power dim timeout keeps the display bright during normal use. Explicit shutdown can still request blanking.

Create the planner after successful configuration at the selected bright level. Supply that level and an optional dim level from the existing OLED brightness enum. Contrast values and the page mapping depend on the caller's explicit profile. Use the same rendered pixels and rotation that would go to [StockProfile::flush](oled.md#driver-contract).

- Bright and dim update contrast when needed. Only changed pixels trigger a full four-page flush, compared against the last confirmed framebuffer by exact equality.
- Blank disables the display once and skips framebuffer transfers while blanked. Wake applies the requested contrast and flushes the latest rendered pixels while disabled, then enables the display. The wake refresh is unconditional after standby because the planner discards its previous pixel and contrast confirmations.
- Use `next_action` to inspect the next operation. `update` runs the sequence through a synchronous callback and stops on the first failure. Resume with the latest intent and frame. A partially written frame is unconfirmed, so the next flush starts at the first page. A failed enable retries directly for the same prepared content. If the wake content changes, confirm display-off before preparing it again. A successful blank update can acknowledge `Step::BlankDisplay` once power reaches that step.

## Evidence and limits

[OLED driver evidence](oled.md#driver-contract) records the two stock contrast tables and four-page writer. [Stock standby and wake](../hardware/panel-startup.md#why-wake-differs) involve panel commands, GPIO2.4 and an internal LCD clock gate. The nonzero wake branch repeats the configuration stream. The planner models logical display enable separately from configuration so it can preload pixels before showing them. That ordering is an offline policy choice.

The callback models a configured panel and must be able to retry logical operations after partial writes. Any reset or lost configuration requires independent recovery before constructing a new planner. GPIO ownership, rail and reset wiring, charge-pump behavior, timing and physical wake remain unverified. No measured current or battery-life data are available.

```sh
cargo test --offline --locked -p echolab-board --lib display_power::
cargo check --offline --locked -p echolab-board --lib --target thumbv7m-none-eabi
cargo clippy --offline --locked -p echolab-board --lib
```
