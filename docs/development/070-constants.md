# v0.7.0 player constant audit

The [release ELF](https://github.com/jgennari/OpenDAC/actions/runs/52894709556) has 20,624 bytes of read-only constants. The original symbol classifier assigned 8,759 to MP3, 514 to signal tools and 11,351 to Other. The [address ledger](070-constants.csv) covers the final 8,387 bytes after these four objects were identified.

| Address | Bytes | Evidence |
|---|---:|---|
| 0x03081ad0 | 256 | Rust Unicode whitespace map |
| 0x03083170 | 1,328 | Media initialization copy with one nonzero byte |
| 0x030836b4 | 192 | Shared by media initialization and mount restart |
| 0x03083774 | 1,188 | Media initialization copy with three nonzero bytes |

## Remaining constants by use

| Use | Bytes |
|---|---:|
| UI and labels including 129 bytes reached through tables | 2,999 |
| Fonts | 1,067 |
| Audio | 699 |
| FLAC including 512-byte checksum table | 592 |
| USB | 574 |
| Meter | 512 |
| Note frequencies | 352 |
| Library and tags | 331 |
| Signal tools | 296 |
| UTF-8 leading byte widths | 256 |
| Storage | 213 |
| Additional MP3 | 179 |
| Additional media initializer | 164 |
| Linker alignment | 67 |
| Battery | 44 |
| Startup and protocol | 42 |
| **Total** | **8,387** |

## Verification

On Ubuntu 24.04 amd64 with Rust 1.96.0 and Clang 18, rebuild the tag with
`-C link-arg=-Map=/tmp/player.map` appended to the final rustc arguments in
`xtask/src/player.rs`. The local ELF matched the release SHA-256
`1e67ccc6f5a0d72c9e98d06c8a3a03d664df77d99edeed58ba8f547759bc0ad3`.
The published raw binary digest is
`07829dfb0010250dd4a2a9b2444c9bd743bf10e0156f759a7b1bbcadb403dbd0`.

Start with the byte ownership rules in `xtask/src/player_size.rs`.
Split the remaining spans at linker input boundaries and at targets of
aligned absolute address words in code and constant tables. Check the
consumer using `llvm-objdump -d --demangle` and the contents using
`llvm-objdump -s -j .rodata`. The UTF-8 table matches all 256 byte widths.
The two sparse copies use instructions at 0x0305f03c and 0x0305f02e.
Fields with no input section are alignment.

Sizes and addresses apply only to the tagged image. Grouping by consumer
is an estimate. Merged literals can have multiple users and an interior
pointer can split a shared object. The ledger counts each range once.
Removing a consumer need not remove the associated bytes.
