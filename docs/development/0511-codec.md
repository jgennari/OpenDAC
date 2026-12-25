# Mount catalog snapshot

The firmware codec borrows a single 512-byte sector buffer. Each callback receives a sector offset relative to the snapshot. Saving writes a signature-only header, streams occupied records, groups and text, zero-fills the final sector tail, then publishes the complete header at offset zero. The caller must preserve write order and report I/O failures. Sectors beyond the payload are untouched.

All integers use little-endian encoding. Sector zero has the following layout.

| Bytes | Field |
| --- | --- |
| 0–7 | ASCII `ODIDX011` |
| 8–11 | Format version 1 as a u32 |
| 12–31 | Five u32 identity words supplied by the caller |
| 32–39 | Four u16 counts for tracks, artists, albums and text bytes |
| 40–43 | FNV-1a 32-bit checksum over occupied payload bytes followed by header bytes 0–39 |
| 44–511 | Zero |

Starting at sector 1, each 43-byte track stores cluster, size and stamp as u32 values, then six u16 fields for title, performer, artist, album, disc and track. One presence byte and three six-byte packed filename and folder hints follow. Each artist and then each album occupies eight bytes for its label, representative, owner and the sorted index at that position. The text pool follows with a u16 byte length before each UTF-8 label.

Loading checks label offsets in allocation order and verifies each group representative, validates sorted indices and rebuilds the cluster lookup table. Any read, integrity or validation failure leaves the catalog empty. Filesystem identity and the validity of referenced files on the mounted volume are the caller’s responsibility.

Run `cargo test --offline --locked -p opendac-board --features player --lib mount::` for host coverage of round trips, sector publication, failed I/O, checksum and identity rejection, and malformed payloads with recomputed checksums.
