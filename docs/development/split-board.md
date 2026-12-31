# Split decoder board builds

The player recipe always builds a paired CAL module and Core A player
from the `opendac-board` package. Use the [player recipe's](player-recipe.md) Thumb target and
compiler settings for both links.

1. Build with `audio-engine-output-irq,cal-worker`. The CAL ELF has one RX
   load segment at `CAL_RX_BASE` and no mutable statics. Extract the segment
   bytes and read the Thumb entry values for `worker_entry`,
   `opendac_decode_core_reset`, `opendac_decode_core_fault` and
   `opendac_decode_core_fault_park`.
2. Build with `audio-engine-output-irq,split-player`. Supply six linker
   definitions with `--defsym` for `__cal_module_bytes`, `__cal_checksum`,
   `__cal_worker_offset`, `__cal_reset_offset`, `__cal_fault_offset` and
   `__cal_park_offset`. The offsets are relative to `CAL_RX_BASE` and
   include the Thumb bit. Compute the checksum by starting at `0x811c9dc5`
   and XORing each little-endian 32-bit word, then multiplying by
   `0x01000193` modulo 2³² after each word.
3. Compare the absolute `__cal_abi_version` (1), `__cal_context_size`,
   `__cal_context_align`, `__cal_codec_size` and `__cal_codec_align` symbols
   across the two ELFs. The packager can attach the module as a nonalloc
   `.cal_module` section via a separate linker script after `player.ld`.

The handoff must place the module at `__cal_module_load` (`0x03024000`).
Core A's Reset copies it to `__cal_rx_source` (`0x03044000`) before the
catalog reuses the load area. Playback stages it at `__cal_rx_base`
(`0x01028000`). The player exports the source aliases and bounds for this
copy. Before each CAL reset release, including when the execution copy is
retained, Core A checks the full execution copy and refuses to start CAL on
a mismatch. The checksum detects accidental corruption. CAL panics write
the fault latch and park.

For arena-owning builds, the retained module must end at or before
`0x0304e000`, a 40 KiB cap. The following 8 KiB belong to foreground state
after handoff. [Player memory](player-recipe.md#player-memory)

See the [split decoder experiments](cap-core.md) for simulator replay and
handoff context. Verify the paired ELF layout and replay with a module preload.

## Integrated measurements

On macOS arm64 at `e1cff1a`, Rust 1.96.0 and the pinned MP3 tools produced
the following layout. The [unified baseline](opt-player.md) still produced
the same 224 KiB RX digest. Both builds preserve the proof page, 4,096-byte
minimum reserve and 32 KiB Loader margin.

| Measurement | Unified | Split |
| --- | ---: | ---: |
| Low RX span on Core A | 217,140 B | 180,532 B |
| Available above the reserve | 4,044 B | 40,652 B |
| Bytes staged for Core B | 225,280 B | 39,224 B |
| Retained region used after handoff | 0 B | 39,224 of 49,152 B |

The split build uses the same compact memory routines as the player.
This saves 2,312 bytes over linking compiler builtins into the standalone
worker. Both saved copies of the same Loader implementation delivered
the 229,376-byte player and 77 additional sectors to their expected
addresses. The last sector includes 200 zero bytes. The Thumb Reset
pointer was `0x0305044d`.

The simulated player reclaimed the catalog after Reset, played 44.1 kHz
MP3 and 48 kHz FLAC against reference samples and restarted both formats.
Missing and damaged modules retired silently. An injected CAL panic
preserved Core A's crash record. All 30 linked dual-core tests passed.

| Payload | SHA-256 |
| --- | --- |
| Core A RX | `44766601537d7100639e0bf4051c4bb8c184fa188118d52d73f5518744ee4259` |
| Core B RX | `3e1a9342d4d108fd14e62c92f94a85b275a66436bb68ecaeab225642d5e608ae` |

The sustained split FLAC replay matched all 10,243,548 source frames.
The host suite and integrated unified distribution verification passed,
including both browser launches and the private checks. All 23 artifact
sizes and hashes matched the clean manifest. An earlier isolated board
worktree saw a browser timing failure that passed on standalone retry.
These checks did not install the split player or measure analog output.
