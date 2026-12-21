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
    reader.poll(|offset, out| {
        assert_eq!((offset, out.len()), (510, 4));
        out[..2].copy_from_slice(&[1, 2]);
        Ok(2)
    });
    assert_eq!(reader.deliver(510, &mut header), Ok(2));
    assert_eq!(reader.deliver(512, &mut header[2..]), Ok(0));
    reader.poll(|offset, out| {
        assert_eq!((offset, out.len()), (512, 2));
        out.copy_from_slice(&[3, 4]);
        Ok(2)
    });
    assert_eq!(reader.deliver(512, &mut header[2..]), Ok(2));
    assert_eq!(header, [1, 2, 3, 4]);
    reader.poll(|_, _| panic!("metadata read passed the requested header"));

    assert_eq!(reader.deliver(4096, &mut header), Ok(0));
    reader.poll(|offset, out| {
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
    reader.poll(|offset, out| {
        assert_eq!((offset, out.len()), (512, BYTES));
        Ok(0)
    });

    assert_eq!(reader.deliver(4096, &mut frame), Ok(0));
    reader.poll(|offset, out| {
        assert_eq!((offset, out.len()), (512, BYTES));
        out[..512].fill(0xAA);
        Ok(512)
    });

    assert_eq!(reader.deliver(4096, &mut frame), Ok(0));
    reader.poll(|offset, out| {
        assert_eq!((offset, out.len()), (4096, BYTES));
        out[..512].fill(0xBB);
        Ok(512)
    });
    assert_eq!(reader.deliver(4096, &mut frame), Ok(16));
    assert_eq!(frame, [0xBB; 16]);
}

#[test]
fn frame_readahead_fills_one_buffer_then_resumes_and_stops_at_eof() {
    assert_eq!(BYTES, 2048);
    let mut reader = reader(2051);
    let mut frame = [0; BYTES];
    assert_eq!(reader.deliver(0, &mut frame), Ok(0));
    for sector in 0..4 {
        reader.poll(|offset, out| {
            assert_eq!((offset, out.len()), (sector * 512, BYTES - offset as usize));
            out[..512].fill(sector as u8);
            Ok(512)
        });
    }
    reader.poll(|_, _| panic!("read-ahead exceeded buffer capacity"));
    assert_eq!(reader.deliver(0, &mut frame), Ok(BYTES));
    for (sector, data) in frame.chunks_exact(512).enumerate() {
        assert_eq!(data, &[sector as u8; 512]);
    }

    reader.poll(|offset, out| {
        assert_eq!((offset, out.len()), (2048, 3));
        out.copy_from_slice(&[4, 5, 6]);
        Ok(3)
    });
    assert_eq!(reader.deliver(2048, &mut frame[..16]), Ok(3));
    assert_eq!(&frame[..4], &[4, 5, 6, 0]);
    assert_eq!(reader.deliver(2051, &mut frame[..16]), Ok(0));
    reader.poll(|_, _| panic!("read beyond the file"));
}

#[test]
fn read_errors_and_impossible_byte_counts_latch_a_fault() {
    for result in [Err(()), Ok(9)] {
        let mut reader = reader(8);
        let mut frame = [0xCC; 16];
        assert_eq!(reader.deliver(0, &mut frame), Ok(0));
        reader.poll(|offset, out| {
            assert_eq!((offset, out.len()), (0, 8));
            result
        });
        assert_eq!(reader.deliver(0, &mut frame), Err(()));
        assert_eq!(reader.deliver(4, &mut frame), Err(()));
        assert_eq!(frame, [0xCC; 16]);
        reader.poll(|_, _| panic!("faulted source retried the read"));
    }
}
