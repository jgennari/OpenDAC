# Signal Tools overlays

Simulation-only Cortex-M3 modules wrapping the existing `opendac::signal::Live`
renderer. The sustained module admits sine, square, triangle, saw and the four
stereo checks. The finite module admits white, pink and brown noise, linear and
log sweeps, and Bench Test. Each is a separately linked executable. Both use
`0x03018000` and can occupy the execution window in turn.

## Build and replay

From the repository root, run [scripts/signal-overlay.sh](../../scripts/signal-overlay.sh).
It uses Rust 1.96.0 with the `thumbv7m-none-eabi` target and
`llvm-tools-preview`, the offline Cargo cache and Node.js. It links each
module twice, checks both ELFs and raw binaries for byte equality, audits the
ELF load and allocated sections, and runs the host oracle on the repo Thumb
core. The audit requires a single read/execute segment, matching load and
execution addresses, no extra allocated sections, no unresolved symbols and
no dynamic linkage or relocations.

Output in `target/signal-overlay/` includes `sustained.bin`, `finite.bin`
and the matching diagnostic ELFs. Each binary starts with its descriptor.
[signal_overlay.h](signal_overlay.h) defines the C ABI, [abi.rs](src/abi.rs)
provides Rust request declarations and descriptor parsing, and
[oracle.rs](src/oracle.rs) exposes the native reference backed by the shared
renderer. These files are experiment artifacts for simulation. Keep them
out of player slots and installers.

## Caller contract

The descriptor is eight little-endian words. Check magic, ABI version, family,
image length, Thumb entry offsets and state layout before dispatch. Add each
offset to the fixed base with its Thumb bit intact. The structural checks
assume a trusted image. The harness supplies known local builds and replaces
the execution view at the fixed address between sessions. An eventual loader
owns build identity, transfer verification, barriers and retirement.

Allocate opaque, nonoverlapping state with the advertised size and alignment,
outside the execution image. Zero the allocation or successfully initialize
it before calling render. Render rejects a zeroed state or the other family's
tag. An initialized state belongs to its exact image and session. After
replacement, allocate or reset state and call the new init. Reinitialize after
drain to start another session. Keep the request and initialized PCM block
disjoint from state, code, stack and each other. Pointer checks at the ABI
cover null and alignment, and init checks the caller-supplied storage size.
The caller supplies accessible regions of the required sizes.

Init accepts the IDs in the header. Oscillators take 20–20,000 Hz and all
other IDs require zero Hz. Render takes the desired ID and Hz on every call,
including pause and stop. Retuning is permitted within a family for requests
with the same source duration. Pause and Stop are the two recognized flag
bits. Stop takes precedence over pause. Invalid requests return an error
before rendering and preserve the running session.

A successful render returns source frames in bits 0–15 and the drain flag
in bit 16. PCM words are signed samples left justified in 32 bits, two
channels per frame at 48 kHz. The caller provides room for 480 frames.
A pause ramps down before entering a settled pause, which fills the whole
block with silence while returning zero source frames. On drain, only the
returned prefix is written, and later calls continue to return drain with
zero frames. Error constants occupy separate values in the header.

The optional Thumb C callback is called synchronously at completed frames
32, 64 and so on while more source frames in the block remain. It receives
the request's 32-bit context. It can service refill work using independent
caller storage. It must return without reentering the module or touching
the state, request, PCM block or execution window. The callee retains
neither the callback nor the context after returning.

## Measurements

Baseline source revision `959e7b2`, Rust 1.96.0, Thumb release
`opt-level=s` with fat LTO. Bytes include the 32-byte descriptor and
linker padding. The existing [native reserve layout test](../../xtask/tests/memory.rs)
puts PCM at `[0x0301798c, 0x0301f3fc)` for its 31,116-byte scratch and
8 KiB input baseline. The entire candidate window
`[0x03018000, 0x0301c000)` fits inside that span, starting 1,652 bytes
after the reserve start and ending 13,308 bytes before its end.
This is a placement check against that layout, with ownership and
coexistence still to qualify.

| Cost | Sustained | Finite |
| --- | ---: | ---: |
| Raw image | 5,410 B | 5,294 B |
| Opaque state, size / alignment | 144 B / 8 B | 144 B / 8 B |
| Peak init instructions / modeled cycles | 560 / 866 | 704 / 1,107 |
| Peak init stack depth | 480 B | 600 B |
| Peak render instructions / modeled cycles | 154,123 / 237,256 | 184,303 / 293,652 |
| Peak render stack depth | 592 B | 896 B |
| Longest observed render service interval | 16,583 cycles | 20,411 cycles |

Maxima are across tested calls and may occur on different calls. Service
intervals include entry to first callback and last callback to return for
serviced blocks. At 48 MHz the peak render totals correspond to 4.94 and
6.12 modeled ms, and the service intervals to 345 and 425 modeled µs.
The resident callback in the fixture increments a counter in four Thumb
instructions. These model costs exclude actual refill work, storage,
interrupt contention and player call frames.

Both images cost **10,704 B** of combined payload before any storage
metadata or padding. Each links the shared library renderer, so the
family split does not eliminate the renderer's duplicated storage
across the two images. One image uses at most 5,410 B of a reserved
16,384 B execution window. The window competes with the PCM reserve.
For a single session, budgeting that window, one state, one 3,840 B PCM
block, a 16 B request and the measured maximum stack depth totals
**21,280 B** across those allocations. The PCM block can use existing
staging in a future integration. The player still ships its resident
renderer. The experiment realizes **0 B of resident RX savings** and
does not measure the resident loader, staging and retirement changes
needed to calculate production net savings.

Replay compares every PCM word, including silence and untouched output,
and compares count, drain and service cadence. It runs sustained past the
usual two-second offline duration, checks every ID, exercises pause,
resume, retunes, stop and EOF, and renders all 2,688,000 finite source
frames through EOF. It swaps sustained → finite → sustained at one base,
rejects invalid descriptors and requests, and injects a Thumb UDF and an
unmapped callback. The fault harness abandons the failed session and its
PCM, then reloads a known image, reinitializes and verifies the next
block. It uses the repo CPU emulator with an isolated bus. SDMMC1,
real IRQ and DMA timing, player integration and physical playback remain
outside this evidence.
