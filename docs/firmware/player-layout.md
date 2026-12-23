# Nano player layout and profile

The `opendac::nano_layout` module defines the unified player layout.
The board build passes its layout to the linker, and the firmware
derives the startup proof address from the final RX page. The offline verifier
checks the actual load segment, symbols, sections and proof bytes. The browser
gets the RX capacity from its generated WASM bindings.

- The unified player uses a 224 KiB (229,376 B) standalone RX window at `[0x03050000, 0x03088000)` with 32 KiB reserved at the
  top of SYSRAM1. The final 4 KiB proof page is at `0x03087000`. Both the emulator and Echo Nano HW 1.0.0 run this exact binary.
  The flashable `.candidate` slot image and replay receipt remain private. See [bench deployment](../deploy.md).

Build the player with `./scripts/player.sh build`. For offline verification, run
`cargo run --offline --locked -p opendac-xtask -- verify-memory ELF` and
`nano verify SLOT ELF`. New candidates written by `nano pack` use the
permanent `OpenDAC player` slot label.

The player requires its canonical slot label and exact size. Use the corresponding historical checkout for older player artifacts. Recovery inputs still use the stock slot
format described in [recovery](../recovery.md).

The Thumb player passed linked memory qualification and slot round trips.
The candidate verified against its original ELF. The linked-player test
checked the simulated display and I²S output. A WASM target check covered
the browser binding. These are offline digital checks.
