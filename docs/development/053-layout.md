# 0.5.3 mount index candidate bounds

> Historical v0.5.3 experiment. Its commands and symbol names apply to that tag only. v0.5.4 uses [one player memory layout](player-recipe.md#player-memory).

The standard player exports `__mount_index_start` and `__mount_index_end` for the unallocated 20 KiB SYSRAM0 candidate at `[0x0300b000, 0x03010000)`. The bounds are linker symbols only. This change adds no section, load segment, initialization, or runtime access.

The Core A Thread PSP occupies `[0x03008000, 0x0300a000)`. The crash record and emergency stack occupy `[0x0300a000, 0x0300b000)`, ending at the candidate's start. The codec arena and its USB overlay start at `0x03010000`, the candidate's exclusive end.

`verify-memory` reports the candidate and checks its exact bounds and separation from scratch, PSP, crash workspace, codec, USB and RX. It accepts historical ELFs with both candidate symbols absent and rejects a lone bound. These checks establish the linked layout. Physical ownership and aliasing still require hardware evidence. See the [mount cache memory spike](mount-cache-memory.md) for background.

```sh
CARGO_NET_OFFLINE=true ./scripts/player.sh build
cargo run --offline --locked -p opendac-xtask -- verify-memory "$(./scripts/player.sh path)"
PLAYER_MEMORY_TEST_ELF="$(./scripts/player.sh path)" \
  cargo test --offline --locked -p opendac-xtask --test memory
```
