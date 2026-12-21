# OpenDAC changelog

## Unreleased

- GitHub Releases now include the changes listed here for the tagged version.

## v0.3.1

### Desktop emulator

- The former Live Device controls are now under **Target → Connected Device**. Use them to mirror the Nano display and send wheel and button input over USB.

### Developer tools

- Build the Virtual Nano and hardware players with a shared Rust build tool. Use `./scripts/player.sh virtual build` or `./scripts/player.sh hardware build --elf-only`. Player names no longer encode memory limits.
- Verify player archives, replay saved Loaders and check hardware playback recordings in Rust. These checks no longer require Python or Unicorn.
- Find build, verification and recovery instructions in the reorganized documentation.
