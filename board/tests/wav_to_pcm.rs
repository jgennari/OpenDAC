//! Host-only coverage of legacy slots and the shared PCM source contract.
use std::{cell::Cell, collections::VecDeque};

use opendac_board::audio::{BUFFER_FRAMES, MockConsumer};
use opendac_board::wav::{Error, Header, PcmRange, PcmSource, PcmStep, ReadAt, WavReader};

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

// Exercise the complete SD, FAT, player, WAV, and DMA refill path in memory.
mod fragmented_card {
    use core::task::Poll;
    use opendac::ui::{Event, Framebuffer, Transport, Ui};
    use opendac_board::{
        audio::{BUFFER_FRAMES, SlotBuffer},
        fat::Fat32,
        i2s::{Buffers, MockDma, Progress, State, Tx},
        library::Library,
        sd::{Card, Command, Data, Error, Host, Limits, Response},
    };

    const PARTITION: u32 = 2048;
    const FAT: u32 = PARTITION + 32;
    const ROOT: u32 = FAT + 8192;
    const FILE: u32 = ROOT + 8;
    const FRAGMENT: u32 = ROOT + 8 * (105 - 2);
    const FRAMES: usize = 1401;

    // A 4 GiB card, one MBR partition and two non-contiguous 4 KiB clusters.
    // Every unanticipated read fails, including a linear read past the first cluster.
    fn sector(lba: u32, b: &mut [u8; 512]) {
        b.fill(0);
        let size = (FRAMES * 4 + 44) as u32;
        let total = (1u32 << 23) - PARTITION;
        match lba {
            0 => {
                b[450] = 0x0c;
                b[454..458].copy_from_slice(&PARTITION.to_le_bytes());
                b[458..462].copy_from_slice(&total.to_le_bytes());
                b[510..].copy_from_slice(&[0x55, 0xaa]);
            }
            PARTITION => {
                b[11..13].copy_from_slice(&512u16.to_le_bytes());
                b[13] = 8;
                b[14] = 32;
                b[16] = 1;
                b[32..36].copy_from_slice(&total.to_le_bytes());
                b[36..40].copy_from_slice(&8192u32.to_le_bytes());
                b[44] = 2;
                b[510..].copy_from_slice(&[0x55, 0xaa]);
            }
            FAT => {
                b[..12].fill(0xff);
                b[12] = 105;
                b[420..424].fill(0xff);
            }
            ROOT => {
                b[..11].copy_from_slice(b"PHASE   WAV");
                b[11] = 0x20;
                b[26] = 3;
                b[28..32].copy_from_slice(&size.to_le_bytes());
            }
            _ => {
                let index = if (FILE..FILE + 8).contains(&lba) {
                    lba - FILE
                } else {
                    assert!(
                        (FRAGMENT..FRAGMENT + 4).contains(&lba),
                        "unexpected sector {lba}"
                    );
                    lba - FRAGMENT + 8
                };
                if index == 0 {
                    b[..4].copy_from_slice(b"RIFF");
                    b[4..8].copy_from_slice(&(size - 8).to_le_bytes());
                    b[8..40].copy_from_slice(
                        b"WAVEfmt \x10\0\0\0\x01\0\x02\0\x80\xbb\0\0\0\xee\x02\0\x04\0\x10\0data",
                    );
                    b[40..44].copy_from_slice(&(size - 44).to_le_bytes());
                }
                for (i, pair) in b.chunks_exact_mut(4).enumerate() {
                    let offset = index as usize * 128 + i;
                    if (11..11 + FRAMES).contains(&offset) {
                        let v = (offset - 10) as i16;
                        pair[..2].copy_from_slice(&v.to_le_bytes());
                        pair[2..].copy_from_slice(&(-v).to_le_bytes());
                    }
                }
            }
        }
    }

    struct Socket<'a> {
        command: Option<Command>,
        fifo: &'a mut [u8; 512],
        offset: Option<usize>,
        remove_at_fragment: bool,
        removed: bool,
        aborted: bool,
    }

    impl Host for Socket<'_> {
        fn present(&mut self) -> bool {
            !self.removed
        }
        fn poll_idle(&mut self) -> Result<Poll<()>, Error> {
            Ok(Poll::Ready(()))
        }
        fn start(&mut self, cmd: Command) -> Result<(), Error> {
            assert!(self.command.replace(cmd).is_none());
            assert!(self.offset.is_none());
            Ok(())
        }
        fn poll_response(&mut self) -> Result<Poll<Response>, Error> {
            use Command::*;
            use Response::*;
            Ok(Poll::Ready(match self.command.take().unwrap() {
                Idle => NoResponse,
                InterfaceCondition => Short(0x1aa),
                App => Short(0x20),
                OperatingCondition => Short(0xc0ff8000),
                AllSendCid => Long([42; 4]),
                SendRca => Short(1 << 16),
                SendCsd(1) => Long([0, 8191 << 16, 9 << 16, 1 << 30]),
                Select(1) | Status(1) => Short(0x900),
                Read(lba) => {
                    self.removed = self.remove_at_fragment && lba == FRAGMENT;
                    sector(lba, self.fifo);
                    self.offset = Some(0);
                    Short(0x900)
                }
                other => panic!("unexpected command {other:?}"),
            }))
        }
        fn poll_data(&mut self) -> Result<Poll<Data>, Error> {
            let offset = self.offset.as_mut().unwrap();
            let data = &self.fifo;
            if *offset == data.len() {
                self.offset = None;
                return Ok(Poll::Ready(Data::Complete));
            }
            let word = u32::from_le_bytes(data[*offset..*offset + 4].try_into().unwrap());
            *offset += 4;
            Ok(Poll::Ready(Data::Word(word)))
        }
        fn abort(&mut self) {
            self.aborted = true;
            self.offset = None;
        }
    }

    // Inspect the words that reach the final DMA boundary, including padding.
    #[derive(Default)]
    struct Wire {
        submitted: usize,
        remove: bool,
        in_flight: bool,
        halted: bool,
    }

    impl MockDma for &mut Wire {
        type Error = core::convert::Infallible;

        fn submit(&mut self, slots: &SlotBuffer, words: usize) -> Result<(), Self::Error> {
            assert!(!self.in_flight && !self.halted);
            assert_eq!(words, 960);
            self.in_flight = true;
            // The second interval is paused. A failed final refill must be silent.
            let block = self.submitted;
            for (i, &pair) in slots.iter().enumerate() {
                let frame = block.saturating_sub(1) * BUFFER_FRAMES + i;
                let silent = block == 1 || (self.remove && block == 3) || frame >= FRAMES;
                let v = if silent { 0 } else { (frame as u32 + 1) << 16 };
                assert_eq!(pair, [v, v.wrapping_neg()], "frame {frame}");
            }
            self.submitted += 1;
            Ok(())
        }

        fn complete(&mut self) -> Result<bool, Self::Error> {
            assert!(self.in_flight);
            self.in_flight = false;
            Ok(true)
        }

        fn halt(&mut self) {
            assert!(!self.in_flight);
            self.halted = true;
        }
    }

    fn check_display(ui: &Ui, title: &str) {
        let mut screen = Framebuffer::default();
        ui.render_with_title(&mut screen, title);
        assert!((0..128).any(|x| (0..32).any(|y| screen.pixel(x, y))));
    }

    fn playback(remove: bool) {
        let mut buffers = Buffers::EMPTY;
        let mut library = Library::EMPTY;
        let mut fifo = [0; 512];
        let mut socket = Socket {
            command: None,
            fifo: &mut fifo,
            offset: None,
            remove_at_fragment: remove,
            removed: false,
            aborted: false,
        };
        let mut card = Card::init(
            &mut socket,
            Limits {
                polls: 4,
                attempts: 2,
            },
        )
        .unwrap();
        let mut volume = Fat32::mount(&mut card).unwrap();
        let mut ui = Ui::default();
        library.open_root(&mut volume, &mut ui).unwrap();
        assert_eq!(library.title(&ui), "PHASE.WAV");
        check_display(&ui, library.title(&ui));
        ui.input(Event::Play);
        let mut stream = library.handle(&mut volume, &mut ui).unwrap().unwrap();
        let mut wire = Wire {
            remove,
            ..Wire::default()
        };
        let mut output = Tx::new(&mut wire, &mut buffers);
        assert!(output.start());
        for block in 0..3 {
            if block == 1 {
                ui.input(Event::Play);
                assert!(stream.handle(&mut ui));
                assert_eq!(ui.transport(), Some(Transport::Paused));
                assert!(output.refill(|pcm| {
                    pcm.fill([123; 2]);
                    assert_eq!(stream.read_frames(&mut ui, pcm).unwrap(), 0);
                    assert!(pcm.iter().all(|&pair| pair == [0; 2]));
                    0
                }));
                assert_eq!(output.service().unwrap(), Progress::Submitted);
                ui.input(Event::Play);
                assert!(stream.handle(&mut ui));
                assert_eq!(ui.transport(), Some(Transport::Playing));
            }
            if remove && block == 2 {
                let result = output.try_refill(|pcm| {
                    pcm.fill([123; 2]);
                    let read = stream.read_frames(&mut ui, pcm);
                    assert!(pcm.iter().all(|&pair| pair == [0; 2]));
                    read
                });
                assert!(result.is_err());
                assert_eq!(ui.transport(), Some(Transport::Failed));
                assert_eq!(output.service().unwrap(), Progress::Underflow);
                break;
            }
            assert!(output.refill(|pcm| stream.read_frames(&mut ui, pcm).unwrap()));
            assert_eq!(output.service().unwrap(), Progress::Submitted);
        }
        output.stop();
        assert_eq!(output.service().unwrap(), Progress::Idle);
        assert_eq!(output.state(), State::Stopped);
        assert!(wire.halted);
        assert_eq!(socket.aborted, remove);
        assert_eq!(socket.removed, remove);
        assert_eq!(wire.submitted, 4);
        assert_eq!(
            ui.transport(),
            Some(if remove {
                Transport::Failed
            } else {
                Transport::Finished
            })
        );
    }

    #[test]
    fn player_to_fragmented_wav_through_sd_and_fat() {
        playback(false);
    }

    #[test]
    fn removal_during_refill_discards_partial_audio() {
        playback(true);
    }
}
