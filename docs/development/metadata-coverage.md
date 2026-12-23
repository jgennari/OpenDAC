# Library metadata coverage and fallback plan

## Read-only audit on 2026-12-22

The source share contained 724 tracks in 12 artist directories. All files had nonempty Artist, Album and Title in a full ffprobe read. Album Artist was present on 535. Passing the same files' initial 512 bytes and file sizes to the actual board index functions gave the following counts. Artist uses Album Artist first, then Artist, as in the compact catalog.

| Format | Files | Artist missing | Album missing | Title missing |
| --- | ---: | ---: | ---: | ---: |
| FLAC | 623 | 461 | 493 | 435 |
| MP3 | 101 | 78 | 70 | 70 |
| Total | 724 | 539 | 563 | 505 |

All files were accepted. 598 lost one or both grouping fields and 504 lost both. These counts describe the source files under the firmware's prefix limit. The contents of the Nano card were not inventoried. No library files were changed.

The [catalog](../../board/src/library/player/folders.rs) read one sector per file for tags in the original audit. The [FLAC parser](../../board/src/flac.rs) can encounter a seek table before comments, embedded artwork, or a comment list cut off mid-field. The [MP3 parser](../../board/src/mp3.rs) requires a complete ID3 text frame and supports ASCII and UTF-8. In 32 affected MP3s the Artist frame in the first sector specified UTF-16 with a byte-order mark. In 46 others that frame header was absent or incomplete in the first sector.

## Implementation order

1. Continue reading metadata cooperatively by sector. Follow checked FLAC block lengths to Vorbis comments and skip picture, padding and seek blocks. Walk ID3v2.3/2.4 frame sizes and skip artwork. Support BOM-aware UTF-16, UTF-16BE and Latin-1 alongside UTF-8. Bound tag sizes, file offsets, traversal work and per-poll reads. Preserve audio priority, cancellation and current memory limits.
2. Use tags field by field. Preserve Album Artist for grouping, Artist for track display and explicit compilation credits. Keep original long folder names with bounded storage. On this share the containing directory matched Artist or Album Artist case-insensitively on 714 tracks. Use it only for a missing artist in a known artist-folder layout. In Artist/Album/track use the album directory and its parent. Ignore generic roots and disc directories. A flat artist folder spans many albums, so never treat it as an album.
3. Use the filename stem for missing titles. Strip a clear leading track number and separator. Recognize explicit Artist - Title only with corroborating folder context. Keep ambiguous text intact. Leave unresolved albums under Unknown Album for the appropriate artist. Do not rewrite source files, infer albums from track numbers or move rows after publication.
4. Test with generated fixtures for late comments, large images, split Unicode characters, missing fields, malformed lengths, compilations and flat folders. Compare full-tag values and grouping against this audit, including all 724 files, and separately report unresolved, incorrect and skipped entries. Check catalog startup, paging, SRAM and playback underruns on the linked simulator and Nano.

## Local follow-up after Live browsing

The original Artists list repeated Noah Kahan and Taylor Swift across windows on the Nano. Each group used to cover only one batch of up to 32 files. Saturn has 33 Gracie Abrams tracks, enough to cross this boundary even in an otherwise empty window.

The [cooperative reader](052-flac-tags.md) recovered a grouping artist, album and title from all 623 Saturn FLACs. This is a field presence check on the share. The 101 MP3s still use the first sector.

In Artists, if the first track window fills with repeated names, the player rescans using one record per artist. Opening an artist builds one record per album for that artist. Selecting an album collects its tracks across the original window boundaries. The first file cluster identifies where to resume matching the exact stored labels. Back and playback restoration replay the saved group and page. Reads stay cooperative and Back can cancel the scan. Replaying a large card can increase time to open or return from a group.

Run `cargo test -p opendac-board --features player --test library_player repeated_artists`. The generated 70-track test interleaves two artists with the same album name, visits all 35 tracks for one artist and restores its queue after Back. A window still holds at most 32 groups and 1,024 bytes of text. Repetitions can remain across distinct group windows, when the initial window has no repeated artists, and in the standalone Albums view.

## v0.5.4 catalog fallbacks

In Artists and Albums the [fallback code](../../board/src/library/player/folders/fallback.rs) fills gaps without editing files. Use an artist folder with an optional album subfolder. The first three levels retain up to 19 UTF-8 bytes each. A leading Music, Audio, Artists, Albums, MP3 or FLAC directory and a final numbered CD, Disc or Disk folder are ignored within that limit. A flat artist folder supplies no album. Other layouts may give misleading labels, so tag compilations and nonstandard folders explicitly.

Missing titles use the filename stem without a leading track number and separator. An artist prefix separated by ` - ` is dropped only when it matches the artist directory. Files retains the original names. Run `cargo test -p opendac-board --features player --lib metadata_fallback`.

## v0.5.4 source-share check

The mounted share now contains 637 FLAC and 101 MP3 files. On the host, feeding each board scanner the sectors requested by `next_sector()` and the file size produced 738 accepted tracks. Artist, Album Artist, Album and Title matched full ffprobe reads field by field, including absent Album Artist values. No grouping artist, album or title was unresolved, no values differed and no tracks were skipped. This checks the tag readers on the share. It does not measure SD latency or verify the contents of the Nano card.
