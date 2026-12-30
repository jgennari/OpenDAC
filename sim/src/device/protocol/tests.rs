use super::*;
use opendac::device_protocol::{FLAG_OLED_HEALTHY, PAGE_COUNT, serve};
use std::cell::{Cell, RefCell};

struct Fake {
    frame: Framebuffer,
    revision: Cell<u32>,
    response: Cell<Report>,
    fixed_response: Option<Report>,
    dma_responses: Option<[Report; 3]>,
    stale: Cell<Option<Report>>,
    fail_read: Cell<bool>,
    reads: Cell<usize>,
    requests: RefCell<Vec<Report>>,
    events: RefCell<Vec<Event>>,
    change_at_page: Cell<Option<u8>>,
    wrong_page: Cell<bool>,
    wrong_loader_ack: Cell<bool>,
    uptime_samples: [u32; 2],
    diagnostics_read: Cell<usize>,
    invalid_reply_sequence: Option<u16>,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            frame: Framebuffer::hello(),
            revision: Cell::new(42),
            response: Cell::new([0; opendac::device_protocol::REPORT_LEN]),
            fixed_response: None,
            dma_responses: None,
            stale: Cell::new(None),
            fail_read: Cell::new(false),
            reads: Cell::new(0),
            requests: RefCell::default(),
            events: RefCell::default(),
            change_at_page: Cell::new(None),
            wrong_page: Cell::new(false),
            wrong_loader_ack: Cell::new(false),
            uptime_samples: [100, 200],
            diagnostics_read: Cell::new(0),
            invalid_reply_sequence: None,
        }
    }
}

impl Transport for &Fake {
    fn set_report(&self, report: &Report) -> Result<(), &'static str> {
        self.requests.borrow_mut().push(*report);
        if let Some(response) = self.fixed_response {
            self.response.set(response);
            return Ok(());
        }
        if let Some(responses) = self.dma_responses {
            self.response
                .set(responses[self.requests.borrow().len() - 1]);
            return Ok(());
        }
        let seq = u16::from_le_bytes([report[2], report[3]]);
        let mut report = *report;
        if self.wrong_loader_ack.get() && report == diagnostic::loader_request(seq) {
            report = diagnostic::request(seq);
        }
        let samples_read = self.diagnostics_read.get();
        let data = Diagnostics {
            uptime_ms: self.uptime_samples[samples_read.min(1)],
            revision: self.revision.get(),
            flags: FLAG_OLED_HEALTHY,
            dac_id: Some([0x43, 0x13, 0x10]),
            ..Diagnostics::default()
        };
        if let Some((mut response, _)) = diagnostic::response(&report, data) {
            self.diagnostics_read.set(samples_read + 1);
            if self.invalid_reply_sequence == Some(seq) {
                response[0] = 2;
            }
            self.response.set(response);
            return Ok(());
        }
        if report == request(seq, Command::Page(report[4])) {
            if self.change_at_page.get() == Some(report[4]) {
                self.revision.set(self.revision.get() + 1);
                self.change_at_page.set(None);
            }
            if self.wrong_page.get() {
                report[4] = (report[4] + 1) % PAGE_COUNT;
            }
        }
        let (mut response, event) =
            serve(&report, &self.frame, self.revision.get(), FLAG_OLED_HEALTHY);
        if self.invalid_reply_sequence == Some(seq) {
            response[0] = 2;
        }
        self.response.set(response);
        self.events.borrow_mut().extend(event);
        Ok(())
    }

    fn get_report(&self) -> Result<Report, &'static str> {
        self.reads.set(self.reads.get() + 1);
        if self.fail_read.get() {
            return Err("USB read failed");
        }
        Ok(self.stale.take().unwrap_or_else(|| self.response.get()))
    }
}

fn size_reply() -> Report {
    let mut response = [0; REPORT_LEN];
    response[..20].copy_from_slice(&[
        1, 0x8c, 0x34, 0x12, b'R', b'X', b'6', b'4', 0x78, 0x56, 0x34, 0x12, 0x01, 0x00, 0x00,
        0x80, 0xfe, 0xff, 0xff, 0xff,
    ]);
    response
}

#[test]
fn device_size_sends_one_zero_padded_request_and_prints_unsigned_values() {
    let device = Fake {
        fixed_response: Some(size_reply()),
        ..Fake::default()
    };
    assert_eq!(
        Session::new(&device, 0x1234).size().unwrap().json(),
        r#"{"checksum":305419896,"code":2147483649,"ram":4294967294}"#
    );
    let mut expected = [0; REPORT_LEN];
    expected[..4].copy_from_slice(&[1, 0x0c, 0x34, 0x12]);
    assert_eq!(*device.requests.borrow(), [expected]);
    assert_eq!(device.reads.get(), 1);
}

#[test]
fn device_size_rejects_invalid_header_magic_and_padding_without_resending() {
    for offset in (0..8).chain([20, REPORT_LEN - 1]) {
        let mut response = size_reply();
        response[offset] ^= 1;
        let device = Fake {
            fixed_response: Some(response),
            ..Fake::default()
        };
        assert_eq!(
            Session::new(&device, 0x1234).size(),
            Err("OpenDAC Nano sent an invalid USB reply"),
            "accepted invalid byte at offset {offset}"
        );
        assert_eq!(device.requests.borrow().len(), 1);
    }
}

fn dma_replies(sequence: u16) -> [Report; 3] {
    let mut page0 = [0; REPORT_LEN];
    let [lo, hi] = sequence.to_le_bytes();
    page0[..8].copy_from_slice(&[1, 0x90, lo, hi, b'D', b'M', b'A', b'1']);
    for (bytes, word) in page0[12..].chunks_exact_mut(4).zip(1u32..=13) {
        bytes.copy_from_slice(&word.to_le_bytes());
    }

    let mut page1 = [0; REPORT_LEN];
    let [lo, hi] = sequence.wrapping_add(1).to_le_bytes();
    page1[..12].copy_from_slice(&[1, 0x90, lo, hi, b'D', b'M', b'A', b'1', 1, 0, 0, 0]);
    for (bytes, word) in page1[12..].chunks_exact_mut(4).zip(14u32..=26) {
        bytes.copy_from_slice(&word.to_le_bytes());
    }
    page1[12..16].copy_from_slice(&0x12345678u32.to_le_bytes());
    page1[60..64].copy_from_slice(&u32::MAX.to_le_bytes());
    let mut page2 = [0; REPORT_LEN];
    let [lo, hi] = sequence.wrapping_add(2).to_le_bytes();
    page2[..12].copy_from_slice(&[1, 0x90, lo, hi, b'D', b'M', b'A', b'1', 2, 0, 0, 0]);
    for (bytes, word) in page2[12..24].chunks_exact_mut(4).zip(27u32..=29) {
        bytes.copy_from_slice(&word.to_le_bytes());
    }
    [page0, page1, page2]
}

#[test]
fn device_dma_requests_all_pages_and_prints_ordered_unsigned_fields() {
    let device = Fake {
        dma_responses: Some(dma_replies(u16::MAX)),
        ..Fake::default()
    };
    let mut session = Session::new(&device, u16::MAX);
    assert_eq!(
        session.dma_snapshot().unwrap().json(),
        concat!(
            r#"{"gate1":1,"gate7":2,"gate8":3,"reset0":4,"reset1":5,"iser":6,"ispr":7,"iabr":8,"icsr":9,"#,
            r#""dmacr":10,"intcr":11,"intsr":12,"xfer":13,"cfg":305419896,"chen":15,"raw_tfr":16,"#,
            r#""raw_block":17,"raw_src":18,"raw_dst":19,"raw_err":20,"mask_tfr":21,"mask_block":22,"#,
            r#""mask_src":23,"mask_dst":24,"mask_err":25,"status":4294967295,"#,
            r#""iser1":27,"ispr1":28,"iabr1":29}"#,
        )
    );
    let mut expected = [[0; REPORT_LEN]; 3];
    expected[0][..5].copy_from_slice(&[1, 16, 0xff, 0xff, 0]);
    expected[1][..5].copy_from_slice(&[1, 16, 0, 0, 1]);
    expected[2][..5].copy_from_slice(&[1, 16, 1, 0, 2]);
    assert_eq!(*device.requests.borrow(), expected);
    assert_eq!(device.reads.get(), 3);
    assert_eq!(session.next_sequence(), 2);
}

#[test]
fn device_dma_rejects_invalid_headers_on_every_page_without_resending() {
    for page in 0..3 {
        for offset in 0..12 {
            let mut replies = dma_replies(0x1234);
            replies[page][offset] ^= 1;
            let device = Fake {
                dma_responses: Some(replies),
                ..Fake::default()
            };
            assert_eq!(
                Session::new(&device, 0x1234).dma_snapshot(),
                Err("OpenDAC Nano sent an invalid USB reply"),
                "accepted invalid byte at page {page}, offset {offset}"
            );
            assert_eq!(device.requests.borrow().len(), page + 1);
            assert_eq!(device.reads.get(), page + 3);
        }
    }
}

#[test]
fn device_dma_rejects_nonzero_reserved_words_on_page_two() {
    for offset in (24..REPORT_LEN).step_by(4) {
        let mut replies = dma_replies(1);
        replies[2][offset + 3] = 0x80;
        let device = Fake {
            dma_responses: Some(replies),
            ..Fake::default()
        };
        assert_eq!(
            Session::new(&device, 1).dma_snapshot(),
            Err("OpenDAC Nano sent an invalid USB reply"),
            "accepted nonzero reserved word at offset {offset}"
        );
        assert_eq!(device.requests.borrow().len(), 3);
        assert_eq!(device.reads.get(), 5);
    }
}

#[test]
fn device_health_reads_two_diagnostics_and_checksums_every_page() {
    let mut bytes = [0; FRAME_LEN];
    bytes[FRAME_LEN - 1] = 0x80;
    let device = Fake {
        frame: framebuffer(&bytes),
        ..Fake::default()
    };
    let health = Session::new(&device, 1).health().unwrap();
    assert_eq!(
        health.json(),
        r#"{"dac_id":[67,19,16],"checksum":3447181125,"flags":1,"uptime_ms":200}"#
    );
    let requests = device.requests.borrow();
    assert_eq!(requests.len(), usize::from(PAGE_COUNT) + 3);
    assert_eq!(requests[0], diagnostic::request(1));
    assert_eq!(requests[1], request(2, Command::Status));
    for index in 0..PAGE_COUNT {
        assert_eq!(
            requests[usize::from(index) + 2],
            request(u16::from(index) + 3, Command::Page(index))
        );
    }
    assert_eq!(
        requests.last(),
        Some(&diagnostic::request(u16::from(PAGE_COUNT) + 3))
    );
}

#[test]
fn device_health_rejects_equal_or_decreasing_uptime() {
    for second in [100, 99] {
        let device = Fake {
            uptime_samples: [100, second],
            ..Fake::default()
        };
        assert_eq!(
            Session::new(&device, 1).health(),
            Err("OpenDAC Nano uptime did not increase")
        );
    }
}

#[test]
fn device_health_rejects_invalid_protocol_in_either_diagnostic_or_the_last_page() {
    let last_page = u16::from(PAGE_COUNT) + 2;
    for invalid_seq in [1, last_page, last_page + 1] {
        let device = Fake {
            invalid_reply_sequence: Some(invalid_seq),
            ..Fake::default()
        };
        assert_eq!(
            Session::new(&device, 1).health(),
            Err("OpenDAC Nano sent an invalid USB reply")
        );
        assert_eq!(device.requests.borrow().len(), usize::from(invalid_seq));
    }
}

#[test]
fn device_health_rejects_a_frame_that_changes_during_capture() {
    let device = Fake::default();
    device.change_at_page.set(Some(PAGE_COUNT - 1));
    assert_eq!(
        Session::new(&device, 1).health(),
        Err("OpenDAC Nano display changed during the health check")
    );
}

#[test]
fn loader_sends_one_reset_request_after_a_valid_status_handshake() {
    let device = Fake::default();
    let mut session = Session::new(&device, 7);
    assert_eq!(session.loader(), Ok(()));
    assert_eq!(
        *device.requests.borrow(),
        [diagnostic::request(7), diagnostic::loader_request(8)]
    );
}

#[test]
fn loader_does_not_send_a_reset_without_a_status_handshake() {
    let device = Fake::default();
    device.fail_read.set(true);
    let mut session = Session::new(&device, 7);
    assert_eq!(session.loader(), Err("USB read failed"));
    assert_eq!(*device.requests.borrow(), [diagnostic::request(7)]);
}

#[test]
fn loader_rejects_a_status_payload_in_place_of_reset_acknowledgement() {
    let device = Fake::default();
    device.wrong_loader_ack.set(true);
    let mut session = Session::new(&device, 7);
    assert_eq!(
        session.loader(),
        Err("OpenDAC Nano did not acknowledge the loader request")
    );
    assert_eq!(device.requests.borrow().len(), 2);
}

#[test]
fn reads_a_complete_frame_and_only_reloads_pages_when_the_revision_changes() {
    let device = Fake::default();
    let mut session = Session::new(&device, u16::MAX);
    assert_eq!(
        session.refresh(),
        Ok((FLAG_OLED_HEALTHY, Some(device.frame.clone())))
    );
    assert_eq!(session.refresh(), Ok((FLAG_OLED_HEALTHY, None)));
    let requests = device.requests.borrow();
    assert_eq!(requests[0], request(u16::MAX, Command::Status));
    for index in 0..PAGE_COUNT {
        assert_eq!(
            requests[usize::from(index) + 1],
            request(u16::from(index), Command::Page(index))
        );
    }
    assert_eq!(
        requests.last(),
        Some(&request(u16::from(PAGE_COUNT), Command::Status))
    );
    assert_eq!(session.next_sequence(), u16::from(PAGE_COUNT) + 1);
}

#[test]
fn discards_a_frame_that_changes_mid_read_and_accepts_the_next_complete_revision() {
    let device = Fake::default();
    device.change_at_page.set(Some(7));
    let mut session = Session::new(&device, 1);
    assert_eq!(session.refresh(), Ok((FLAG_OLED_HEALTHY, None)));
    assert_eq!(
        session.refresh(),
        Ok((FLAG_OLED_HEALTHY, Some(device.frame.clone())))
    );
}

#[test]
fn rejects_a_reply_for_the_wrong_page_even_with_the_right_sequence() {
    let device = Fake::default();
    device.wrong_page.set(true);
    assert_eq!(
        Session::new(&device, 1).refresh(),
        Err("OpenDAC Nano sent an invalid display page")
    );
}

#[test]
fn rejects_stale_acknowledgement_without_resending_the_input() {
    let device = Fake::default();
    let stale = serve(
        &request(1, Command::Input(Event::Play)),
        &device.frame,
        42,
        0,
    )
    .0;
    device.stale.set(Some(stale));
    let mut session = Session::new(&device, 2);
    assert_eq!(session.input(Event::Play), Ok(()));
    assert_eq!(device.reads.get(), 2);
    assert_eq!(
        *device.requests.borrow(),
        [request(2, Command::Input(Event::Play))]
    );
    assert_eq!(*device.events.borrow(), [Event::Play]);
}

#[test]
fn does_not_replay_an_input_when_reading_the_acknowledgement_fails() {
    let device = Fake::default();
    device.fail_read.set(true);
    let mut session = Session::new(&device, 1);
    assert_eq!(session.input(Event::Back), Err("USB read failed"));
    assert_eq!(*device.events.borrow(), [Event::Back]);
    assert_eq!(device.requests.borrow().len(), 1);
    assert_eq!(session.next_sequence(), 2);
}

fn dac_reply() -> Report {
    let mut response = [0; REPORT_LEN];
    response[..8].copy_from_slice(b"\x01\xa4\x35\x12DAC1");
    for (index, bytes) in response[8..].chunks_exact_mut(4).enumerate() {
        bytes.copy_from_slice(&(0x8000_0000 + index as u32).to_le_bytes());
    }
    response
}

#[test]
fn dac_snapshot_verifies_control_and_reads_the_fourteen_words_in_wire_order() {
    let diag = diagnostic::response(
        &diagnostic::request(0x1234),
        Diagnostics {
            uptime_ms: 900,
            ..Diagnostics::default()
        },
    )
    .unwrap()
    .0;
    let device = Fake {
        dma_responses: Some([diag, dac_reply(), [0; REPORT_LEN]]),
        ..Fake::default()
    };
    let data = Session::new(&device, 0x1234).dac_snapshot().unwrap();
    assert_eq!(data.uptime_ms, 900);
    assert_eq!(
        data.counters,
        std::array::from_fn(|i| 0x8000_0000 + i as u32)
    );
    let mut expected = [0; REPORT_LEN];
    expected[..4].copy_from_slice(&[1, 0x24, 0x35, 0x12]);
    assert_eq!(
        *device.requests.borrow(),
        [diagnostic::request(0x1234), expected]
    );
}

#[test]
fn dac_snapshot_rejects_bad_control_or_dac_headers_without_resending() {
    let diag = diagnostic::response(&diagnostic::request(0x1234), Diagnostics::default())
        .unwrap()
        .0;
    for bad_byte in [0, 1, 2, 3, 4] {
        let mut bad = dac_reply();
        bad[bad_byte] ^= 1;
        let device = Fake {
            dma_responses: Some([diag, bad, [0; REPORT_LEN]]),
            ..Fake::default()
        };
        assert!(Session::new(&device, 0x1234).dac_snapshot().is_err());
        assert_eq!(device.requests.borrow().len(), 2);
    }
    let device = Fake {
        fixed_response: Some(dac_reply()),
        ..Fake::default()
    };
    assert!(Session::new(&device, 0x1234).dac_snapshot().is_err());
    assert_eq!(*device.requests.borrow(), [diagnostic::request(0x1234)]);
}
