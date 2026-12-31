extern crate std;

use super::*;
use crate::flac::{StreamInfo, Workspace};
use std::{
    boxed::Box,
    io::Read,
    path::Path,
    process::{Command, Stdio},
    thread,
};

struct Echo {
    next: u32,
    end: u32,
}

impl Decoder for Echo {
    fn poll(
        &mut self,
        mut read: impl FnMut(u32, &mut [u8]) -> Result<usize, Fault>,
        pcm: &mut [Stereo],
    ) -> Result<DecodePoll, Fault> {
        if self.next == self.end {
            return Ok(DecodePoll::End);
        }
        let mut raw = [0; 3];
        let len = read(self.next, &mut raw)?;
        for (i, &value) in raw[..len].iter().enumerate() {
            pcm[i] = [self.next as i32 + i as i32, i32::from(value)];
        }
        self.next += len as u32;
        Ok(if len == 0 {
            DecodePoll::Pending
        } else {
            DecodePoll::Pcm(len)
        })
    }
}

#[test]
fn stalls_on_input_and_full_pcm_and_preserves_fifo_order() {
    let mut mailbox = Mailbox::new();
    let (mut client, mut worker) = mailbox.split(5);
    let mut decoder = Echo { next: 0, end: 5 };
    assert_eq!(client.status(), Status::Starting);
    assert!(!client.poll_input(|_, _| -> Result<usize, ()> { panic!("no request") }));

    worker.poll(&mut decoder);
    assert_eq!(client.status(), Status::Running);
    assert!(!client.poll_input(|offset, dst| {
        assert_eq!((offset, dst.len()), (0, 3));
        Ok::<_, ()>(0)
    }));
    worker.poll(&mut decoder);
    assert!(client.poll_input(|_, dst| {
        dst.copy_from_slice(&[11, 12, 13]);
        Ok::<_, ()>(3)
    }));
    worker.poll(&mut decoder);
    worker.poll(&mut decoder);
    assert!(client.poll_input(|offset, dst| {
        assert_eq!((offset, dst.len()), (3, 2));
        dst.copy_from_slice(&[14, 15]);
        Ok::<_, ()>(2)
    }));
    worker.poll(&mut decoder);
    assert_eq!(worker.poll(&mut decoder), Status::Running);
    assert!(!client.poll_pcm(|pcm| {
        assert_eq!(pcm, [[0, 11], [1, 12], [2, 13]]);
        false
    }));
    assert!(client.poll_pcm(|pcm| pcm == [[0, 11], [1, 12], [2, 13]]));
    assert_eq!(worker.poll(&mut decoder), Status::End);
    assert_eq!(client.status(), Status::End);
    assert!(client.poll_pcm(|pcm| pcm == [[3, 14], [4, 15]]));
    assert!(!client.poll_pcm(|_| panic!("already drained")));
}

#[test]
fn stop_abandons_pending_input_and_old_pcm_on_reuse() {
    let mut mailbox = Mailbox::new();
    {
        let (mut client, mut worker) = mailbox.split(10);
        let mut decoder = Echo { next: 0, end: 10 };
        worker.poll(&mut decoder);
        client.poll_input(|_, dst| {
            dst.fill(3);
            Ok::<_, ()>(dst.len())
        });
        worker.poll(&mut decoder);
        worker.poll(&mut decoder);
        client.request_stop();
        assert!(!client.poll_input(|_, _| -> Result<usize, ()> { panic!("stop requested") }));
        assert!(!client.poll_pcm(|_| panic!("stop requested")));
        assert_eq!(worker.poll(&mut decoder), Status::Stopped);
        assert_eq!(client.status(), Status::Stopped);
    }
    let (mut client, mut worker) = mailbox.split(0);
    assert_eq!(client.status(), Status::Starting);
    assert!(!client.poll_pcm(|_| panic!("stale PCM")));
    assert!(!client.poll_input(|_, _| -> Result<usize, ()> { panic!("stale request") }));
    assert_eq!(worker.poll(&mut Echo { next: 0, end: 0 }), Status::End);
}

#[test]
fn source_failure_is_terminal_and_never_publishes_unread_data() {
    for answer in [Err(()), Ok(4)] {
        let mut mailbox = Mailbox::new();
        let (mut client, mut worker) = mailbox.split(8);
        let mut decoder = Echo { next: 0, end: 8 };
        worker.poll(&mut decoder);
        assert!(client.poll_input(|_, _| answer));
        assert_eq!(worker.poll(&mut decoder), Status::SourceFault);
        assert!(!client.poll_pcm(|_| panic!("unread audio")));
    }
}

#[test]
fn concurrent_transfer_remains_ordered_through_many_wraps() {
    const END: u32 = 8193;
    let mut mailbox = Mailbox::new();
    let (mut client, mut worker) = mailbox.split(END);
    thread::scope(|scope| {
        scope.spawn(move || {
            let mut decoder = Echo { next: 0, end: END };
            loop {
                let status = worker.poll(&mut decoder);
                if status.is_terminal() {
                    assert_eq!(status, Status::End);
                    return;
                }
                thread::yield_now();
            }
        });
        let mut next = 0;
        loop {
            let status = client.status();
            client.poll_input(|offset, dst| {
                for (i, byte) in dst.iter_mut().enumerate() {
                    *byte = (offset as usize + i) as u8;
                }
                Ok::<_, ()>(dst.len())
            });
            let drained = client.poll_pcm(|pcm| {
                for &frame in pcm {
                    assert_eq!(frame, [next as i32, i32::from(next as u8)]);
                    next += 1;
                }
                true
            });
            if status.is_terminal() && !drained {
                assert_eq!(status, Status::End);
                assert_eq!(next, END);
                break;
            }
            thread::yield_now();
        }
    });
}

#[test]
fn core_b_reset_vectors_point_to_private_stack_and_thumb_entry() {
    use boot::{BootImage, InvalidBootImage};
    assert!(matches!(
        BootImage::new(4, 5, 7, 9, 0),
        Err(InvalidBootImage::Stack)
    ));
    assert!(matches!(
        BootImage::new(8, 6, 7, 9, 0),
        Err(InvalidBootImage::ThumbEntry)
    ));
    let image = BootImage::new(
        0x0100_4000,
        0x0305_0401,
        0x0305_0411,
        0x0305_0421,
        0x0301_0000,
    )
    .unwrap();
    assert_eq!(
        &image.words()[..3],
        &[0x0100_4000, 0x0305_0401, 0x0305_0411]
    );
    assert_eq!(&image.words()[7..11], &[0; 4]);
    assert_eq!(image.words()[255], 0x0305_0411);
    assert_eq!(&image.words()[256..], &[0x0305_0421, 0x0301_0000]);
}

fn run_flac(data: &[u8], mut accept: impl FnMut(&[Stereo]), fragment: usize) -> Status {
    let info = StreamInfo::parse(data).unwrap();
    let size = data.len() as u32;
    let mut mailbox = Mailbox::new();
    let (mut client, mut worker) = mailbox.split(size);
    let mut workspace = Box::new(Workspace::ZERO);
    let mut decoder = flac::NativeFlac::new(info, size, &mut workspace);
    let mut pend = false;
    for _ in 0..data.len().saturating_mul(16).saturating_add(1024) {
        let status = worker.poll(&mut decoder);
        client.poll_input(|offset, dst| {
            pend = !pend;
            if pend {
                return Ok::<_, ()>(0);
            }
            let offset = offset as usize;
            let len = dst.len().min(fragment - offset % fragment);
            dst[..len].copy_from_slice(&data[offset..][..len]);
            Ok(len)
        });
        let drained = client.poll_pcm(|pcm| {
            accept(pcm);
            true
        });
        if status.is_terminal() && !drained {
            return status;
        }
    }
    panic!("decoder stopped making progress");
}

#[test]
fn native_flac_worker_handles_fragmented_metadata_and_validates_pcm() {
    let data = include_bytes!("../../tests/fixtures/stereo-44k1-24.flac");
    for fragment in [3, INPUT_BYTES] {
        let mut i = 0usize;
        assert_eq!(
            run_flac(
                data,
                |pcm| {
                    for &frame in pcm {
                        assert_eq!(
                            frame,
                            [
                                ((17001 - (i % 61) as i32 * 379) << 16) | (((i % 251) as i32) << 8),
                                ((-19003 + (i % 29) as i32 * 557) << 16)
                                    | (((i % 251) as i32) << 8),
                            ]
                        );
                        i += 1;
                    }
                },
                fragment
            ),
            Status::End
        );
        assert_eq!(i, 407);
    }
    let mut corrupt = data.to_vec();
    *corrupt.last_mut().unwrap() ^= 1;
    let mut count = 0;
    assert_eq!(
        run_flac(&corrupt, |pcm| count += pcm.len(), 3),
        Status::DecodeFault
    );
    assert!(count < 407);
}

#[test]
fn native_flac_drains_pcm_while_the_next_mailbox_read_is_pending() {
    let data = include_bytes!("../../tests/fixtures/stereo-44k1-24.flac");
    let size = data.len() as u32;
    let mut mailbox = Mailbox::new();
    let (mut client, mut worker) = mailbox.split(size);
    let mut workspace = Box::new(Workspace::ZERO);
    let mut decoder = flac::NativeFlac::new(StreamInfo::parse(data).unwrap(), size, &mut workspace);
    for header in [4, 42] {
        worker.poll(&mut decoder);
        assert!(client.poll_input(|offset, dst| {
            assert_eq!((offset, dst.len()), (header, 4));
            dst.copy_from_slice(&data[header as usize..][..4]);
            Ok::<_, ()>(4)
        }));
        worker.poll(&mut decoder);
    }

    let first = 86;
    let first_reply = 600; // First frame plus enough decoder lookahead.
    worker.poll(&mut decoder);
    assert!(client.poll_input(|offset, dst| {
        assert_eq!((offset, dst.len()), (first, INPUT_BYTES));
        dst[..first_reply].copy_from_slice(&data[first as usize..][..first_reply]);
        Ok::<_, ()>(first_reply)
    }));

    let tail = first + first_reply as u32;
    let mut count = 0;
    let mut requested_tail = false;
    for _ in 0..128 {
        assert_eq!(worker.poll(&mut decoder), Status::Running);
        assert!(!client.poll_input(|offset, dst| {
            assert_eq!((offset, dst.len()), (tail, (size - tail) as usize));
            requested_tail = true;
            Ok::<_, ()>(0)
        }));
        client.poll_pcm(|pcm| {
            if count == 0 {
                assert!(requested_tail);
            }
            count += pcm.len();
            true
        });
    }
    // With the tail still pending, the first validated FLAC block reached Core A.
    assert_eq!(count, 192);

    // Core A may return fewer bytes than requested, including near EOF.
    let mut next = tail;
    for _ in 0..128 {
        let status = worker.poll(&mut decoder);
        client.poll_input(|offset, dst| {
            assert_eq!((offset, dst.len()), (next, (size - next) as usize));
            let len = dst.len().min(127);
            dst[..len].copy_from_slice(&data[offset as usize..][..len]);
            next += len as u32;
            Ok::<_, ()>(len)
        });
        client.poll_pcm(|pcm| {
            count += pcm.len();
            true
        });
        if status.is_terminal() {
            assert_eq!(status, Status::End);
            assert_eq!(next, size);
            assert_eq!(count, 407);
            return;
        }
    }
    panic!("decoder stopped making progress");
}

#[test]
#[ignore = "requires target/hires originals and the flac CLI"]
fn real_high_rate_flac_mailbox_matches_reference_decoder() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/hires");
    for rate in [88_200, 96_000] {
        let path = root.join(std::format!("{rate}.flac"));
        let data = std::fs::read(&path).unwrap();
        let info = StreamInfo::parse(&data).unwrap();
        assert_eq!((info.rate, info.bits_per_sample()), (rate, 24));
        let mut oracle = Command::new("flac")
            .args([
                "-dcs",
                "--force-raw-format",
                "--endian=little",
                "--sign=signed",
            ])
            .arg(path)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut raw = std::io::BufReader::new(oracle.stdout.take().unwrap());
        let mut bytes = [0; PCM_FRAMES * 6];
        let mut count = 0;
        assert_eq!(
            run_flac(
                &data,
                |pcm| {
                    raw.read_exact(&mut bytes[..pcm.len() * 6]).unwrap();
                    for (actual, pair) in pcm.iter().zip(bytes.chunks_exact(6)) {
                        let expected = [
                            i32::from_le_bytes([0, pair[0], pair[1], pair[2]]),
                            i32::from_le_bytes([0, pair[3], pair[4], pair[5]]),
                        ];
                        assert_eq!(*actual, expected, "{rate} Hz, sample {count}");
                        count += 1;
                    }
                },
                512
            ),
            Status::End
        );
        assert_eq!(Some(count), info.source_frames());
        assert_eq!(raw.read(&mut bytes).unwrap(), 0);
        assert!(oracle.wait().unwrap().success());
    }
}
