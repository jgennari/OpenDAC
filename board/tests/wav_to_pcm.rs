//! Host-only coverage of legacy slots and the shared PCM source contract.
use std::{cell::Cell, collections::VecDeque};

use echolab_board::audio::{BUFFER_FRAMES, MockConsumer};
use echolab_board::wav::{Error, Header, PcmRange, PcmSource, PcmStep, ReadAt, WavReader};

struct File(Vec<u8>);

impl ReadAt for File {
    type Error = ();

    fn byte_len(&self) -> u64 {
        self.0.len() as u64
    }

    fn read_at(&mut self, offset: u64, dst: &mut [u8]) -> Result<usize, ()> {
        let at = usize::try_from(offset).map_err(|_| ())?;
        let src = self.0.get(at..).ok_or(())?;
        let n = src.len().min(dst.len()).min(512 - at % 512).min(13);
        dst[..n].copy_from_slice(&src[..n]);
        Ok(n)
    }
}

#[test]
fn fragmented_wav_to_mock_slots() {
    let size = 4 * (BUFFER_FRAMES as u32 + 1);
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + size).to_le_bytes());
    bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0\x80\xbb\0\0\0\xee\x02\0\x04\0\x10\0data");
    bytes.extend(size.to_le_bytes());
    for i in 0..=BUFFER_FRAMES as i16 {
        bytes.extend(i.to_le_bytes());
        bytes.extend((-i).to_le_bytes());
    }
    let mut file = File(bytes);
    let mut reader = WavReader::open(&mut file).unwrap();
    let mut sink = MockConsumer::default();
    for _ in 0..2 {
        assert!(sink.refill(|pcm| reader.read_frames(pcm).unwrap()));
    }
    assert_eq!(reader.remaining_frames(), 0);
    let mut out = [[0; 2]; BUFFER_FRAMES];
    assert!(sink.consume(&mut out));
    assert_eq!(out[1], [0x00010000, 0xffff0000]);
    assert!(sink.consume(&mut out));
    assert_eq!(out[0], [0x01e00000, 0xfe200000]);
    assert!(out[1..].iter().all(|v| *v == [0, 0]));
    assert!(!sink.consume(&mut out));
    assert_eq!(out, [[0; 2]; BUFFER_FRAMES]);
}

#[test]
fn bounded_pcm_offers_preserve_frames_across_short_reads_and_sink_wrap() {
    const GENERATION: u32 = 42;
    const CAPACITY: usize = PcmSource::MAX_FRAMES + 3;
    let samples: Vec<_> = (0..513).map(|i| [i16::MIN + i, i16::MAX - i]).collect();
    let byte_count = (samples.len() * 4) as u32;
    let mut file = b"RIFF____WAVEJUNK\x03\0\0\0abc\0".to_vec();
    file.extend(b"fmt \x10\0\0\0\x01\0\x02\0\x80\xbb\0\0\0\xee\x02\0\x04\0\x10\0data");
    file.extend(byte_count.to_le_bytes());
    let data_start = file.len();
    for frame in &samples {
        for sample in frame {
            file.extend(sample.to_le_bytes());
        }
    }
    file.extend(b"LIST\x04\0\0\0tail");
    let riff_size = (file.len() - 8) as u32;
    file[4..8].copy_from_slice(&riff_size.to_le_bytes());
    let mut header = Header::new();
    let range = loop {
        if let Some(range) = header
            .poll(file.len() as u64, |offset, dst| {
                dst[0] = file[offset as usize];
                Ok::<_, ()>(Some(1))
            })
            .unwrap()
        {
            break range;
        }
    };
    assert_eq!(PcmSource::RATE_HZ, 48_000);
    assert_eq!(range.offset as usize, data_start);
    assert_eq!(range.frames as usize, samples.len());

    for max_read in [1, 2, 3, 7, 511, 512] {
        let mut source = PcmSource::new(range, GENERATION);
        let mut stage = [0; 512];
        let mut queue = VecDeque::with_capacity(CAPACITY);
        let mut rendered = Vec::new();
        let mut offset = data_start;
        let end = data_start + byte_count as usize;
        let mut pending = None;
        let mut rejected = None;
        let mut backpressure_count = 0;
        let mut ended = false;
        for _ in 0..10000 {
            let calls = Cell::new(0);
            let step = source
                .poll(
                    &mut stage,
                    |at, dst| {
                        calls.set(calls.get() + 1);
                        assert!(rejected.is_none());
                        assert_eq!(at as usize, offset);
                        assert!(!dst.is_empty());
                        assert!(offset + dst.len() <= end);
                        if let Some(request) = pending.take() {
                            assert_eq!(request, (at, dst.len()));
                        } else {
                            pending = Some((at, dst.len()));
                            return Ok::<_, ()>(None);
                        }
                        let n = dst.len().min(512 - offset % 512).min(max_read);
                        dst[..n].copy_from_slice(&file[offset..offset + n]);
                        offset += n;
                        Ok(Some(n))
                    },
                    |chunk| {
                        calls.set(calls.get() + 1);
                        assert_eq!(chunk.generation, GENERATION);
                        assert!((1..=PcmSource::MAX_FRAMES).contains(&chunk.frames.len()));
                        if chunk.frames.len() > CAPACITY - queue.len() {
                            return false;
                        }
                        queue.extend(chunk.frames.iter().copied());
                        true
                    },
                )
                .unwrap();
            assert!(calls.get() <= 1);
            match step {
                PcmStep::Backpressure => {
                    backpressure_count += 1;
                    rejected = Some(());
                    rendered.extend(queue.drain(..queue.len().min(11)));
                }
                PcmStep::Progress => rejected = None,
                PcmStep::Pending => assert!(pending.is_some()),
                PcmStep::End => {
                    assert_eq!(calls.get(), 0);
                    ended = true;
                    break;
                }
                step => panic!("unexpected PCM step {step:?}"),
            }
        }
        assert!(ended);
        assert!(backpressure_count > 1);
        assert_eq!(offset, end);
        assert!(!queue.is_empty());
        rendered.extend(queue);
        let expected: Vec<_> = samples
            .iter()
            .map(|frame| frame.map(|sample| i32::from(sample) << 16))
            .collect();
        assert_eq!(rendered, expected);
        assert_eq!(terminal_poll(&mut source, &mut stage), PcmStep::End);
    }
}

fn terminal_poll(source: &mut PcmSource, stage: &mut [u8; 512]) -> PcmStep {
    source
        .poll::<()>(stage, |_, _| panic!("read"), |_| panic!("offer"))
        .unwrap()
}

#[test]
fn rejects_bad_reads_and_latches_terminal_fault_after_a_partial_frame() {
    for (bad_read, expected) in [
        (Err("removed"), Error::Source("removed")),
        (Ok(Some(0)), Error::Truncated),
        (Ok(Some(4)), Error::InvalidReadCount),
    ] {
        let offset = u64::from(u32::MAX) - 1;
        let mut source = PcmSource::new(PcmRange { offset, frames: 1 }, 7);
        let mut stage = [0; 512];
        assert_eq!(
            source.poll::<&str>(&mut stage, |_, _| Ok(Some(1)), |_| panic!("offer")),
            Ok(PcmStep::Progress)
        );
        assert_eq!(
            source.poll(
                &mut stage,
                |at, dst| {
                    assert_eq!(at, offset + 1);
                    assert_eq!(dst.len(), 3);
                    bad_read
                },
                |_| panic!("offer"),
            ),
            Err(expected)
        );
        assert_eq!(terminal_poll(&mut source, &mut stage), PcmStep::Faulted);
    }
}

#[test]
fn stop_discards_an_unaccepted_offer_and_blocks_retries_of_pending_reads() {
    let mut stage = [0; 512];
    let range = PcmRange {
        offset: 44,
        frames: 1,
    };
    let mut source = PcmSource::new(range, u32::MAX);
    assert_eq!(
        source.poll::<()>(&mut stage, |_, _| Ok(None), |_| panic!("offer")),
        Ok(PcmStep::Pending)
    );
    source.stop();
    assert_eq!(terminal_poll(&mut source, &mut stage), PcmStep::Stopped);

    let mut source = PcmSource::new(range, 0);
    assert_eq!(
        source.poll::<()>(
            &mut stage,
            |_, dst| {
                dst.copy_from_slice(&[0, 128, 255, 127]);
                Ok(Some(4))
            },
            |_| panic!("offer")
        ),
        Ok(PcmStep::Progress)
    );
    for _ in 0..2 {
        assert_eq!(
            source.poll::<()>(
                &mut stage,
                |_, _| panic!("read"),
                |chunk| {
                    assert_eq!(chunk.generation, 0);
                    assert_eq!(chunk.frames, &[[i32::MIN, 0x7fff0000]]);
                    false
                }
            ),
            Ok(PcmStep::Backpressure)
        );
    }
    source.stop();
    assert_eq!(terminal_poll(&mut source, &mut stage), PcmStep::Stopped);
}

#[test]
fn empty_range_ends_and_overflowing_range_never_reads() {
    let mut stage = [0; 512];
    let offset = u64::MAX - 3;
    let mut source = PcmSource::new(PcmRange { offset, frames: 0 }, 0);
    assert_eq!(terminal_poll(&mut source, &mut stage), PcmStep::End);

    let mut source = PcmSource::new(PcmRange { offset, frames: 1 }, 0);
    assert_eq!(
        source.poll::<()>(&mut stage, |_, _| panic!("read"), |_| panic!("offer")),
        Err(Error::InvalidRiff)
    );
    assert_eq!(terminal_poll(&mut source, &mut stage), PcmStep::Faulted);
}
