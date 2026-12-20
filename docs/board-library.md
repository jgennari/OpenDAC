# FAT32 music on the board

## Standalone player

`echolab_board::library::Player` connects `Ui::standalone()`, a mounted
`Fat32` and the objective 4 PCM16 refill interface. All state is
allocation-free. The caller owns the SD and output adapters, event loop,
display, and DMA/FIFO retirement.

1. Initialize caller-owned state with `Player::EMPTY`. After mounting
   FAT32, call `mount` and apply its `Service::Flush` action. The UI opens
   silently at Music → Library with Folders selected. With no card,
   pass `None` to `input` and mount on `Service::Remount`.
2. Pass each physical or Live event through `input`. Service timeout
   ticks and playback callbacks with `service`. Apply `Flush` promptly
   by aborting DMA and dropping software-queued blocks. The output
   adapter owns hardware FIFO muting and clearing. An error also
   requires abort; a device error invalidates the media session.
3. After Start, call `poll_start` until ready, checking input between
   polls. Each poll performs at most one physical sector read. Start
   uses the selected directory entry and checks the file chain as
   it traverses. It does not prewalk the chain or search unrelated paths.
4. Feed `refill` to the output buffer's refill callback when the stream is
   ready and playing. Queue only `Refill::Frames` with a nonzero count.
   Each call produces at most 480 frames and clears the unused tail.
   Pause produces no PCM and retains the cursor. Let previously accepted
   blocks drain on pause before resuming. After the last block and FIFO
   drain, call `finish`, then `service` immediately for the automatic
   Start or final Stop. A zero-frame terminal file can finish immediately.
   Discard late drain callbacks from a stopped or replaced stream.
5. Run `poll_background` after input and output service. It gives the
   visible folder work priority over metadata indexing and performs
   at most one physical sector read per call. It suspends disk work
   during a session, including pause. On out-of-band media change,
   call `removed`, apply `Flush`, and drop the mounted volume.
   Mount the replacement before accepting any new tracks.

### Browser and playback limits

- Folder pages hold eight loaded entries and a one-entry lookahead.
  Folders precede tracks within each page. Each group uses disk order.
  At the page edge, a further rocker press changes pages while idle.
  Forward paging continues from its cursor while the browser owns it.
  If the catalog has used the shared cursor, forward paging replays the
  preceding entries incrementally. Backward paging and parent return
  also replay the directory. A track can start after its
  first published entry. Long names use FAT's validated UTF-8 display
  prefix of up to 96 bytes with 8.3 fallback. Browsing supports eight
  nested folders and inherits FAT's 65,536 directory-slot bound.
- Playback captures the current folder page or metadata track list.
  Skip and natural advance use that snapshot until the final track.
  Folder playback ends at the last captured track, including when the
  snapshot was taken before its page finished. While playing, the
  current cached page, the captured folder page, and the in-memory
  metadata views are available. Uncached folder loads wait for Stop.
- The catalog offers Artists → Albums → Tracks, Albums → Tracks and
  All Tracks. It indexes up to 32 WAV paths and 2,048 bytes of interned
  tag text. Albums are identified by title and album artist. Tracks
  use a mount-local identity derived from their full canonical FAT alias
  path. Matching display titles can have distinct playback entries. Album
  tracks use disc and track order, then title and path identity. Missing
  or malformed tags use filename and unknown-group fallbacks. The folder
  browser works independently if the catalog fills.
- `title` supplies the label for `Ui::render_with_title`. `subtitle`
  exposes the album artist for a selected album. `index_progress`
  reports indexed tracks, folders visited, skipped objects or tag failures,
  and completion or capacity. The display adapter can present the secondary
  label and scan progress. Results are reused within one mount.
- WAV playback accepts RIFF 48 kHz stereo PCM16, with a leading format
  chunk followed by data. Startup limits the header scan to 128 chunks
  and chunk offsets at most 64 KiB. The independent INFO reader can find
  tags after the PCM. Traversing a fragmented file to reach trailing tags
  still requires FAT links. No persistent catalog is stored. A reusable
  catalog would need a version and validated media and file identities
  before it could avoid those reads safely.
- Gain starts at 15% and follows the UI's 0–100% target over 480 frames
  (10 ms). The ramp state follows PCM across blocks and track changes.
  Stop, sleep and media loss reset it to silence. Bench gain is separate.

### Offline measurements

`cargo test --offline --locked -p echolab-board --test library_player -- --nocapture`
prints timings and checks deterministic I/O bounds on a sparse in-memory FAT32
fixture. A debug Apple Silicon run observed the following.

| Scenario | Physical sector reads | Elapsed host time |
| --- | ---: | ---: |
| Mount through first selectable track, with 0 or 92 additional entries | 2 | 5.7–7.8 µs |
| Play through first 480 PCM frames, with 0 or 92 additional entries | 9 | 23–25 µs |
| Warm folder re-entry | 0 | 0.8–0.9 µs |
| Stop command through flush request | 0 | 0.33–0.50 µs |
| First selectable track eight directories deep, including mount | 10 | 120 µs |
| Full three-track tagged catalog, including mount | 31 | 113 µs |
| 32-track catalog capacity after paging a 79-entry folder | 38 | 353 µs |
| 3.1 seconds through objective 4 mock DMA | 13 max per refill | 183 µs max per refill |

The mock submitted all 310 blocks with zero underflows. The same fixture
covers different media after a failed PCM read, paging past entry 64,
incremental selection stability, tag order, software gain, pause and skip.
The 480-frame mock uses 9,600 bytes of buffers. On Thumb, the separate
128-frame planning model uses 15,416 bytes including `Player`, FAT, UI,
one framebuffer and PCM buffers. That leaves 968 bytes of the 16 KiB
scratch window. Folders and the catalog share the long-name directory
workspace. The catalog rebuilds directory position cooperatively from
ordinals and retains one reusable file cursor per indexed track. Playback
starts each indexed track at its header and can rewind that cursor on
repeat within the same mount.

These timings describe CPU and simulated sector-copy work. Nano link
placement, peak stack, real SD tail latency under OLED and Live work,
end-to-end Stop, sustained output and stock comparison remain open.
[Thumb memory accounting and host codec measurements](player-budget.md)

## Legacy diagnostic library

`echolab_board::library` connects a mounted read-only FAT32 volume to the shared Music UI. It runs without allocation or hardware access of its own. The caller provides storage, input, display and stereo output.

## Browsing

`Library::open` scans the root and opens Music silently. The browser uses the FAT reader's uppercase ASCII 8.3 names. It sorts folders first, then files with a `.WAV` extension, each group in ASCII order. A folder named `ALBUM.WAV` is still a folder. Select enters a folder or shows a track as ready. Back from a folder rescans the parent and restores the saved selection on a stable medium.

Each directory can contain 64 visible entries in total. Other file extensions consume no listing space. FAT's own directory scan bound still applies. A ninth folder below the root or an oversized directory shows **FOLDER TOO LARGE** with no partial list. Back works from a nested limit or read error. A root read failure requires reopening the library. Remount and reopen after changing cards.

## Event loop

Keep the volume and UI outside the library. For example, with a mounted `volume`, a default `ui` and a framebuffer named `screen`, this sequence plays a highlighted track, pauses and stops.

```rust
use echolab::ui::Event;
use echolab_board::library::Library;

let mut library = Library::open(&mut volume, &mut ui)?;
ui.render_with_title(&mut screen, library.title(&ui));

// Assume the highlighted entry is a track.
ui.input(Event::Play);
if let Some(mut stream) = library.handle(&mut volume, &mut ui)? {
    let mut frames = [[0i16; 2]; 128];
    let n = stream.read_frames(&mut ui, &mut frames)?;
    // Submit the block, including any silent tail.
    if n == frames.len() && ui.transport() == Some(echolab::ui::Transport::Playing) {
        ui.input(Event::Play);
        assert!(stream.handle(&mut ui));
        assert_eq!(stream.read_frames(&mut ui, &mut frames)?, 0);
    }
    ui.input(Event::Back);
    assert!(!stream.handle(&mut ui));
}
library.handle(&mut volume, &mut ui)?;
```

Process one input at a time. With no stream, call `library.handle` after each input. With a stream, call `stream.handle` first, including after a timeout. A true result keeps the stream. A false result means release it and call `library.handle` on the same UI before the next input. That consumes Stop or starts the replacement track. Previous and Next while playing can therefore change files without two concurrent borrows of the volume. Switching while paused leaves the new selection ready.

`Stream` owns a WAV reader whose FAT file borrows the volume. The file keeps its cluster position across refills. Play toggles pause and resume without reopening the file. Back stops and returns to the track's browser entry. Sleep releases the active position when serviced. The host must silence its output when no stream exists and discard any queued audio on stop or failure.

## Refills and failures

Only 48 kHz stereo PCM16 WAV is supported. Opening validates the FAT chain and WAV header. Either failure reports `Transport::Failed` and returns an error without a stream. Opening and directory scans can require many sector reads, so schedule them outside time-critical output service.

`read_frames` writes left/right pairs and returns the valid frame count. It clears unused frames, including the whole block during pause or after stop. On a read error it clears even an already decoded prefix, sets `Failed` and returns the error. The last successful block sets `Finished` even if it exactly fills the destination. Release the stream on failure or completion. A zero count alone can also mean pause or an empty destination.

The browser reserves 768 bytes for names, 117 bytes for the path and 18 bytes for parent positions, plus counters and alignment. A host test checks that the library fits in 1 KiB. Budget separately for the mounted FAT cache, UI, stream, caller buffers and stack. Use `Library::EMPTY` and `open_root` to reuse caller-owned storage across mounts. The WAV reader needs a 512-byte temporary buffer. FAT file reads reuse the mounted volume’s sector cache. These sizes do not establish a hardware stack or throughput guarantee.

## Offline checks

```sh
cargo test --offline --locked -p echolab-board
cargo check --offline --locked -p echolab-board --lib --target thumbv7m-none-eabi
```

## Native FLAC firmware

The opt-in `live-flac` feature adds FLAC to the Nano Live menu's Folders
and catalog views. The FAT browser accepts `.flac` long names and `.FLA`
short aliases. It indexes supported STREAMINFO headers and complete Vorbis
comment fields in the first 512 bytes. Missing tags use the filename and
unknown-group fallbacks. The compact catalog keeps the same capacity for a
mixed WAV/FLAC library.

Playback accepts native FLAC with two channels, 16- or 24-bit samples,
44.1 or 48 kHz sample rates and blocks up to 4,608 samples. It supports
constant, verbatim, fixed and LPC subframes through order 12, Rice and raw
residual partitions, and independent, left/side, right/side and mid/side
stereo. Frame header and frame checksums are verified before samples enter
the output queue. Audio leaves the device at 48 kHz stereo PCM16.
44.1 kHz conversion uses linear interpolation with continuous phase.
24-bit samples are reduced to 16 bits. The existing WAV path continues to
play 48 kHz stereo PCM16.

### Historical 96 KiB build and package

This recipe records the retired standalone FLAC build. Use the [current player recipe](releases.md#reproduce-packaging-locally) for new builds. The historical recipe used the `thumbv7m-none-eabi` Rust target and the board Python environment
with Unicorn and pyelftools installed.

```sh
./scripts/live-size.sh --flac
elf=target/live-flac-verify/thumbv7m-none-eabi/release/menu
target/board-venv/bin/python -B board/image/nano.py pack "$elf" \
    --profile menu96-flac -o target/menu96-flac.candidate
target/board-venv/bin/python -B board/image/nano.py verify \
    target/menu96-flac.candidate "$elf" --profile menu96-flac
target/board-venv/bin/python -B board/hello/live_flac_verify.py "$elf" \
    --cadence --cd --sd-us 1100
```

The script optimizes the board library for speed and the linked menu for
size. It runs host decoder and SD tests, linked Thumb FAT/SD and I²S playback
replay, and pinned loader replays when the reference files are present.
The package has one 96 KiB RX segment and a final-page execution proof.
The standard menu and menu64 deployment size limits still apply to those
profiles. This candidate is for offline validation. On-device qualification
still needs to establish exclusive ownership of the expanded SYSRAM0 arena
and measure decode, SD tail latency and control response on the Nano.

FLAC reserves a 36 KiB planar frame buffer, 1 KiB of compressed lookahead,
a 32 KiB PCM ring and 2 KiB for a two-sector FAT cache in
`0x03010000..0x03021c00`. Keeping the FAT walker positions separate from
the file data cache avoids rereading FAT sectors on every cluster. The
first FLAC selection runs a sliced write, read and clear test with
distinct patterns across the arena before forming typed references.
WAV playback and USB startup use the original scratch allocation. The RAM test can detect readback mismatches and aliases
within the tested range. Standalone handoff must already grant the firmware
exclusive CPU ownership of those SRAM banks. The 4 KiB stack and original
16 KiB WAV/menu scratch allocation are separate. No heap is required.

### Refill and throughput

Each FLAC refill runs up to 24 short decode slices and at most one FAT
or SD poll. The firmware services I²S between slices. A predictor slice
handles at most 16 samples, and resampling publishes at most 16 stereo
frames between service calls. Rice unary decoding resumes across slices,
and one compressed frame is capped at 48 KiB. During CMD17, the SD
adapter checks the audio service deadline on every controller poll
and progresses USB transport. It drains up to 16 available SD FIFO
words per burst and checks media presence and transfer faults between
bursts. The foreground dispatches Stop and Loader between refill calls.
An underrun, invalid frame or media failure takes the playback failure
and mute path.

The FLAC ring holds about 171 ms of stereo PCM. A maximum block represents
96 ms at 48 kHz or about 104 ms at 44.1 kHz. Sustained playback requires
average SD transfer, FAT traversal and CPU decode time per block below
its audio duration. The ring covers transient latency. For example,
an incompressible 4,608-frame PCM24 block occupies roughly 55 sectors.
At 48 kHz, 55 reads must average under 1.75 ms each even with all CPU and
FAT costs excluded. Applying the prior WAV run's 3.15 ms maximum observed
CMD17 latency to every sector would take about 173 ms per FLAC block, outside
the sustained envelope. The Cortex-M3 cycle-model replay sustained
640 kbit/s stereo PCM16 at 44.1 kHz with 1.1 ms modeled SD data delay.
It matched all 62,416 resampled output frames with a maximum modeled
FIFO service gap of 257.5 µs and zero deadline misses. The model uses
fixed instruction timing estimates and omits hardware memory and
peripheral wait states. Silicon throughput and sustained high-bitrate PCM24
still need qualification. See the
[WAV measurements](phase5.md) and [SD timeout bounds](sd.md).
