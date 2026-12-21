# Large cards and high-rate FLAC

## Browsing on Nano

The integrated player streams the FAT32 directory tree read-only. In Folders, one wheel detent or one Previous/Next tap moves one entry, including across an eight-entry load boundary. Forward movement retains the directory cursor. Returning to a previous page can reread earlier entries. The existing eight-level nesting and 65,536 FAT directory-slot limits still apply. The v0.2.2 display shows each loaded page in groups of up to four rows. [Library navigation](../development/music.md#library-navigation)

Files, Artists and Albums load one window of up to 32 records or 1,024 bytes of shared label text, whichever fills first. The first record that did not fit is retried when the user scrolls forward. Backward scrolling replays earlier windows. Sorting and grouping apply within each window, so the same artist or album may appear more than once. Scroll at the top level of the chosen view to reach more groups. The index reads only the first sector for tags. Missing fields still fall back to filenames and unknown groups.

Playback retains the selected queue while the browser moves. An evicted queue keeps its file keys and up to 15 UTF-8 bytes per display title. Automatic advance still stops at the end of the captured list. This is not a persistent whole-card index.

The board tests exercise 2,049 distinct tracks and 805 long-name tracks in all three catalog views. The linked Virtual Nano test `browse_large_card` opens Files and verifies every 32nd row through the 805th track on a synthetic FAT32 volume. It also checks wheel navigation through five folder page boundaries and back.

## Playback limits

The decoder accepts stereo 16- and 24-bit FLAC at 88.2 and 96 kHz with a maximum block size of 4,608. It filters and resamples to the existing 48 kHz PCM16 output. Native high-rate output is outside this change. On the host the decoder produced all 8,155,197 and 8,208,000 output frames for the two local 24-bit recordings.

Real-time conversion on Nano remains experimental. If the active high-rate queue drops below 1,024 frames before EOF, the player requests the normal fade and Stop. PCM1 media code 3 and the display message **Decode too slow** identify this case. A codec or transmit fault still follows the normal lockout path. Linked timing replays on the two recordings triggered the guard with 982 and 945 frames left. Neither replay reported a FIFO or codec fault.

## Hardware retest

HW 1.0.0 booted the integrated 152 KiB player with RX SHA-256 `252cb43b2b0e46add43415ff6586496812c018d0634ba8c8d609d2680b531e7c`. The installer verified the primary and stock secondary images by readback. The headphone jack was empty. These checks cover digital playback and device state only.

The first Files window filled at 32 tracks. Playback advanced through Files → Artists → Albums → Files to 317,076 frames with no FIFO or codec fault. Scrolling forward reached 64 tracks and then the end of the index with 805 tracks, 14 folders and zero skips. Folders showed all 12 artist directories under Music, including the four past the old first page.

| Original stereo 24-bit track | Input rate | Output frames sent | Minimum reserve before Stop |
| --- | ---: | ---: | ---: |
| Anchor | 96 kHz | 12,801 | 1,015 |
| Cold Arms | 88.2 kHz | 14,151 | 887 |

Both displayed **Decode too slow** within 0.3 seconds of output. The worst recorded FLAC decode times were 79.9 and 75.5 ms respectively. The worst observed SD read through these two attempts was 2.43 ms. Both completed timed shutdown with zero FIFO and codec faults and retained audio availability.

Without resetting, the next standard-rate FLAC ran for 3,109,100 frames (64.8 seconds) before manual Stop. The minimum reserve was 5,258 frames. Audio remained available with zero media, FIFO and codec errors and no recovery record.

The card inventory contained 60 recordings at 96 kHz and 27 at 88.2 kHz, all 24-bit. The two hardware samples do not establish performance for all 87.

## Preparing compatible copies

With FFmpeg installed, run the following on the host. Choose a separate, new output folder. The command reads native stereo 88.2 and 96 kHz FLACs, preserves relative paths and audio tags, drops artwork, and creates dithered 48 kHz 16-bit FLACs. It refuses to overwrite existing outputs. Keep the original music.

```sh
cargo run --offline --locked --quiet -p echolab-xtask -- prepare-nano-flac /path/to/source /path/to/portable
```

For local regression testing, put two original recordings named `88200.flac` and `96000.flac` under `target/hires` and prepare copies under `target/compatible`. Both prepared copies produced 480,000 continuous output frames after the first signal in Virtual Nano. The original recordings still fail this ten-second test. Run after building the integrated player.

```sh
export NANO_RX="$PWD/target/live-player-verify/thumbv7m-none-eabi/release/menu"
export NANO_HIRES="$PWD/target/hires"
export NANO_COPIES="$PWD/target/compatible"
cargo test --release --locked --offline -p echolab-sim --test nano_sustained local_ -- --ignored --nocapture
```
