# Nano OpenCore Layer III decoder

The Nano firmware builds the Layer III decoder from
[microMP3 commit 0e12f4af0b1417e686edaf288f7c7b70f46f615a](https://github.com/esphome-libs/micro-mp3/tree/0e12f4af0b1417e686edaf288f7c7b70f46f615a/src/opencore-mp3dec).
MicroMP3 derives this component from the OpenCore MP3 decoder originally
developed by PacketVideo. The [Apache 2.0 license](LICENSE) and
[upstream and OpenDAC notices](NOTICE) accompany the sources.

OpenDAC supplies a freestanding bridge with statically bounded caller-owned
state, Layer III frame CRC checking and foreground FIFO service checkpoints.
The Nano filterbank uses a shared power-of-two scale for each channel's
synthesis history, Q16 window coefficients, and signed 32-bit products and
accumulators. It rounds to PCM16 at the window output. Both the decoder
and its checked-in PCM goldens use this arithmetic on the host and Nano.

Cargo compiles these sources for `live-player`. Thumb builds use Clang by
default. On macOS the target archive needs LLVM ar, available with Rust's
`llvm-tools` component. Cargo's compiler and archiver environment overrides
are supported.

OpenDAC derives short-block window indices from the existing band boundaries.
The three windows have equal width. Comparing three times the line offset
against one and two band spans bounds the index to 0–2 without a second
table of fixed-point reciprocals.

OpenDAC stores Huffman tables 10–13, 15, 16 and 24 with one byte per
symbol and two code lengths per byte. Indices below 256 store the length
directly. Higher indices subtract four to accommodate lengths up to 19.
Each table has a compile-time round-trip check against every original entry.
Run `cargo test -p opendac-board --features player --test mp3_decode`
for PCM and FIFO regressions and verify linked playback with
`./scripts/build-dist.sh --verify`.
