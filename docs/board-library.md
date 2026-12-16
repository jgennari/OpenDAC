# FAT32 music on the board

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
