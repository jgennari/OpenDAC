//! Host regressions for the native player's sequential FLAC source.

#[path = "../src/bin/player/native/source.rs"]
mod source;

use opendac_board::decode_core::{DecodePoll, Decoder, Fault, Mailbox, Status, Stereo};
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

struct ReadBlock {
    offset: u32,
    value: u8,
}

impl Decoder for ReadBlock {
    fn poll(
        &mut self,
        mut read: impl FnMut(u32, &mut [u8]) -> Result<usize, Fault>,
        _pcm: &mut [Stereo],
    ) -> Result<DecodePoll, Fault> {
        let mut data = [0; 512];
        match read(self.offset, &mut data)? {
            0 => Ok(DecodePoll::Pending),
            512 => {
                assert_eq!(data, [self.value; 512]);
                Ok(DecodePoll::End)
            }
            size => panic!("unexpected read size {size}"),
        }
    }
}

#[test]
fn completed_sector_reaches_cal_in_the_same_input_pass() {
    let size = 12_000;
    let mut source = reader(size);
    let mut mailbox = Mailbox::new();
    let (mut client, mut worker) = mailbox.split(size);
    let mut decoder = ReadBlock {
        offset: 512,
        value: 0x5a,
    };

    assert_eq!(worker.poll(&mut decoder), Status::Running);
    assert_eq!(
        source.pump(&mut client, 5, |at, dst| {
            assert_eq!((at, dst.len()), (512, 512));
            Ok(0)
        }),
        (false, None)
    );
    assert_eq!(worker.poll(&mut decoder), Status::Running);
    assert_eq!(
        source.pump(&mut client, 105, |at, dst| {
            assert_eq!((at, dst.len()), (512, 512));
            dst.fill(0x5a);
            Ok(512)
        }),
        (true, Some(5))
    );
    assert_eq!(worker.poll(&mut decoder), Status::End);
}

#[test]
fn buffered_input_reaches_cal_even_when_sd_has_a_pending_read() {
    let size = 12_000;
    let mut source = reader(size);
    assert_eq!(source.deliver(0, &mut [0; 512]), Ok(0));
    assert_eq!(
        source.poll(1, |_, dst| {
            dst.fill(0xab);
            Ok(512)
        }),
        Some(1)
    );
    assert_eq!(source.poll(2, |_, _| Ok(0)), None);
    let mut mailbox = Mailbox::new();
    let (mut client, mut worker) = mailbox.split(size);
    let mut decoder = ReadBlock {
        offset: 0,
        value: 0xab,
    };

    assert_eq!(worker.poll(&mut decoder), Status::Running);
    assert!(source.publish(&mut client));
    assert_eq!(worker.poll(&mut decoder), Status::End);
    assert_eq!(
        source.poll(3, |at, _| {
            assert_eq!(at, 512);
            Ok(512)
        }),
        Some(2)
    );
}

#[test]
fn discovery_requires_frame_headroom_and_a_clear_read_slot() {
    let mut source = reader(16_384);
    assert_eq!(source.deliver(0, &mut [0; 4]), Ok(0));
    source.poll(1, |_, dst| Ok(dst.len()));
    assert!(!source.discovery_reserve());

    let mut block = [0; 512];
    assert_eq!(source.deliver(512, &mut block), Ok(0));
    for expected in [false, true] {
        for _ in 0..7 {
            source.poll(2, |_, dst| Ok(dst.len()));
        }
        assert_eq!(source.discovery_reserve(), expected);
    }
    source.poll(3, |_, _| Ok(0));
    assert!(!source.discovery_reserve());
    source.poll(4, |_, dst| Ok(dst.len()));
    assert!(source.discovery_reserve());

    assert_eq!(source.deliver(512, &mut block), Ok(512));
    assert_eq!(source.deliver(1024, &mut block), Ok(512));
    assert!(!source.discovery_reserve());

    let mut tail = reader(512);
    assert_eq!(tail.deliver(0, &mut block), Ok(0));
    tail.poll(5, |_, dst| Ok(dst.len()));
    assert!(tail.discovery_reserve());
    assert_eq!(tail.deliver(0, &mut block), Ok(512));
    assert!(tail.discovery_reserve());
}
