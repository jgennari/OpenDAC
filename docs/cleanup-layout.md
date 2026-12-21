# Nano player layout and profiles

The `echolab::nano_layout` module defines the two current player layouts.
The board build passes its selected layout to the linker, and the firmware
derives the startup proof address from the final RX page. The offline verifier
checks the actual load segment, symbols, sections and proof bytes. The browser
gets the public RX capacity from its generated WASM bindings.

- `virtual` fits the 152 KiB Virtual Nano release window below the recorded
  stock M0 boundary. The public player package accepts this layout.
- `hardware` uses a 192 KiB standalone RX window with 64 KiB reserved at the
  top of SYSRAM1. The private hardware packaging path uses this profile and
  still requires the pinned stock reference. See [bench deployment](deploy.md).

Build the virtual variant with `./scripts/player.sh virtual build` or the
hardware variant with `./scripts/player.sh hardware build --elf-only`. For offline verification, pass `--profile virtual` or `--profile hardware` to
`cargo run --offline --locked -p echolab-xtask -- verify-memory ELF` and
`nano verify SLOT ELF`. New candidates written by `nano pack` use the
permanent `EchoLab virtual` or `EchoLab hardware` slot label.

Saved slots and ELFs remain readable. The two current profiles recognize the
immediately preceding slot labels when the sizes match. Use the saved profile
name explicitly for a retired image, including diagnostic slots and the
earlier hardware capacity. Those names and their original capacities live in
`src/nano_layout/compatibility.rs`. Recovery inputs still use the stock slot
format described in [recovery](recovery.md).

Both Thumb variants passed linked memory qualification and slot round trips.
The saved hardware candidate verified against its original ELF, and the
virtual profile rejected that pair. The Virtual Nano linked-player test
checked the simulated display and I²S output. A WASM target check covered
the browser binding. These are offline digital checks.
