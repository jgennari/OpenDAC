# Compact battery badge

Home, Library, Tools, Settings, USB, their detail screens and Now Playing use the same 16 × 7 badge at (110, 0). Its body spans x110–124 and its terminal occupies x125 on rows 2–4. The Home divider and pager, library heading and counter, and Now Playing title and marquee use the discharge layout for every supply state.

On battery, an outline encloses zero to four 2 × 3 bars at x112, 115, 118 and 121 on rows 2–4. A zero reading leaves the outline empty even during a low warning. A missing discharge reading shows a question mark inside the badge. Every USB supply state, including USB power, charging and full, shows a solid badge with an inset black bolt. The bolt stays static as capacity readings update or expire; supply and capacity telemetry remain available to the rest of the system.

The [framebuffer parity tests](../../src/ui/display/parity.rs) compare complete frames against 128 × 32 monochrome fixtures. They check the badge pixels on menu cards and editors with both normal and playback rendering. They also check the library header and Now Playing marquee through a transition to charging, using the exact charging pixels from the Home fixture.

```sh
cargo test --offline --locked -p opendac ui::display::parity
```
