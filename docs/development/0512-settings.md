# Persistent Nano settings

Choose [Startup Volume](0512-ui.md) in Settings. Click to commit an edit or hold to cancel. The first boot uses Safe and 15%. A normal save creates a hidden [OPENDAC.CFG](0512-fat.md) on the recognized internal FAT32 volume. No SD card or migration is required. A missing, invalid or unreadable record leaves the startup defaults in place. To reset, remove only that file through USB File on a backed-up volume, eject both drives, then reboot without making further edits. A damaged or foreign file can prevent future saves until removed.

The player waits two seconds after it observes an edit while idle. It defers writes during playback and USB DAC or File sessions. Normal shutdown, Loader entry and USB mode changes attempt a flush after audio and local storage have retired. Changes can be lost on abrupt power removal, a full or unsupported volume, or an I/O fault. Failed idle saves retry after a minute. There is no on-screen save confirmation. The standard desktop and web emulators start without internal media.

## Local verification

From the repository root run

```sh
./scripts/player.sh build
cargo test --release -p opendac-sim --test nano_endurance emmc_settings_survive_cold_boot -- --ignored --nocapture
```

The [linked test](../../sim/tests/nano_endurance.rs) moves only the [virtual eMMC](0512-sim.md) between fresh Nano instances. It sets Fixed to 18%, waits for the idle save, boots again, changes to Last Used, plays a WAV, raises the volume and requests shutdown. It then boots, selects Safe, plays and shuts down again. The simulated codec's linked volume register reached 18%, 19% and 15% on successive boots. Stack range checks ran throughout. These results cover digital simulation only. Physical storage timing, interrupted writes, battery cutoff and analog levels still require separate bench checks.
