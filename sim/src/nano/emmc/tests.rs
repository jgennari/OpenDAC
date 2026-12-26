use super::*;
use crate::nano::{Nano, bus::Board};
use opendac::nano_layout::{RX_BASE, STACK_TOP, VECTORS_BYTES};
use opendac_thumb::Bus;

fn nano() -> Nano {
    let mut rx = vec![0; VECTORS_BYTES as usize + 2];
    for (index, vector) in rx[..VECTORS_BYTES as usize].chunks_exact_mut(4).enumerate() {
        let value = match index {
            0 => STACK_TOP,
            7 | 8 | 9 | 10 | 13 => 0,
            _ => (RX_BASE + VECTORS_BYTES) | 1,
        };
        vector.copy_from_slice(&value.to_le_bytes());
    }
    Nano::load(&rx).unwrap()
}

fn read(board: &mut Board, register: u32) -> u32 {
    board.read(BASE + register, 4).unwrap()
}

fn write(board: &mut Board, register: u32, value: u32) {
    board.write(BASE + register, 4, value).unwrap();
}

fn command(board: &mut Board, index: u32, argument: u32, mode: u32, result: u32) -> u32 {
    write(board, RINTSTS, 0xffff);
    write(board, CMDARG, argument);
    write(board, CMD, START | mode | index);
    assert_eq!(read(board, CMD) & START, 0);
    assert_eq!(read(board, RINTSTS), result);
    write(board, RINTSTS, DONE);
    read(board, RESP0)
}

fn identify(board: &mut Board) {
    assert_eq!(read(board, STATUS), EMPTY);
    write(board, PWREN, 1);
    write(board, CTRL, 7);
    assert_eq!(read(board, CTRL), 0);
    write(board, CLKENA, 1);
    write(board, CMD, START | CLOCK_UPDATE);
    assert_eq!(read(board, CMD) & START, 0);
    assert_eq!(read(board, RINTSTS), 0);

    command(board, 0, 0, 0, DONE);
    command(board, 8, 0x1aa, 0, TIMEOUT);
    write(board, RINTSTS, DONE);
    assert_eq!(read(board, RINTSTS), TIMEOUT);
    command(board, 55, 0, 0, TIMEOUT);
    assert_eq!(command(board, 1, 0x40ff_8000, 0, DONE), 0xc0ff_8000);
    command(board, 2, 0, 0, DONE);
    command(board, 3, RCA, 0, DONE);
    command(board, 9, RCA, 0, DONE);
    assert_eq!(read(board, RESP0) & 0x3000, 0);
    command(board, 7, RCA, 0, DONE);
    write(board, BLKSIZ, 512);
    write(board, BYTCNT, 512);
}

fn receive(board: &mut Board, index: u32, lba: u32) -> Sector {
    assert_eq!(command(board, index, lba, DATA, DONE), READY_TRAN);
    let mut sector = [0; SECTOR_BYTES];
    for burst in sector.chunks_exact_mut(128) {
        let status = read(board, STATUS);
        assert_eq!(status & EMPTY, 0);
        assert_eq!((status >> 17) & 0x1fff, 32);
        assert_eq!(read(board, RINTSTS), 0);
        for word in burst.chunks_exact_mut(4) {
            word.copy_from_slice(&read(board, FIFO).to_le_bytes());
        }
    }
    assert_eq!(read(board, STATUS), EMPTY);
    assert_eq!(read(board, RINTSTS), TRANSFER);
    write(board, RINTSTS, TRANSFER);
    assert_eq!(read(board, RINTSTS), 0);
    sector
}

#[test]
fn fixture_is_opt_in_and_matches_checked_geometry() {
    let mut nano = nano();
    assert_eq!(read(&mut nano.board, STATUS), 0);
    assert!(nano.board.read(BASE + CMD, 4).is_err());
    assert!(nano.board.write(BASE + CMD, 4, START).is_err());
    assert!(nano.take_emmc().is_none());

    let image = EmmcImage::formatted();
    assert_eq!(image.sectors.len(), 7);
    assert!(image.read_sector(SECTORS).is_none());
    nano.attach_emmc(image);
    let board = &mut nano.board;
    identify(board);
    let config = receive(board, 8, 0);
    assert_eq!(config[212..216], SECTORS.to_le_bytes());
    assert_eq!([config[33], config[61], config[179]], [0; 3]);

    let mbr = receive(board, 17, 471_040);
    assert_eq!(mbr[446], 0);
    assert_eq!(mbr[450], 0x0c);
    assert_eq!(mbr[454..458], 64u32.to_le_bytes());
    assert_eq!(mbr[458..462], 511_936u32.to_le_bytes());
    assert_eq!(mbr[462..510], [0; 48]);
    assert_eq!(mbr[510..], [0x55, 0xaa]);
    assert_eq!(receive(board, 17, 462_848), [0; 512]);

    let boot = receive(board, 17, 471_104);
    assert_eq!(boot, receive(board, 17, 471_110));
    assert_eq!(boot[11..17], [0, 2, 1, 64, 1, 2]);
    assert_eq!(boot[28..32], 64u32.to_le_bytes());
    assert_eq!(boot[32..36], 511_936u32.to_le_bytes());
    assert_eq!(boot[36..40], 3936u32.to_le_bytes());
    assert_eq!(boot[44..48], 2u32.to_le_bytes());
    assert_eq!(boot[50..52], [6, 0]);
    assert_eq!(&boot[82..90], b"FAT32   ");
    assert_eq!(boot[510..], [0x55, 0xaa]);
    let fat = receive(board, 17, 471_424);
    assert_eq!(fat, receive(board, 17, 475_360));
    assert_eq!(fat[8..12], 0x0fff_ffffu32.to_le_bytes());
    assert_eq!(receive(board, 17, 479_296), [0; 512]);
    assert_eq!(nano.sd_reads(), 0);
}

#[test]
fn complete_fifo_write_survives_a_fresh_nano() {
    let mut first = nano();
    first.attach_emmc(EmmcImage::formatted());
    let board = &mut first.board;
    identify(board);

    const LBA: u32 = 983_039;
    command(board, 17, SECTORS, DATA, DATA_ERROR);
    command(board, 24, LBA, DATA, DATA_ERROR);
    write(board, BYTCNT, 508);
    command(board, 24, LBA, DATA | WRITE, DATA_ERROR);
    write(board, BYTCNT, 512);
    command(board, 24, LBA, DATA | WRITE, DONE);
    let mut expected = [0; SECTOR_BYTES];
    for (index, bytes) in expected.chunks_exact_mut(4).enumerate() {
        assert_eq!(read(board, RINTSTS) & TRANSFER, 0);
        assert_eq!(read(board, STATUS) & FULL, 0);
        let word = 0x1234_abcd ^ index as u32;
        bytes.copy_from_slice(&word.to_le_bytes());
        write(board, FIFO, word);
    }
    assert_eq!(read(board, STATUS), EMPTY);
    assert_eq!(read(board, RINTSTS), TRANSFER);
    assert_eq!(command(board, 13, RCA, 0, DONE), READY_TRAN);

    for lba in [LBA - 1, LBA] {
        command(board, 24, lba, DATA | WRITE, DONE);
        write(board, FIFO, 0xffff_ffff);
        write(board, CTRL, 7);
        identify(board);
    }
    command(board, 24, LBA, DATA | WRITE, DONE);
    write(board, FIFO, 0xffff_ffff);
    let image = first.take_emmc().unwrap();
    assert_eq!(read(&mut first.board, STATUS), 0);
    assert_eq!(image.read_sector(LBA), Some(expected));

    let mut second = nano();
    second.attach_emmc(image);
    identify(&mut second.board);
    assert_eq!(receive(&mut second.board, 17, LBA), expected);
    assert_eq!(receive(&mut second.board, 17, LBA - 1), [0; 512]);
    assert_eq!(second.take_emmc().unwrap().sectors.len(), 8);
}

#[test]
fn multi_block_requires_a_bounded_range_and_stop() {
    let mut nano = nano();
    nano.attach_emmc(EmmcImage::formatted());
    let b = &mut nano.board;
    identify(b);
    write(b, BYTCNT, 4096);
    for start in [USER_START - 1, SECTORS - 7, u32::MAX] {
        command(b, 25, start, DATA | WRITE, DATA_ERROR);
    }
    command(b, 25, SECTORS - 8, DATA | WRITE, DONE);
    for i in 0..1024 {
        write(b, FIFO, i);
    }
    assert_eq!(read(b, RINTSTS), TRANSFER);
    command(b, 13, RCA, 0, DATA_ERROR);
    command(b, 12, 0, 1 << 13, DATA_ERROR);
    command(b, 12, 0, 1 << 14, DONE);
    command(b, 18, SECTORS - 8, DATA, DONE);
    for i in 0..1024 {
        assert_eq!(read(b, FIFO), i);
    }
    assert_eq!(read(b, RINTSTS), TRANSFER);
    command(b, 12, 0, 1 << 14, DONE);
    assert_eq!(command(b, 13, RCA, 0, DONE), READY_TRAN);
}

fn identify_sd(board: &mut Board) {
    assert_eq!(read(board, STATUS), EMPTY);
    write(board, PWREN, 1);
    write(board, CLKENA, 1);
    command(board, 0, 0, 0, DONE);
    assert_eq!(command(board, 8, 0x1aa, 0, DONE), 0x1aa);
    command(board, 1, 0x40ff_8000, 0, TIMEOUT);
    command(board, 41, 0x40ff_8000, 0, TIMEOUT);
    assert_eq!(command(board, 55, 0, 0, DONE), 1 << 5);
    assert_eq!(command(board, 41, 0x40ff_8000, 0, DONE), 0x80ff_8000);
    command(board, 2, 0, 0, DONE);
    command(board, 3, RCA, 0, TIMEOUT);
    assert_eq!(command(board, 3, 0, 0, DONE) & 0xffff_0000, SD_RCA);
    let low = command(board, 9, SD_RCA, 0, DONE);
    let middle = read(board, RESP0 + 4);
    let upper = read(board, RESP0 + 8);
    assert_eq!(read(board, RESP0 + 12), 0x32);
    assert_eq!(low & 0x3000, 0);
    let size = ((upper & 1023) << 2) | (middle >> 30);
    let shift = ((middle >> 15) & 7) + 2 + ((upper >> 16) & 15);
    assert_eq!(((size + 1) << shift) / 512, SECTORS);
    command(board, 7, SD_RCA, 0, DONE);
    assert_eq!(read(board, RESP0 + 12), 0);
    command(board, 16, 1024, 0, TIMEOUT);
    assert_eq!(command(board, 16, 512, 0, DONE), READY_TRAN);
    command(board, 13, RCA, 0, TIMEOUT);
    assert_eq!(command(board, 13, SD_RCA, 0, DONE), READY_TRAN);
    write(board, BLKSIZ, 512);
    write(board, BYTCNT, 512);
    command(board, 8, 0, DATA, TIMEOUT);
}

fn sd_busy_then_ready(board: &mut Board) {
    assert_eq!(command(board, 13, SD_RCA, 0, DONE), PROGRAMMING);
    assert_eq!(read(board, STATUS), BUSY | EMPTY);
    assert_eq!(read(board, STATUS), BUSY | EMPTY);
    assert_eq!(read(board, STATUS), EMPTY);
    assert_eq!(command(board, 13, SD_RCA, 0, DONE), READY_TRAN);
}

#[test]
fn internal_sd_single_block_uses_aligned_byte_addresses() {
    let mut nano = nano();
    nano.attach_emmc(EmmcImage::formatted_internal_sd());
    let b = &mut nano.board;
    identify_sd(b);

    let mbr = receive(b, 17, (USER_START - 64) * 512);
    assert_eq!(mbr[510..], [0x55, 0xaa]);
    let last = (SECTORS - 1) * 512;
    for bad in [
        USER_START,
        last + 1,
        SECTORS * 512,
        u32::MAX & !511,
        u32::MAX,
    ] {
        command(b, 17, bad, DATA, DATA_ERROR);
        command(b, 24, bad, DATA | WRITE, DATA_ERROR);
    }
    assert_eq!(read(b, STATUS), EMPTY);
    command(b, 24, last, DATA | WRITE, DONE);
    for word in 0..128 {
        write(b, FIFO, word);
    }
    assert_eq!(read(b, RINTSTS), TRANSFER);
    sd_busy_then_ready(b);
    let sector = receive(b, 17, last);
    for (index, word) in sector.chunks_exact(4).enumerate() {
        assert_eq!(word, (index as u32).to_le_bytes());
    }

    let image = nano.take_emmc().unwrap();
    let mut fresh = self::nano();
    fresh.attach_emmc(image);
    identify_sd(&mut fresh.board);
    assert_eq!(receive(&mut fresh.board, 17, last), sector);
    assert_eq!(receive(&mut fresh.board, 17, last - 512), [0; 512]);
}

#[test]
fn internal_sd_multi_block_requires_explicit_stop() {
    let mut nano = nano();
    nano.attach_emmc(EmmcImage::formatted_internal_sd());
    let b = &mut nano.board;
    identify_sd(b);
    for count in [2, 4, 8] {
        let end = (SECTORS - count) * 512;
        write(b, BYTCNT, count * 512);
        for bad in [(USER_START - 1) * 512, end + 1, end + 512] {
            command(b, 18, bad, DATA, DATA_ERROR);
            command(b, 25, bad, DATA | WRITE, DATA_ERROR);
        }
        command(b, 25, end, DATA | WRITE, DONE);
        for word in 0..count * 128 {
            write(b, FIFO, word);
        }
        assert_eq!(read(b, RINTSTS), TRANSFER);
        assert_eq!(read(b, STATUS), BUSY | EMPTY);
        assert_eq!(command(b, 13, SD_RCA, 0, DONE), RECEIVING);
        command(b, 12, 0, 1 << 13, DATA_ERROR);
        command(b, 12, 1, STOP, DATA_ERROR);
        command(b, 18, end, DATA, DATA_ERROR);
        command(b, 12, 0, STOP, DONE);
        sd_busy_then_ready(b);

        command(b, 18, end, DATA, DONE);
        for word in 0..count * 128 {
            assert_eq!(read(b, FIFO), word);
        }
        assert_eq!(read(b, RINTSTS), TRANSFER);
        assert_eq!(command(b, 13, SD_RCA, 0, DONE), SENDING);
        command(b, 12, 0, STOP, DONE);
        sd_busy_then_ready(b);
    }

    for bytes in [0, 512, 1020, 9 * 512] {
        write(b, BYTCNT, bytes);
        command(b, 18, USER_START * 512, DATA, DATA_ERROR);
    }
}

#[test]
fn internal_sd_stop_timeout_keeps_busy_until_stop_or_reset() {
    for retry in [false, true] {
        let mut nano = nano();
        nano.attach_emmc(EmmcImage::formatted_internal_sd().with_stop_timeout());
        let b = &mut nano.board;
        identify_sd(b);
        write(b, BYTCNT, 1024);
        let lba = SECTORS - 2;
        command(b, 25, lba * 512, DATA | WRITE, DONE);
        for _ in 0..128 {
            write(b, FIFO, 0x0101_0101);
        }
        if retry {
            for _ in 0..128 {
                write(b, FIFO, 0x0404_0404);
            }
            assert_eq!(read(b, RINTSTS), TRANSFER);
        } else {
            write(b, FIFO, 0xffff_ffff);
        }
        command(b, 12, 0, STOP, TIMEOUT);
        assert_eq!(read(b, STATUS), BUSY | EMPTY);
        assert_eq!(command(b, 13, SD_RCA, 0, DONE), RECEIVING);
        command(b, 24, lba * 512, DATA | WRITE, DATA_ERROR);
        if retry {
            command(b, 12, 0, STOP, DONE);
            assert_eq!(read(b, RINTSTS), 0);
            sd_busy_then_ready(b);
        } else {
            write(b, CTRL, 7);
            identify_sd(b);
        }
        write(b, BYTCNT, 512);
        assert_eq!(receive(b, 17, lba * 512), [1; 512]);
        assert_eq!(
            receive(b, 17, (lba + 1) * 512),
            [if retry { 4 } else { 0 }; 512]
        );
    }
}

#[test]
fn internal_sd_stuck_busy_recovers_after_controller_reset_or_power_cycle() {
    for multi in [false, true] {
        let mut nano = nano();
        nano.attach_emmc(EmmcImage::formatted_internal_sd().with_stuck_busy());
        let b = &mut nano.board;
        identify_sd(b);
        let lba = SECTORS - 2;
        if multi {
            write(b, BYTCNT, 1024);
            command(b, 18, lba * 512, DATA, DONE);
            command(b, 12, 0, STOP, DONE);
        } else {
            command(b, 24, lba * 512, DATA | WRITE, DONE);
            for _ in 0..128 {
                write(b, FIFO, 0x0202_0202);
            }
            assert_eq!(read(b, RINTSTS), TRANSFER);
        }
        for _ in 0..16 {
            assert_eq!(read(b, STATUS), BUSY | EMPTY);
            assert_eq!(command(b, 13, SD_RCA, 0, DONE), PROGRAMMING);
        }
        command(b, 17, lba * 512, DATA, DATA_ERROR);
        if multi {
            write(b, PWREN, 0);
            command(b, 13, SD_RCA, 0, TIMEOUT);
        } else {
            write(b, CTRL, 7);
        }
        assert_eq!(read(b, RINTSTS), if multi { TIMEOUT } else { 0 });
        identify_sd(b);
        assert_eq!(receive(b, 17, lba * 512), [if multi { 0 } else { 2 }; 512]);
        command(b, 24, lba * 512, DATA | WRITE, DONE);
        for _ in 0..128 {
            write(b, FIFO, 0);
        }
        sd_busy_then_ready(b);
    }
}

#[test]
fn internal_sd_data_faults_preserve_only_completed_write_sectors() {
    let lba = SECTORS - 2;
    let mut nano = nano();
    nano.attach_emmc(EmmcImage::formatted_internal_sd().with_data_crc_error(25, lba, 129));
    let b = &mut nano.board;
    identify_sd(b);
    write(b, BYTCNT, 1024);
    command(b, 25, lba * 512 + 1, DATA | WRITE, DATA_ERROR);
    command(b, 25, lba * 512, DATA | WRITE, DONE);
    for _ in 0..128 {
        write(b, FIFO, 0x0303_0303);
    }
    assert_eq!(read(b, RINTSTS), 0);
    write(b, FIFO, 0xffff_ffff);
    assert_eq!(read(b, RINTSTS), DATA_ERROR);
    write(b, FIFO, 0);
    assert_eq!(read(b, RINTSTS), DATA_ERROR | FIFO_ERROR);
    assert_eq!(command(b, 13, SD_RCA, 0, DONE), RECEIVING);
    command(b, 12, 0, STOP, DONE);
    sd_busy_then_ready(b);
    write(b, BYTCNT, 512);
    assert_eq!(receive(b, 17, lba * 512), [3; 512]);
    assert_eq!(receive(b, 17, (lba + 1) * 512), [0; 512]);
}

#[test]
fn internal_sd_read_faults_signal_timeout_or_short_completion() {
    let lba = SECTORS - 2;
    let timeout = EmmcImage::formatted_internal_sd().with_data_timeout(17, lba, 0);
    let short = EmmcImage::formatted_internal_sd().with_short_transfer(18, lba, 3);
    for (image, index, len) in [(timeout, 17, 512), (short, 18, 1024)] {
        let mut nano = nano();
        nano.attach_emmc(image);
        let b = &mut nano.board;
        identify_sd(b);
        write(b, BYTCNT, len);
        if index == 17 {
            command(b, index, lba * 512, DATA, DONE | DATA_TIMEOUT);
            assert_eq!(read(b, STATUS), EMPTY);
            assert_eq!(read(b, RINTSTS), DATA_TIMEOUT);
        } else {
            command(b, index, lba * 512, DATA, DONE);
            assert_eq!((read(b, STATUS) >> 17) & 0x1fff, 3);
            for _ in 0..3 {
                assert_eq!(read(b, FIFO), 0);
            }
            assert_eq!(read(b, RINTSTS), TRANSFER);
            assert_eq!(read(b, STATUS), BUSY | EMPTY);
            assert_eq!(command(b, 13, SD_RCA, 0, DONE), SENDING);
        }
        write(b, CTRL, 7);
        identify_sd(b);
        assert_eq!(receive(b, 17, lba * 512), [0; 512]);
        write(b, BYTCNT, len);
        command(b, index, lba * 512, DATA, DONE);
        for _ in 0..len / 4 {
            assert_eq!(read(b, FIFO), 0);
        }
        assert_eq!(read(b, RINTSTS), TRANSFER);
        if index == 18 {
            command(b, 12, 0, STOP, DONE);
            sd_busy_then_ready(b);
        }
    }
}
