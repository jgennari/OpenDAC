use super::*;
use crate::sd::BatchReader;

fn poll_to_end(card: &mut BatchReader<Fake>, data: &mut [[u8; 512]]) -> Result<(), Error> {
    for _ in 0..10_000 {
        let words = card.card.host.regs.words;
        let writes = card.card.host.regs.writes.len();
        let result = card.poll_read_batch(data);
        let fifo_words = card.card.host.regs.words.saturating_sub(words);
        let requests = card.card.host.regs.writes[writes..]
            .iter()
            .filter(|&&(reg, _)| reg == CMD)
            .count();
        assert!(fifo_words <= 16);
        assert!(requests <= 1);
        assert!(requests == 0 || fifo_words == 0);
        if result?.is_ready() {
            return Ok(());
        }
    }
    panic!("poll batch did not finish");
}

fn assert_retired(mut card: BatchReader<Fake>) {
    assert_eq!(card.card.sectors(), 0);
    assert_eq!(card.card.cache_id(), None);
    assert_eq!(card.begin_read_batch(0, 1), Err(Error::Invalidated));
    assert_eq!(card.cancel_read_batch(), Ok(()));
    assert!(!card.card.host.retirement_failed());
    assert_eq!(card.card.host.regs.reset, 2);
    assert_eq!(card.card.host.regs.card_gate, 0x100);
}

#[test]
fn matches_sync_bytes_and_commands_for_every_bank_size() {
    let mut expected = [[0; 512]; 32];
    let mut bank = [[0xff; 512]; 32];
    for count in 1..=32 {
        let words = count as u32 * 128;
        let mut sync = ready(words, 0);
        let mut coop = BatchReader::new(ready(words, 0));
        let lba = coop.card.sectors() - count as u64;
        for card in [&mut sync, &mut coop.card] {
            card.host.regs.now = u32::MAX - 20;
            card.host.regs.tick_us = Some(5);
            card.host.regs.wide_fifo = true;
        }
        sync.read_batch(lba, &mut expected[..count]).unwrap();
        coop.begin_read_batch(lba, count).unwrap();
        poll_to_end(&mut coop, &mut bank[..count]).unwrap();
        assert_eq!(bank[..count], expected[..count]);
        assert_eq!(coop.card.host.regs.writes, sync.host.regs.writes);
        assert_eq!(
            coop.poll_read_batch(&mut bank[..count]),
            Err(Error::Invalidated)
        );
        coop.card_mut()
            .unwrap()
            .read_batch(lba, &mut bank[..count])
            .unwrap();
    }
}

#[test]
fn validates_requests_and_yields_when_fifo_cannot_refill() {
    let mut card = BatchReader::new(ready(256, 0));
    let before = commands(&card.card);
    let mut bank = [[0xff; 512]; 2];
    for len in [0, 33] {
        assert_eq!(card.begin_read_batch(0, len), Err(Error::BadLength));
    }
    for (lba, len) in [
        (card.card.sectors() - 1, 2),
        (card.card.sectors(), 1),
        (u64::MAX, 2),
    ] {
        assert_eq!(card.begin_read_batch(lba, len), Err(Error::OutOfRange));
    }

    card.card.host.regs.tick_us = Some(5);
    card.card.host.regs.refill_delay_us = 50;
    card.begin_read_batch(5, 2).unwrap();
    assert_eq!(commands(&card.card), before);
    assert_eq!(card.begin_read_batch(7, 1), Err(Error::BatchInProgress));
    assert_eq!(card.card_mut().err(), Some(Error::BatchInProgress));
    for _ in 0..3 {
        assert_eq!(card.poll_read_batch(&mut bank), Ok(Poll::Pending));
    }
    assert_eq!(card.card.host.regs.words, 16);
    assert_eq!(card.poll_read_batch(&mut bank), Ok(Poll::Pending));
    assert_eq!(card.card.host.regs.words, 16);
    assert_eq!(&bank[0][64..], &[0xff; 448]);
    poll_to_end(&mut card, &mut bank).unwrap();
    assert!(commands(&card.card).ends_with(&[18, 12, 13]));
    assert_eq!(card.cancel_read_batch(), Ok(()));
    assert_ne!(card.card.sectors(), 0);
}

#[test]
fn reset_cancels_at_each_command_and_data_boundary() {
    // With 256 FIFO words, call 19 observes DTO, 20 launches CMD12,
    // 21 accepts R1b, and 25 launches CMD13 after three busy samples.
    for steps in [0, 1, 2, 3, 18, 19, 20, 21, 22, 25] {
        let mut card = BatchReader::new(ready(256, 0));
        let mut bank = [[0; 512]; 2];
        card.begin_read_batch(0, 2).unwrap();
        for _ in 0..steps {
            assert_eq!(card.poll_read_batch(&mut bank), Ok(Poll::Pending));
        }
        let before = commands(&card.card);
        card.cancel_read_batch().unwrap();
        assert_eq!(commands(&card.card), before);
        assert_eq!(card.poll_read_batch(&mut bank), Err(Error::Invalidated));
        assert_retired(card);
    }
}

#[test]
fn extracting_host_retires_an_unfinished_batch() {
    let mut card = BatchReader::new(ready(256, 0));
    card.begin_read_batch(0, 2).unwrap();
    assert_eq!(card.poll_read_batch(&mut [[0; 512]; 2]), Ok(Poll::Pending));
    let mut host = card.into_host();
    assert!(!host.powered);
    assert_eq!(host.power_off_checked(), Ok(()));
}

#[test]
fn invalidation_preserves_failed_retirement_readback() {
    for lose_reset in [false, true] {
        let mut card = BatchReader::new(ready(128, 0));
        let mut bank = [[0; 512]; 1];
        card.begin_read_batch(0, 1).unwrap();
        assert_eq!(card.poll_read_batch(&mut bank), Ok(Poll::Pending));
        card.card.host.regs.lose_reset = lose_reset;
        card.card.host.regs.lose_gate = !lose_reset;
        if lose_reset {
            assert_eq!(card.cancel_read_batch(), Err(Error::Invalidated));
        } else {
            card.card.host.regs.detect_edge = true;
            assert_eq!(card.poll_read_batch(&mut bank), Err(Error::Removed));
        }
        assert_eq!(card.card.sectors(), 0);
        let mut host = card.into_host();
        assert!(host.retirement_failed());
        assert_eq!(host.power_off_checked(), Err(Error::Invalidated));
    }
}

#[test]
fn rejects_short_extra_crc_removed_and_wrong_length_data() {
    for (length, fault, remove_at, view, error) in [
        (255, 0, None, 2, Error::BadLength),
        (257, 0, None, 2, Error::BadLength),
        (256, 1 << 7, None, 2, Error::Controller(1 << 7)),
        (256, 1 << 7, Some(256), 2, Error::Removed),
        (256, 0, None, 1, Error::BadLength),
    ] {
        let mut card = BatchReader::new(ready(length, fault));
        let mut bank = [[0; 512]; 2];
        card.card.host.regs.remove_at = remove_at;
        card.begin_read_batch(0, 2).unwrap();
        assert_eq!(poll_to_end(&mut card, &mut bank[..view]), Err(error));
        assert!(!commands(&card.card).ends_with(&[12, 13]));
        assert_retired(card);
    }
}

#[test]
fn checks_r1_stop_busy_and_post_stop_status() {
    for (stop, stall, remove, error) in [
        (1 << 22, false, false, Error::CardStatus(1 << 22)),
        (0, true, false, Error::Timeout(Phase::Idle)),
        (0, false, true, Error::Removed),
    ] {
        let mut card = BatchReader::new(ready(256, 0));
        let mut bank = [[0; 512]; 2];
        card.card.host.regs.stop_status = stop;
        card.card.host.regs.stop_busy_stall = stall;
        card.card.host.regs.remove_on_stop = remove;
        card.begin_read_batch(0, 2).unwrap();
        assert_eq!(poll_to_end(&mut card, &mut bank), Err(error));
        assert!(commands(&card.card).ends_with(&[18, 12]));
        assert_retired(card);
    }

    for status in [0x700, 0x800, 0x900 | (1 << 22)] {
        let mut card = BatchReader::new(ready(256, 0));
        let mut bank = [[0; 512]; 2];
        card.begin_read_batch(0, 2).unwrap();
        while !commands(&card.card).ends_with(&[18, 12, 13]) {
            assert_eq!(card.poll_read_batch(&mut bank), Ok(Poll::Pending));
        }
        card.card.host.regs.resp[0] = status;
        assert_eq!(
            card.poll_read_batch(&mut bank),
            Err(Error::CardStatus(status))
        );
        assert_retired(card);
    }
}

#[test]
fn deadlines_include_time_between_calls_and_have_a_stopped_clock_bound() {
    for (steps, timeout) in [
        (1, Phase::Response),
        (2, Phase::Data),
        (20, Phase::Response),
        (22, Phase::Idle),
        (25, Phase::Response),
    ] {
        let mut card = BatchReader::new(ready(256, 0));
        let mut bank = [[0; 512]; 2];
        card.begin_read_batch(0, 2).unwrap();
        for _ in 0..steps {
            assert_eq!(card.poll_read_batch(&mut bank), Ok(Poll::Pending));
        }
        card.card.host.regs.now = card.card.host.regs.now.wrapping_add(500_000);
        assert_eq!(
            card.poll_read_batch(&mut bank),
            Err(Error::Timeout(timeout))
        );
        assert_retired(card);
    }

    let mut card = BatchReader::new(ready(128, 0));
    let mut bank = [[0; 512]; 1];
    card.card.polls = 2;
    card.card.host.regs.stuck = true;
    card.card.host.regs.tick_us = Some(0);
    card.begin_read_batch(0, 1).unwrap();
    for _ in 0..2 {
        assert_eq!(card.poll_read_batch(&mut bank), Ok(Poll::Pending));
    }
    assert_eq!(
        card.poll_read_batch(&mut bank),
        Err(Error::Timeout(Phase::Response))
    );
    assert!(card.card.host.retirement_failed());
}
