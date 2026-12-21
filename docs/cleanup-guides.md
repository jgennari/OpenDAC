# Developer guides for v0.3.1

Start at the [documentation index](README.md). The [build map](build-map.md) covers the `virtual` and `hardware` profiles and their outputs. For a private hardware ELF, candidate or replay receipt, follow the [hardware build](firmware/hardware-player-build.md) and [bench verification](deploy.md) guides. The [emulator README](../sim/README.md#connected-device) covers Connected Device and the desktop USB commands.

The public 152 KiB player is for Virtual Nano. Keep the 192 KiB hardware files and recovery inputs private. Rust Loader and playback replays provide offline evidence. The [history archive](history/) preserves the recorded device behavior and analog measurements under their original names.

Run `git diff --check` and `node scripts/check-doc-links.mjs` after staging documentation. Validate the whole tree after integrating the runtime branches and updating references to the renamed hardware guide. The guide changes require no artifact rebuild.
