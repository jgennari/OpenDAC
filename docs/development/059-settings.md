# Settings

Screen Timeout opens first and defaults to Always On. Its timed choices are 15, 30, and 60 seconds. Auto Power Off is the second setting. It defaults to 5 minutes and offers Off, 1, 3, 5, 10, and 15 minutes. The player also exposes Auto Advance and Volume Limit when the music library is enabled.

On Nano, each Settings card shows as many whole letters as fit in 94 pixels. Long titles start scrolling after 750 ms. The Auto Power Off editor omits the divider so the full heading fits alongside the selection dots and battery icon. The host tests check both layouts pixel by pixel.

Timeout and Auto Power Off show three choices at a time. The inverted row follows the wheel and the checkmark stays on the saved value. Click to save it or hold the wheel for Back to discard it. USB modes are available from USB on Home. Battery observations still feed the existing battery displays and device telemetry.

Firmware can read the committed delay from `Ui::auto_power_off_ms()`. A delay of zero means Off. Screen Timeout controls OLED blanking independently.

Run `cargo test -p opendac --lib ui::` for the Settings navigation, wheel edit behavior, and delay mapping checks. The linked [Virtual Nano endurance test](../../sim/tests/nano_endurance.rs) also exercises editing Auto Power Off during playback.
