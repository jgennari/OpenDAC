# CAL panic isolation

Both player profiles run the CAL worker (Core B) from a copy of the linked RX image in HIGHRAM1. The shared panic entry reads the GRF CPU ID before reading or switching stack pointers. On CAL, a PC-relative branch reaches the relocated CAL fault vector. The vector uses no stack. It writes a one-word latch in the reserved vector slot at CAL alias `0x0000001c` (Core A address `0x0100001c`), completes the store with a DSB, and parks with interrupts masked. Each staged boot image clears the latch while CAL is held in reset.

Core A checks the latch during CAL startup and playback, after checking the existing reset, clock gate and hardware fault status. During playback the NTV1 report records worker error `10` in word 4 and software fault detail `0x30000001` in word 13, with zero-based word indices. Core A uses its existing mute, audio shutdown and CAL retirement sequence. The retained crash report remains reserved for [Core A exceptions and panics](crash.md).

## Reproduce offline

Use the regular player and simulator build dependencies, Node.js, and the Rust `llvm-tools` component. Install it for the active toolchain with `rustup component add llvm-tools`, or set `LLVM_OBJDUMP` to a compatible executable. Keep the hardware ELF local.

```sh
./scripts/player.sh virtual build
./scripts/player.sh hardware build --elf-only
virtual_elf=$(./scripts/player.sh virtual path)
hardware_elf=$(./scripts/player.sh hardware path)

node scripts/audit-player-panics.mjs "$virtual_elf" "$hardware_elf"
for elf in "$virtual_elf" "$hardware_elf"; do
    NANO_RX="$elf" cargo test --offline --locked --release -p opendac-sim \
        --lib linked_crash -- --ignored
done
```

[CI](../../.github/workflows/check.yml) runs the linked crash replays for both profiles. [Local distribution verification](../../scripts/build-dist.sh) runs both replays and requires both ELFs to pass the linked panic audit.

## Evidence and limits

| Profile | RX image | Free before proof page | Linked crash replays |
| --- | ---: | ---: | --- |
| Virtual Nano | 155,648 B | 3,008 B | 3 passed |
| Private hardware player | 196,608 B | 36,936 B | 3 passed |

The [replay](../../sim/src/nano/crash_tests.rs) enters the relocated Rust panic function during active 96 kHz FLAC playback. It single-steps CAL on a guarded bus so the simulator cannot synthesize a fault at the vector entry. It checks every CAL memory access, confirms that the stack pointer stays in the CAL range, and reaches the relocated park with the software latch set and hardware fault status clear. At that point I²S TX, DMA channel 5 and codec output are still active, and the seeded Core A record marker is intact. After Core A resumes, the replay checks the NTV1 worker fault and detail, CAL reset, I²S TX and DMA stops, codec mute, and record preservation. The two existing linked replays cover Core A HardFault capture and Core A panic mute. Both ELFs passed memory verification and the [linked panic audit](../../scripts/audit-player-panics.mjs), which checks dispatch order, the CAL park, and direct recursive panic edges from the Core A entry.

This tests panic after CAL launch and before Core A shutdown in the simulator. Notification relies on the GRF CPU ID and coherent HIGHRAM0 paths admitted for playback. A failed instruction fetch, failed exception stacking or a fault before the latch store can leave only the existing hardware status or timeout handling. Physical CAL fault signaling and SRAM visibility, hardware I²S and DMA behavior during fault retirement, and analog mute were unmeasured.
