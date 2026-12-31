# Linked player string helpers

Metadata trimming uses an explicit Unicode White_Space range predicate with
`str::trim_matches`. This removes Rust's 256-byte `WHITESPACE_MAP` from the
linked player. The shared trim helper serves tag cleanup, WAV track and disc
totals, and in-memory metadata indexing. Tag cleanup still rejects empty
values and embedded Unicode control characters after trimming.

Track and disc parsing searches for the ASCII slash with a byte iterator.
A slash in valid UTF-8 is a character boundary, and the slices use checked
string access. The linked character searcher drops out. WAV still requires
positive decimal values on both sides of a slash. ID3 and FLAC still parse
only the prefix as a Rust `u16` and apply their existing positive-number checks.

## Linked size

Measured on macOS arm64 with Rust 1.96.0 using the
[player build recipe](player-recipe.md). The clean baseline at `e428426`
matched the Mac audit ELF byte for byte.

| Build | .text (B) | .rodata (B) | Low RX free (B) | Above 4,096 B minimum (B) |
| --- | ---: | ---: | ---: | ---: |
| Baseline | 198,846 | 20,624 | 4,768 | 672 |
| Unicode trim | 198,850 | 20,368 | 5,020 | 924 |
| Unicode trim and byte search | 198,606 | 20,368 | 5,264 | 1,168 |

The final build recovered 496 B. The low RX end moved from `0x03085d60` to
`0x03085b70`. Section lengths came from `llvm-objdump -h`, and `llvm-nm`
confirmed the absence of the whitespace table and
`CharSearcher::next_match`. `verify-memory` passed with the existing
4,096 B low RX minimum.

## Verification

```sh
cargo test --offline --locked -p opendac metadata::
cargo test --offline --locked -p opendac-board --features audio-engine-output-irq --test mp3_decode id3
cargo test --offline --locked -p opendac-board --features audio-engine-output-irq --test flac_decode catalog
./scripts/player.sh build
cargo run --offline --locked --quiet -p opendac-xtask -- verify-memory "$(./scripts/player.sh path)"
```

The metadata tests compare the replacement predicate with Rust's
`char::is_whitespace` for every Unicode scalar. They also cover multi-byte
whitespace around WAV number fields, embedded controls, accented and non-BMP
text, and ASCII slash parsing. Measurements cover the offline Mac build.
