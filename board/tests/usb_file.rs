//! Run the firmware BOT state machine with packet-level USB and two RAM disks.
#![cfg(feature = "player")]
#[path = "../src/bin/player/usb/file.rs"]
mod file;
use file::File;
use opendac::nano_layout::FILE_BANK_SECTORS;

mod storage {
    pub fn ticks() -> u32 {
        std::thread_local! { static CLOCK: std::cell::Cell<u32> = const { std::cell::Cell::new(0) }; }
        let start = CLOCK.get();
        CLOCK.set(start.wrapping_sub(96) & 0xff_ffff);
        start
    }
    std::thread_local! {
        pub static FAIL_INTERNAL_LBA: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
        pub static SD_SECTORS: std::cell::Cell<u64> = const { std::cell::Cell::new(2) };
    }
    std::thread_local! {
        pub static SD_FAULT: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    }
    pub struct Storage {
        disks: [[[u8; 512]; 65]; 2],
        sd_removed: bool,
    }
    impl Storage {
        pub fn new() -> Self {
            Self {
                disks: [[[0; 512]; 65]; 2],
                sd_removed: false,
            }
        }
        pub fn sd_width(&self) -> u8 {
            4
        }
        pub fn internal_mhz(&mut self) -> u8 {
            12
        }
        pub fn present(&self) -> bool {
            true
        }
        pub fn defer_sd_reset(&mut self) {}
        pub fn poll_retired_sd(&mut self) {}
        pub fn sd_removed(&self) -> bool {
            self.sd_removed
        }
        pub fn retire(&mut self, _: usize) {}
        pub fn release(&mut self) -> bool {
            true
        }
        pub fn capacity(&mut self, lun: usize) -> (u64, bool) {
            (
                if lun == 0 {
                    if self.sd_removed { 0 } else { SD_SECTORS.get() }
                } else {
                    2
                },
                true,
            )
        }
        pub fn read(&mut self, lun: usize, lba: u64, out: &mut [[u8; 512]]) -> bool {
            if lun == 0
                && lba == 32
                && let Some(removed) = SD_FAULT.take()
            {
                self.sd_removed = removed;
                out[0][..256].fill(0xf1);
                return false;
            }
            if lun == 1 && FAIL_INTERNAL_LBA.get() == Some(lba) {
                FAIL_INTERNAL_LBA.set(None);
                out[0][..256].fill(0xf1);
                return false;
            }
            out.copy_from_slice(&self.disks[lun][lba as usize..][..out.len()]);
            true
        }
        pub fn write(&mut self, lun: usize, lba: u64, data: &[[u8; 512]]) -> bool {
            if data.contains(&[0xf1; 512]) {
                return false;
            }
            self.disks[lun][lba as usize..][..data.len()].copy_from_slice(data);
            true
        }
    }
}
const DIEPCTL1: usize = 0;
const DIEPINT1: usize = 3;
const GINTSTS: usize = 4;
const TRANSFER_DONE: u32 = 1;
const BUS_RESET: u32 = 2;
const RX_READY: u32 = 4;
const BULK_OUT: usize = 1;
const EP_ENABLE: u32 = 1;
const STALL: u32 = 4;
const BULK: u32 = 8;
std::thread_local! {
    static INTERRUPTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static IN_ACTIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FLUSHED_FIFO: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
}
fn read(register: usize) -> u32 {
    match register {
        DIEPINT1 => TRANSFER_DONE,
        GINTSTS => INTERRUPTS.get(),
        _ => 0,
    }
}
fn stop_in(endpoint: usize) -> bool {
    assert_eq!(endpoint, DIEPCTL1);
    IN_ACTIVE.take()
}
fn flush_tx(fifo: u32) -> bool {
    FLUSHED_FIFO.set(Some(fifo));
    true
}
#[derive(Default)]
struct Alternate {
    epoch: u32,
    bulk_done: bool,
    bulk_reset: bool,
    halt_out: bool,
    halt_in: bool,
    stopping_out: bool,
}
#[derive(Default)]
struct Usb {
    alternate: Alternate,
    running: bool,
    configured: bool,
    dedicated_fifos: bool,
    sector_fifo: bool,
    packet: Option<Vec<u8>>,
    sent: Vec<Vec<u8>>,
    armed: bool,
    left: usize,
    high: bool,
    arms: Vec<usize>,
}
impl Usb {
    fn control_pending(&self) -> bool {
        false
    }
    fn session(&self) -> bool {
        true
    }
    fn set_bulk_halt(&mut self, input: bool, halt: bool) {
        if !input {
            self.alternate.halt_out = halt;
        }
    }
    fn bulk_mps(&self) -> usize {
        if self.high { 512 } else { 64 }
    }
    fn bulk_ctl(&self) -> u32 {
        BULK
    }
    fn arm_bulk_out(&mut self, bytes: usize) {
        if self.armed {
            return;
        }
        self.left = bytes;
        self.arms.push(bytes);
        self.armed = !self.alternate.halt_out;
    }
    fn bulk_in(&mut self, data: &[u8]) -> bool {
        self.sent.push(data.to_vec());
        true
    }
    fn stop_out(&mut self, _: usize) {
        self.armed = false;
    }
    fn service_out_stop(&mut self, _: usize, _: u32) {}
    fn poll_alternate(&mut self, mut receive: impl FnMut(&[u8])) {
        if let Some(bytes) = self.packet.take() {
            receive(&bytes);
            self.left -= bytes.len();
            self.alternate.bulk_done = self.left == 0 || bytes.len() < self.bulk_mps();
            self.armed = !self.alternate.bulk_done;
        }
    }
    fn send(&mut self, file: &mut File, packet: &[u8]) {
        self.poll_file(file);
        assert!(self.armed);
        self.armed = false;
        self.packet = Some(packet.to_vec());
        self.poll_file(file);
    }
    fn finish(&mut self, file: &mut File, status: u8, residue: u32) -> Vec<Vec<u8>> {
        for _ in 0..600 {
            self.poll_file(file);
            if self.sent.last().is_some_and(|b| b.starts_with(b"USBS")) {
                break;
            }
        }
        let csw = self.sent.pop().unwrap();
        assert_eq!(&csw[..8], b"USBSabcd");
        assert_eq!(&csw[8..12], &residue.to_le_bytes());
        assert_eq!(csw[12], status);
        self.poll_file(file);
        std::mem::take(&mut self.sent)
    }
}
fn cbw(lun: u8, op: u8, blocks: u8) -> [u8; 31] {
    let mut b = [0; 31];
    b[..8].copy_from_slice(b"USBCabcd");
    b[8..12].copy_from_slice(&(u32::from(blocks) * 512).to_le_bytes());
    if op == 0x28 {
        b[12] = 128;
    }
    b[13] = lun;
    b[14] = 10;
    b[15] = op;
    b[23] = blocks;
    b
}

#[test]
fn write_read_sync_and_eject_each_disk() {
    for sector_fifo in [false, true] {
        let mut usb = Usb {
            running: true,
            configured: true,
            sector_fifo,
            ..Usb::default()
        };
        let mut sector = [[[0; 512]; FILE_BANK_SECTORS]; 2];
        let mut file = File::new(&mut sector);
        assert!(file.present());
        for lun in [0, 1] {
            usb.send(&mut file, &cbw(lun, 0x2a, 2));
            assert!(file.blocks_exit(true));
            for n in 0..16 {
                usb.send(&mut file, &[n + 16 * lun; 64]);
                assert!(file.blocks_exit(true), "LUN {lun}, packet {n}");
            }
            usb.finish(&mut file, 0, 0);
            usb.send(&mut file, &cbw(lun, 0x35, 0));
            usb.finish(&mut file, 0, 0);
        }
        for lun in [0, 1] {
            usb.send(&mut file, &cbw(lun, 0x28, 2));
            let data = usb.finish(&mut file, 0, 0);
            assert_eq!(data.len(), if sector_fifo { 2 } else { 16 });
            assert_eq!(
                data.concat(),
                (0..16).flat_map(|n| [n + 16 * lun; 64]).collect::<Vec<_>>()
            );
            let mut prevent = cbw(lun, 0x1e, 0);
            prevent[19] = 1;
            usb.send(&mut file, &prevent);
            usb.finish(&mut file, 0, 0);
            let mut eject = cbw(lun, 0x1b, 0);
            eject[19] = 2;
            usb.send(&mut file, &eject);
            usb.finish(&mut file, 1, 0);
            prevent[19] = 0;
            usb.send(&mut file, &prevent);
            usb.finish(&mut file, 0, 0);
            usb.send(&mut file, &eject);
            assert!(file.blocks_exit(true));
            usb.poll_file(&mut file);
            assert!(file.blocks_exit(true));
            usb.finish(&mut file, 0, 0);
            assert_eq!(file.blocks_exit(true), lun == 0);
            assert!(!file.blocks_exit(false));
            for _ in 0..3 {
                usb.send(&mut file, &cbw(lun, 0, 0));
                assert_eq!(file.safe_exit(), lun == 1);
                usb.poll_file(&mut file);
                assert_eq!(file.safe_exit(), lun == 1);
                usb.finish(&mut file, 1, 0);
                let mut sense = cbw(lun, 3, 0);
                sense[8] = 18;
                sense[12] = 128;
                sense[19] = 18;
                usb.send(&mut file, &sense);
                assert_eq!(file.safe_exit(), lun == 1);
                usb.poll_file(&mut file);
                assert_eq!(file.safe_exit(), lun == 1);
                usb.finish(&mut file, 0, 0);
            }
        }
        assert!(file.safe_exit());
        assert!(file.release());
    }
}

#[test]
fn reset_short_packet_and_wrong_cbw_size_cannot_publish_partial_sector() {
    let mut usb = Usb {
        running: true,
        configured: true,
        ..Usb::default()
    };
    let mut sector = [[[0; 512]; FILE_BANK_SECTORS]; 2];
    let mut file = File::new(&mut sector);
    for case in 0..3 {
        let mut cmd = cbw(0, 0x2a, 1);
        if case == 2 {
            cmd[8] = 1;
        }
        usb.send(&mut file, &cmd);
        if case != 2 {
            for _ in 0..7 {
                usb.send(&mut file, &[0xaa; 64]);
            }
        }
        if case == 1 {
            usb.send(&mut file, &[0xbb; 63]);
        }
        if case != 0 {
            usb.finish(&mut file, 2, if case == 2 { 513 } else { 512 });
        }
        usb.alternate.bulk_reset = true;
        usb.poll_file(&mut file);
        usb.set_bulk_halt(false, false);
        usb.send(&mut file, &cbw(0, 0x28, 1));
        assert_eq!(usb.finish(&mut file, 0, 0).concat(), [0; 512]);
    }
}

#[test]
fn bot_reset_flushes_the_active_bulk_in_fifo() {
    for dedicated_fifos in [false, true] {
        for active in [false, true] {
            let mut usb = Usb {
                running: true,
                configured: true,
                dedicated_fifos,
                ..Usb::default()
            };
            let mut sector = [[[0; 512]; FILE_BANK_SECTORS]; 2];
            let mut file = File::new(&mut sector);
            IN_ACTIVE.set(active);
            usb.alternate.bulk_reset = true;
            usb.poll_file(&mut file);
            assert!(!IN_ACTIVE.get());
            assert_eq!(
                FLUSHED_FIFO.take(),
                active.then_some(u32::from(dedicated_fifos))
            );
        }
    }
}

#[test]
fn failed_write_drains_queued_out_packets_before_next_command() {
    let mut usb = Usb {
        running: true,
        configured: true,
        ..Usb::default()
    };
    let mut sector = [[[0; 512]; FILE_BANK_SECTORS]; 2];
    let mut file = File::new(&mut sector);
    for failed in 0..2 {
        usb.send(&mut file, &cbw(1, 0x2a, 2));
        for block in 0..2 {
            let value = if block == failed { 0xf1 } else { 0x55 };
            for _ in 0..8 {
                usb.send(&mut file, &[value; 64]);
            }
        }
        assert!(!usb.alternate.halt_out);
        usb.finish(&mut file, 1, (2 - failed) * 512);
        usb.send(&mut file, &cbw(0, 0x28, 1));
        assert_eq!(usb.finish(&mut file, 0, 0).concat(), [0; 512]);
        usb.send(&mut file, &cbw(1, 0x28, 2));
        let bytes = usb.finish(&mut file, 0, 0).concat();
        assert_eq!(&bytes[..512], &[if failed == 0 { 0 } else { 0x55 }; 512]);
        assert_eq!(&bytes[512..], &[0; 512]);
    }
}

#[test]
fn internal_read_failure_preserves_removable_io_and_lun_sense() {
    for (high, sector_fifo) in [(false, false), (false, true), (true, true)] {
        let mut usb = Usb {
            running: true,
            configured: true,
            high,
            sector_fifo,
            ..Usb::default()
        };
        let mut banks = [[[0; 512]; FILE_BANK_SECTORS]; 2];
        let mut file = File::new(&mut banks);
        for (lun, value) in [(0, 0x53), (1, 0x19)] {
            usb.send(&mut file, &cbw(lun, 0x2a, 1));
            for packet in [value; 512].chunks(usb.bulk_mps()) {
                usb.send(&mut file, packet);
            }
            usb.finish(&mut file, 0, 0);
        }

        storage::FAIL_INTERNAL_LBA.set(Some(1));
        usb.send(&mut file, &cbw(1, 0x28, 2));
        let mut data = usb.finish(&mut file, 1, 512);
        assert_eq!(data.pop(), Some(vec![]), "missing IN short packet");
        assert_eq!(data.concat(), [0x19; 512]);
        assert_eq!(file.profile[2], [1, 1, 2]);

        for (lun, key, asc) in [(0, 0, 0), (1, 3, 0x11), (1, 0, 0)] {
            let mut sense = cbw(lun, 3, 0);
            sense[8] = 18;
            sense[12] = 128;
            sense[14] = 6;
            sense[19] = 18;
            usb.send(&mut file, &sense);
            let data = usb.finish(&mut file, 0, 0).concat();
            assert_eq!(data.len(), 18);
            assert_eq!((data[2], data[12]), (key, asc));
            if lun == 0 {
                usb.send(&mut file, &cbw(0, 0x28, 1));
                assert_eq!(usb.finish(&mut file, 0, 0).concat(), [0x53; 512]);
            }
        }
    }
}

#[test]
fn large_sd_gets_one_mount_window_and_ejection_cancels_pending_media() {
    for (sectors, eject) in [
        (0, false),
        (2, false),
        (249737216, false),
        (249737216, true),
    ] {
        storage::SD_SECTORS.set(sectors);
        let mut usb = Usb {
            running: true,
            configured: true,
            ..Usb::default()
        };
        let mut buf = [[[0; 512]; FILE_BANK_SECTORS]; 2];
        let mut file = File::new(&mut buf);
        assert_eq!(file.internal_mhz(), 12);
        assert_eq!(file.sd_width(), 4);
        file.begin_mount();
        file.advance_mount(23_999_999);
        usb.send(&mut file, &cbw(1, 0, 0));
        usb.finish(&mut file, u8::from(sectors > 2), 0);
        if sectors > 2 {
            usb.send(&mut file, &cbw(0, 0x28, 1));
            assert_eq!(usb.finish(&mut file, 0, 0).concat(), [0; 512]);
            if eject {
                let mut stop = cbw(0, 0x1b, 0);
                stop[19] = 2;
                usb.send(&mut file, &stop);
                usb.finish(&mut file, 0, 0);
                assert!(file.safe_exit());
                assert!(!file.auto_return());
            }
        }
        file.advance_mount(24_000_000);
        usb.send(&mut file, &cbw(1, 0, 0));
        usb.finish(&mut file, u8::from(eject), 0);
        if !eject {
            usb.send(&mut file, &cbw(1, 0x28, 1));
            assert_eq!(usb.finish(&mut file, 0, 0).concat(), [0; 512]);
        }
    }
    storage::SD_SECTORS.set(2);
}

#[test]
fn sector_arms_pair_sd_and_reset_discards_incomplete_batch() {
    for high in [false, true] {
        let mut usb = Usb {
            running: true,
            configured: true,
            high,
            sector_fifo: true,
            ..Usb::default()
        };
        let mut banks = [[[0; 512]; FILE_BANK_SECTORS]; 2];
        let mut file = File::new(&mut banks);
        let mps = usb.bulk_mps();
        for cut in [true, false] {
            usb.arms.clear();
            usb.send(&mut file, &cbw(0, 0x2a, 2));
            for packet in [0x37; 512].chunks(mps) {
                usb.send(&mut file, packet);
            }
            assert_eq!(usb.arms, [mps, 512, 512]);
            if cut {
                usb.alternate.bulk_reset = true;
                usb.poll_file(&mut file);
            } else {
                for packet in [0xa1; 512].chunks(mps) {
                    usb.send(&mut file, packet);
                }
                usb.finish(&mut file, 0, 0);
            }
            usb.send(&mut file, &cbw(0, 0x28, 2));
            let data = usb.finish(&mut file, 0, 0);
            assert_eq!(
                data,
                [
                    vec![if cut { 0 } else { 0x37 }; 512],
                    vec![if cut { 0 } else { 0xa1 }; 512]
                ]
            );
        }
    }
}

#[test]
fn high_speed_partial_read_uses_negotiated_short_packet_boundary() {
    let mut usb = Usb {
        running: true,
        configured: true,
        high: true,
        ..Usb::default()
    };
    let mut banks = [[[0; 512]; FILE_BANK_SECTORS]; 2];
    let mut file = File::new(&mut banks);
    let mut cmd = cbw(0, 0x28, 1);
    cmd[8..12].copy_from_slice(&1024u32.to_le_bytes());
    usb.send(&mut file, &cmd);
    assert_eq!(usb.finish(&mut file, 0, 512), [vec![0; 512], vec![]]);
}

#[test]
fn alternating_banks_and_single_tail_preserve_order_and_failed_batch_residue() {
    storage::SD_SECTORS.set(65);
    for high in [false, true] {
        for fail in [false, true] {
            let mut usb = Usb {
                running: true,
                configured: true,
                high,
                sector_fifo: high,
                ..Usb::default()
            };
            let mut banks = [[[0; 512]; FILE_BANK_SECTORS]; 2];
            let mut file = File::new(&mut banks);
            usb.send(&mut file, &cbw(0, 0x2a, 65));
            for block in 1..=65 {
                let value = if fail && block == 64 { 0xf1 } else { block };
                for packet in [value; 512].chunks(usb.bulk_mps()) {
                    usb.send(&mut file, packet);
                }
            }
            usb.finish(&mut file, u8::from(fail), if fail { 33 * 512 } else { 0 });
            usb.send(&mut file, &cbw(0, 0x28, 65));
            let bytes = usb.finish(&mut file, 0, 0).concat();
            let expected: Vec<_> = (1..=65)
                .flat_map(|n| [if fail && n > 32 { 0 } else { n }; 512])
                .collect();
            assert_eq!(bytes, expected);
            assert_eq!(file.profile[0], [3, 65, 6]);
            assert_eq!(file.profile[1], if fail { [1, 32, 2] } else { [3, 65, 6] });
            assert_eq!(file.profile[2..], [[0; 3]; 2]);
        }
    }
    storage::SD_SECTORS.set(2);
}

#[test]
fn automatic_return_requires_each_offered_disk_and_completed_eject() {
    for first in [0, 1] {
        let mut usb = Usb {
            running: true,
            configured: true,
            ..Usb::default()
        };
        let mut banks = [[[0; 512]; FILE_BANK_SECTORS]; 2];
        let mut file = File::new(&mut banks);
        file.begin_mount();
        assert!(!file.auto_return());
        for lun in [first, 1 - first] {
            usb.send(&mut file, &cbw(lun, 0x28, 1));
            usb.finish(&mut file, 0, 0);
            let mut eject = cbw(lun, 0x1b, 0);
            eject[19] = 2;
            usb.send(&mut file, &eject);
            usb.poll_file(&mut file);
            assert!(!file.auto_return());
            usb.alternate.bulk_reset = true;
            usb.poll_file(&mut file);
            usb.sent.clear();
            assert!(file.blocks_exit(true));
            assert!(!file.auto_return());
            usb.send(&mut file, &eject);
            usb.finish(&mut file, 0, 0);
            assert_eq!(file.auto_return(), lun != first);
            if lun != first {
                usb.send(&mut file, &cbw(lun, 0, 0));
                assert!(file.safe_exit());
                assert!(!file.auto_return());
                usb.finish(&mut file, 1, 0);
                assert!(file.auto_return());
            }
        }
    }
}

#[test]
fn internal_read_probe_rejects_writes_and_preserves_batch_tail() {
    for cap in [1, 2, 4, 8] {
        let mut usb = Usb {
            running: true,
            configured: true,
            ..Usb::default()
        };
        let mut banks = [[[0; 512]; FILE_BANK_SECTORS]; 2];
        let mut file = File::new(&mut banks);
        file.read_probe = cap;
        usb.send(&mut file, &cbw(1, 0x28, 2));
        assert_eq!(usb.finish(&mut file, 0, 0).concat(), [0; 1024]);
        assert_eq!(file.profile[2][0], if cap == 1 { 2 } else { 1 });
        usb.send(&mut file, &cbw(1, 0x2a, 1));
        assert!(usb.alternate.halt_out);
        usb.finish(&mut file, 1, 512);
        assert_eq!(file.profile[3], [0; 3]);
    }
}

#[test]
fn dual_read_probe_protects_both_disks() {
    for lun in [0, 1] {
        let mut usb = Usb {
            running: true,
            configured: true,
            ..Usb::default()
        };
        let mut banks = [[[0; 512]; FILE_BANK_SECTORS]; 2];
        let mut file = File::new(&mut banks);
        file.read_probe = 0x80;
        usb.send(&mut file, &cbw(lun, 0x28, 2));
        assert_eq!(usb.finish(&mut file, 0, 0).concat(), [0; 1024]);
        usb.send(&mut file, &cbw(lun, 0x2a, 1));
        assert!(usb.alternate.halt_out);
        usb.finish(&mut file, 1, 512);
        assert_eq!(file.profile[1], [0; 3]);
        assert_eq!(file.profile[3], [0; 3]);
    }
}

#[test]
fn removal_during_read_recovers_only_in_dual_read_only_probe_after_internal_eject() {
    for (probe, removed, accessed_internal) in [
        (0x80, true, false),
        (0x80, true, true),
        (0x80, false, true),
        (0, true, true),
        (8, true, true),
    ] {
        storage::SD_SECTORS.set(33);
        storage::SD_FAULT.set(Some(removed));
        let mut usb = Usb {
            running: true,
            configured: true,
            high: true,
            ..Usb::default()
        };
        let mut banks = [[[0; 512]; FILE_BANK_SECTORS]; 2];
        let mut file = File::new(&mut banks);
        file.read_probe = probe;
        file.begin_mount();
        assert!(!file.auto_return());
        usb.send(&mut file, &cbw(0, 0x28, 33));
        let mut data = usb.finish(&mut file, 1, 512);
        assert_eq!(data.pop(), Some(vec![]));
        assert_eq!(data.concat(), [0; 32 * 512]);
        let mut sense = cbw(0, 3, 0);
        sense[8] = 18;
        sense[12] = 128;
        sense[19] = 18;
        usb.send(&mut file, &sense);
        let data = usb.finish(&mut file, 0, 0).concat();
        let recover = probe == 0x80 && removed;
        assert_eq!(
            (data[2], data[12]),
            if recover { (2, 0x3a) } else { (3, 0x11) }
        );

        if accessed_internal {
            usb.send(&mut file, &cbw(1, 0x28, 2));
            assert_eq!(usb.finish(&mut file, 0, 0).concat(), [0; 1024]);
        }
        assert!(file.blocks_exit(true));
        assert!(!file.auto_return());

        let mut eject = cbw(1, 0x1b, 0);
        eject[19] = 2;
        usb.send(&mut file, &eject);
        usb.poll_file(&mut file);
        assert!(!file.auto_return());
        usb.alternate.bulk_reset = true;
        assert!(!usb.file_bus_idle());
        usb.poll_file(&mut file);
        usb.sent.clear();
        assert!(!file.auto_return());

        usb.send(&mut file, &eject);
        usb.finish(&mut file, 0, 0);
        assert_eq!(file.auto_return(), recover);
        usb.send(&mut file, &sense);
        assert!(!file.auto_return());
        usb.finish(&mut file, 0, 0);
        assert_eq!(file.auto_return(), recover);

        for flags in [BUS_RESET, RX_READY] {
            INTERRUPTS.set(flags);
            assert!(!usb.file_bus_idle());
        }
        INTERRUPTS.set(0);
        assert!(usb.file_bus_idle());
    }
}
