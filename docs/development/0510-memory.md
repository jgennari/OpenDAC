# Mount catalog memory reservation

The player reserves `[0x03024000, 0x03044000)` in SYSRAM0 for a 128 KiB mount catalog. The bounds are exported as `CATALOG_BASE` and `CATALOG_BYTES` and as linker symbols `__catalog_start` and `__catalog_end`. This is a bounds-only reservation: the linker creates no loaded or zero-initialized section there.

The interval starts 8 KiB after the rounded codec workspace page and ends 48 KiB below the RX image. The existing codec, USB, crash, stack and RX regions retain their addresses. The offline memory verifier requires the exact bounds, checks the gaps and disjointness, and includes the catalog in its report.

The linked simulator's reserved-word checks now cover the ranges on either side of the catalog through playback, USB handoffs, panic and modeled warm restart. The catalog itself is available to the mount implementation. The linked tests require a freshly built player ELF; host tests here check the verifier and compile the linked test cases. This reservation provides no physical hardware ownership evidence. The earlier `spike/catalog-129` probe documents the simulator scope and limits.

Targeted checks: `cargo test --offline --locked -p opendac-xtask --test memory`; `cargo test --offline --locked -p opendac-sim --lib nano::session_tests`; `cargo test --offline --locked -p opendac-sim --lib nano::crash_tests`.
