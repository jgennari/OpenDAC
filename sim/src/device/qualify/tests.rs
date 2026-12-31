use super::*;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

struct Fake {
    requests: RefCell<Vec<Report>>,
    replies: RefCell<VecDeque<Result<Report, &'static str>>>,
    fail_write: bool,
}

impl Transport for &Fake {
    fn set_report(&self, request: &Report) -> Result<(), &'static str> {
        self.requests.borrow_mut().push(*request);
        if self.fail_write {
            return Err("test USB write failed");
        }
        Ok(())
    }

    fn get_report(&self) -> Result<Report, &'static str> {
        self.replies
            .borrow_mut()
            .pop_front()
            .expect("unexpected GET")
    }
}

fn packet(opcode: u8, seq: u16, payload: &[u8]) -> Report {
    let mut report = [0; 64];
    let [lo, hi] = seq.to_le_bytes();
    report[..4].copy_from_slice(&[1, opcode, lo, hi]);
    report[4..4 + payload.len()].copy_from_slice(payload);
    report
}

fn full_capture(active: bool, prf_supported: bool, peq_supported: bool) {
    let phase = if active { 2 } else { 4 };
    let mut native = packet(0x94, 6, b"NTV1");
    native[8..12].copy_from_slice(&u32::to_le_bytes(phase));
    let mut stacks = packet(0x91, 9, b"SD01");
    stacks[56..].copy_from_slice(&[112, 0, 0, 0, 8, 18, 0, 0]);
    let mut metrics = packet(0xa1, 7, b"PRF1");
    for (bytes, value) in metrics[8..24]
        .chunks_exact_mut(4)
        .zip([175u32, 2_000, u32::MAX, 1])
    {
        bytes.copy_from_slice(&value.to_le_bytes());
    }
    let mut peq = packet(0xa5, 8, b"PEQ1");
    peq[8..12].copy_from_slice(&48_000u32.to_le_bytes());
    peq[12..24].copy_from_slice(&[3, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0]);
    peq[24..28].copy_from_slice(&0xfffa_0001u32.to_le_bytes());
    let mut replies = vec![
        packet(0x84, 1, &[10]),
        packet(0x9a, 2, &[]),
        packet(0x9c, 3, b"PWR1"),
        packet(0x95, 4, b"NTC1\x02"),
        packet(0x94, 5, b"NTV1\x02"),
        native,
        if prf_supported {
            metrics
        } else {
            packet(0xff, 7, &[])
        },
        if peq_supported {
            peq
        } else {
            packet(0xff, 8, &[])
        },
    ];
    let mut requests = vec![
        packet(0x04, 1, &[]),
        packet(0x1a, 2, &[]),
        packet(0x1c, 3, &[]),
        packet(0x15, 4, &[0xff]),
        packet(0x14, 5, &[]),
        packet(0x14, 6, &[]),
        packet(0x21, 7, &[]),
        packet(0x25, 8, &[]),
    ];
    if !active {
        requests.push(packet(0x11, 9, &[1]));
        replies.push(stacks);
    }
    let seq = if active { 9 } else { 10 };
    requests.extend([
        packet(0x04, seq, &[]),
        packet(0x1a, seq + 1, &[]),
        packet(0x1c, seq + 2, &[]),
    ]);
    replies.extend([
        packet(0x84, seq, &[30]),
        packet(0x9a, seq + 1, &[]),
        packet(0x9c, seq + 2, b"PWR1"),
    ]);
    let mut reads: VecDeque<_> = replies.iter().copied().map(Ok).collect();
    // A stale GET is retried without sending another request.
    reads.insert(5, Ok(replies[4]));
    let fake = Fake {
        requests: RefCell::default(),
        replies: RefCell::new(reads),
        fail_write: false,
    };
    let mut trace = Vec::new();
    let more = Cell::new(true);
    capture(&mut Session::new(&fake, 1), &mut trace, || {
        assert_eq!(fake.requests.borrow().len(), 4);
        || more.replace(false)
    })
    .unwrap();
    assert_eq!(*fake.requests.borrow(), requests);
    assert!(fake.replies.borrow().is_empty());

    let trace = std::str::from_utf8(&trace).unwrap();
    assert!(trace.ends_with('\n'));
    let mut last = 0;
    let actual: Vec<Report> = trace
        .lines()
        .map(|line| {
            let (time, hex) = line.split_once(' ').unwrap();
            assert!(!time.is_empty() && time.bytes().all(|byte| byte.is_ascii_digit()));
            let time: u64 = time.parse().unwrap();
            assert!(time >= last);
            last = time;
            assert_eq!(hex.len(), 128);
            std::array::from_fn(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap())
        })
        .collect();
    if !prf_supported {
        replies.remove(6);
    }
    assert_eq!(actual, replies);
}

#[test]
fn qualify_preserves_full_trace_and_uses_read_only_selectors() {
    full_capture(false, true, true);
}

#[test]
fn qualify_allows_only_the_prf1_sequence_gap_and_skips_stacks_while_playing() {
    full_capture(true, false, false);
    full_capture(false, false, false);
    full_capture(false, true, false);
}

#[test]
fn qualify_aborts_on_usb_errors_and_invalid_required_replies() {
    for (fail_write, reads, expected_error) in [
        (true, vec![], "test USB write failed"),
        (
            false,
            vec![Err("test USB read failed")],
            "test USB read failed",
        ),
        (
            false,
            vec![Ok(packet(0xff, 1, &[])); 3],
            "invalid USB reply",
        ),
        (
            false,
            vec![Ok(packet(0x84, 0, &[])); 3],
            "invalid USB reply",
        ),
    ] {
        let fake = Fake {
            requests: RefCell::default(),
            replies: RefCell::new(reads.into()),
            fail_write,
        };
        let mut trace = Vec::new();
        let err = capture(&mut Session::new(&fake, 1), &mut trace, || {
            || panic!("sampling after failed baseline")
        })
        .unwrap_err();
        assert!(err.to_string().contains(expected_error));
        assert!(trace.is_empty());
        assert_eq!(*fake.requests.borrow(), [packet(0x04, 1, &[])]);
        assert!(fake.replies.borrow().is_empty());
    }
}

#[test]
fn qualify_rejects_bad_prf1_replies_and_propagates_prf1_usb_failure() {
    for response in [
        Ok(packet(0xa1, 6, b"bad!")),
        Ok(packet(0xff, 5, &[])),
        Ok(packet(0xff, 6, &[1])),
        Err("test PRF1 USB failure"),
    ] {
        let mut reads = VecDeque::from([
            Ok(packet(0x84, 1, &[])),
            Ok(packet(0x9a, 2, &[])),
            Ok(packet(0x9c, 3, b"PWR1")),
            Ok(packet(0x95, 4, b"NTC1")),
            Ok(packet(0x94, 5, b"NTV1")),
            response,
        ]);
        if response.is_ok() {
            reads.extend([response; 2]);
        }
        let fake = Fake {
            requests: RefCell::default(),
            replies: RefCell::new(reads),
            fail_write: false,
        };
        let mut trace = Vec::new();
        let err = capture(&mut Session::new(&fake, 1), &mut trace, || || false).unwrap_err();
        assert!(err.to_string().starts_with("request 0x21: "));
        assert_eq!(std::str::from_utf8(&trace).unwrap().lines().count(), 5);
        assert_eq!(fake.requests.borrow().len(), 6);
        assert!(fake.replies.borrow().is_empty());
    }
}

#[test]
fn qualify_peq_query_rejects_malformed_and_stale_replies() {
    assert_eq!(
        Query::Peq.decode(&packet(0xff, 9, &[]), 9),
        Some(Some(packet(0xff, 9, &[]))),
    );
    for response in [
        packet(0xff, 9, &[1]),
        packet(0xff, 8, &[]),
        packet(0xa5, 8, b"PEQ1"),
        packet(0xa5, 9, b"PEQ2"),
    ] {
        assert!(Query::Peq.decode(&response, 9).is_none());
    }
}
