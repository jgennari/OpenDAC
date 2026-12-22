# Cooperative FLAC catalog tags

The [board catalog](../../board/src/library/player/folders.rs) keeps one
[FLAC scanner](../../board/src/flac/index.rs) for the pending file. Each poll
advances the FAT chain or reads one sector into the existing staging buffer.
The parser retains partial metadata headers, field lengths, keys and values
across polls. It skips seek tables, pictures, padding and other blocks by length
and finishes after the first Vorbis comment block. Completed tags survive a
catalog page boundary.

The scanner checks block lengths against file size and stops its search at
2 MiB or 64 metadata headers after STREAMINFO. It inspects up to 256 comments
and holds four text values of up to 128 bytes each. Oversized values leave the
field available for a later usable comment or the existing catalog fallback.

The generated FAT fixture covers a skipped artwork sector, split block
headers, a split UTF-8 value, grouping and the one-read-per-poll budget.

```sh
cargo test --locked -p opendac-board --features player --test library_player --test flac_decode
OPEN_DAC_LATE_FLAC=/Volumes/media/music/Hozier/01-hozier-too_sweet.flac \
  cargo test --locked -p opendac-board --features player --test flac_decode \
  late_comments_on_the_source_share -- --ignored
```

The optional read-only source-share test reads offsets 0 and 512 and recovers
Too Sweet, Hozier, Unheard, track 1 and disc 1. The seek table comes before the
comments and the artwork comes after them.
