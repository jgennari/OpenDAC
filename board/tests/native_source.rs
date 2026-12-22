//! Host regressions for the native player's sequential FLAC source.

#[path = "../src/bin/player/native/source.rs"]
mod source;

use source::{BYTES, Source};

fn reader(size: u32) -> Source {
    Source::new(Box::leak(Box::new([0; BYTES])), size)
}

#[test]
fn metadata_reads_stop_at_the_header_and_support_a_forward_seek() {
    let mut reader = reader(8192);
    let mut header = [0; 4];
    assert_eq!(reader.deliver(510, &mut header), Ok(0));
    reader.poll(0, |offset, out| {
        assert_eq!((offset, out.len()), (510, 2));
        out.copy_from_slice(&[1, 2]);
        Ok(2)
    });
    assert_eq!(reader.deliver(510, &mut header), Ok(2));
    assert_eq!(reader.deliver(512, &mut header[2..]), Ok(0));
    reader.poll(0, |offset, out| {
        assert_eq!((offset, out.len()), (512, 2));
        out.copy_from_slice(&[3, 4]);
        Ok(2)
    });
    assert_eq!(reader.deliver(512, &mut header[2..]), Ok(2));
    assert_eq!(header, [1, 2, 3, 4]);
    reader.poll(0, |_, _| {
        panic!("metadata read passed the requested header")
    });

    assert_eq!(reader.deliver(4096, &mut header), Ok(0));
    reader.poll(0, |offset, out| {
        assert_eq!((offset, out.len()), (4096, 4));
        out.copy_from_slice(&[5, 6, 7, 8]);
        Ok(4)
    });
    assert_eq!(reader.deliver(4096, &mut header), Ok(4));
    assert_eq!(header, [5, 6, 7, 8]);
}

#[test]
fn forward_seek_waits_for_a_pending_read_at_the_original_offset() {
    let mut reader = reader(8192);
    let mut frame = [0; 16];
    assert_eq!(reader.deliver(512, &mut frame), Ok(0));
    reader.poll(0, |offset, out| {
        assert_eq!((offset, out.len()), (512, 512));
        Ok(0)
    });

    assert_eq!(reader.deliver(4096, &mut frame), Ok(0));
    reader.poll(0, |offset, out| {
        assert_eq!((offset, out.len()), (512, 512));
        out[..512].fill(0xAA);
        Ok(512)
    });

    assert_eq!(reader.deliver(4096, &mut frame), Ok(0));
    reader.poll(0, |offset, out| {
        assert_eq!((offset, out.len()), (4096, 512));
        out[..512].fill(0xBB);
        Ok(512)
    });
    assert_eq!(reader.deliver(4096, &mut frame), Ok(16));
    assert_eq!(frame, [0xBB; 16]);
}

#[test]
fn frame_readahead_fills_one_buffer_then_resumes_and_stops_at_eof() {
    let mut reader = reader(BYTES as u32 + 3);
    let mut frame = [0; BYTES];
    assert_eq!(reader.deliver(0, &mut frame), Ok(0));
    for sector in 0..BYTES as u32 / 512 {
        reader.poll(0, |offset, out| {
            assert_eq!((offset, out.len()), (sector * 512, 512));
            out[..512].fill(sector as u8);
            Ok(512)
        });
    }
    reader.poll(0, |_, _| panic!("read-ahead exceeded buffer capacity"));
    assert_eq!(reader.deliver(0, &mut frame), Ok(BYTES));
    for (sector, data) in frame.chunks_exact(512).enumerate() {
        assert_eq!(data, &[sector as u8; 512]);
    }

    reader.poll(0, |offset, out| {
        assert_eq!((offset, out.len()), (BYTES as u32, 3));
        out.copy_from_slice(&[4, 5, 6]);
        Ok(3)
    });
    assert_eq!(reader.deliver(BYTES as u32, &mut frame[..16]), Ok(3));
    assert_eq!(&frame[..4], &[4, 5, 6, 0]);
    assert_eq!(reader.deliver(BYTES as u32 + 3, &mut frame[..16]), Ok(0));
    reader.poll(0, |_, _| panic!("read beyond the file"));
}

#[test]
fn read_errors_and_impossible_byte_counts_latch_a_fault() {
    for result in [Err(()), Ok(9)] {
        let mut reader = reader(8);
        let mut frame = [0xCC; 16];
        assert_eq!(reader.deliver(0, &mut frame), Ok(0));
        reader.poll(0, |offset, out| {
            assert_eq!((offset, out.len()), (0, 8));
            result
        });
        assert_eq!(reader.deliver(0, &mut frame), Err(()));
        assert_eq!(reader.deliver(4, &mut frame), Err(()));
        assert_eq!(frame, [0xCC; 16]);
        reader.poll(0, |_, _| panic!("faulted source retried the read"));
    }
}

fn byte(offset: u32) -> u8 {
    (offset ^ (offset >> 8) ^ (offset >> 16)) as u8
}

#[test]
fn read_ahead_tracks_demand_and_slow_sectors_across_wraps() {
    let size = 5 * BYTES as u32 + 213;
    let mut source = Source::new(Box::leak(Box::new([0; BYTES])), size);
    let mut now = u32::MAX - 200;
    let mut offset = 83;
    let mut fetched = offset;
    let mut out = [0; 1024];
    let mut waiting = None;
    let mut longest = 0;
    let mut high_water = 0;
    let mut saw_slow_prefetch = false;
    let mut saw_fast_prefetch = false;
    assert_eq!(source.deliver(offset, &mut out), Ok(0));

    for turn in 0..9000 {
        let urgent = source.urgent(now);
        if fetched - offset >= (BYTES / 2) as u32 {
            saw_slow_prefetch |= urgent;
            saw_fast_prefetch |= !urgent;
        }
        if let Some(start) = source.poll(now, |at, dst| {
            let lba = at / 512;
            let ready = waiting.get_or_insert_with(|| {
                let delay = if lba % 7 == 4 { 3150 } else { 180 };
                (at, now.wrapping_add(delay))
            });
            assert_eq!(ready.0, at, "pending read changed offset");
            if (now.wrapping_sub(ready.1) as i32) < 0 {
                return Ok(0);
            }
            assert_eq!(dst.len() as u32, (512 - at % 512).min(size - at));
            for (i, item) in dst.iter_mut().enumerate() {
                *item = byte(at + i as u32);
            }
            waiting = None;
            fetched += dst.len() as u32;
            Ok(dst.len())
        }) {
            longest = longest.max(now.wrapping_sub(start));
        }
        high_water = high_water.max(fetched - offset);
        if (turn > 500 && turn % 13 == 0) || fetched == size {
            let count = source.deliver(offset, &mut out).unwrap();
            for &item in &out[..count] {
                assert_eq!(item, byte(offset));
                offset += 1;
            }
        }
        if offset == size {
            break;
        }
        now = now.wrapping_add(110);
    }
    assert_eq!(offset, size);
    assert!(longest >= 3150);
    assert!(high_water >= BYTES as u32 - 511);
    assert!(saw_slow_prefetch && saw_fast_prefetch);
    assert_eq!(source.prefilled(), Ok(true));
}

#[test]
fn metadata_jump_retires_pending_io_and_read_error_surfaces() {
    let mut source = Source::new(Box::leak(Box::new([0; BYTES])), 12_000);
    let mut header = [0; 4];
    assert_eq!(source.deliver(510, &mut header), Ok(0));
    assert_eq!(
        source.poll(1, |at, dst| {
            assert_eq!((at, dst.len()), (510, 2));
            Ok(0)
        }),
        None
    );
    assert_eq!(source.deliver(9000, &mut header), Ok(0));
    assert_eq!(
        source.poll(2, |at, dst| {
            assert_eq!((at, dst.len()), (510, 2));
            Ok(2)
        }),
        Some(1)
    );
    assert_eq!(source.deliver(9000, &mut header), Ok(0));
    assert_eq!(
        source.poll(3, |at, dst| {
            assert_eq!((at, dst.len()), (9000, 4));
            Err(())
        }),
        None
    );
    assert_eq!(source.deliver(9000, &mut header), Err(()));
    assert_eq!(source.prefilled(), Err(()));
}
