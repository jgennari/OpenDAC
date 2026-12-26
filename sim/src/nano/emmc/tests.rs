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
