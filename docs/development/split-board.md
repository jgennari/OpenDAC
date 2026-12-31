# Split decoder board builds

The default `audio-engine-output-irq` player remains unified. The same
`opendac-board` package and `player` binary can also build a paired CAL module
and Core A player. Use the [player recipe's](player-recipe.md) Thumb target and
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

See the [split decoder experiments](cap-core.md) for simulator replay and
handoff context. Verify the paired ELF layout and replay with a module preload.
