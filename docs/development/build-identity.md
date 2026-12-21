# OpenDAC build identity

Use the `opendac`, `opendac-board`, `opendac-sim` and `opendac-xtask`
Cargo packages. The desktop executable is `opendac-sim` and the web build
generates `target/web/pkg/opendac_sim.js` and `opendac_sim_bg.wasm`.

```sh
cargo run --offline --locked -p opendac-sim -- --help
./scripts/web.sh
./scripts/player.sh virtual build
```

Set `OPENDAC_REFRESH_SIM=0` to skip rebuilding the desktop simulator after a
successful Virtual Nano check. Set `OPENDAC_FIRMWARE_DIR` to override the
retained firmware directory. The player recipe sets `OPENDAC_VIRTUAL_NANO_IRQ`
for the virtual linker layout. Linked simulator tests still accept `NANO_RX`
for an explicit firmware input. See the [player recipes](../development/player-recipe.md).

New slots use the `OpenDAC virtual` and `OpenDAC hardware` labels. The slot
tools accept the corresponding saved EchoLab labels and the earlier profile
labels. Virtual Nano accepts the virtual and supported diagnostic slots. Keep
the hardware ELF and slot private. The linker writes `PLAYER_PROFILE`,
`PLAYER_RX_KIB` and `PLAYER_PROBE_PAGE` for the IRQ player. The packaging
and memory checks also read saved ELFs with the original `LIVE_*` symbols.
USB discovery still recognizes the earlier EchoLab Live product, and the
Loader command retains its existing wire payload. For `bench-power` CSV
inputs, use `opendac` in the firmware column. Saved records using `echolab`
are still accepted.

```sh
./scripts/check-cleanup.sh
sh scripts/tests/check-cleanup.sh
cargo test --offline --locked -p opendac-xtask --test nano --test memory --test packaging
cargo test --offline --locked -p opendac-sim --lib nano::image
```

Set `PLAYER_MEMORY_TEST_ELF` and `PLAYER_MEMORY_TEST_PROFILE` to exercise the
memory and slot tests with a specific saved ELF. These checks cover host tools
and simulated input. They do not measure analog output.

## Upgrade generated outputs in place

Run `./scripts/mac-app.sh` on macOS or `./scripts/web.sh` to rebuild over an
existing target directory. The Mac script stages the app and checks its ad-hoc
signature and executable before publishing it. The web script checks that
wasm-bindgen produced both modules and stages the web entry files before
publishing them. Successful builds replace the full generated app bundle and
`target/web/pkg`, clearing obsolete files from earlier builds while keeping
neighboring assets such as `target/web/firmware`. The scripts keep the previous
outputs if staging fails and restore them if a publication move fails.

Run `sh scripts/tests/staged-builds.sh` to exercise dirty upgrades and rollback
with stand-ins for Cargo, codesign and wasm-bindgen. A native Mac build checks
the actual signature, and `./scripts/web-smoke.sh` checks the built web player
in a browser.
