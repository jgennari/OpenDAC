//! GPIO0 software I²C for a prepowered, reset-ready panel. See docs/panel-bus.md.

use crate::oled::{Brightness, StockProfile, Transport};
use crate::registers::{
    GPIO_EXT_PORT_OFFSET, GPIO_SWPORT_DDR_OFFSET, GPIO_SWPORT_DR_OFFSET, GPIO0_BASE,
};
use opendac::ui::Framebuffer;

/// Ordered 32-bit register accesses. The caller must exclude competing GPIO0 writers.
pub trait Registers {
    fn read(&mut self, address: u32) -> u32;
    fn write(&mut self, address: u32, value: u32);
}

const MUX: u32 = 0x5001_000c;
const DATA: u32 = GPIO0_BASE + GPIO_SWPORT_DR_OFFSET;
const DIR: u32 = GPIO0_BASE + GPIO_SWPORT_DDR_OFFSET;
const INPUT: u32 = GPIO0_BASE + GPIO_EXT_PORT_OFFSET;
const SDA: u32 = 1 << 24;
const SCL: u32 = 1 << 25;
const LINES: u32 = SDA | SCL;

// M0+182fa calls M4+2 with 1. Reuse the iteration count as uncalibrated
// spacing on every edge, including time for released lines to rise.
fn delay() {
    for i in 0..22 {
        core::hint::black_box(i);
    }
}

struct Bus<'a, R>(&'a mut R);

impl<R: Registers> Bus<'_, R> {
    fn prepare(&mut self) {
        // Make both pads inputs before preloading low and selecting GPIO.
        self.drive_low(LINES, false);
        let data = self.0.read(DATA);
        self.0.write(DATA, data & !LINES);
        self.0.write(MUX, 0x000f_0000);
        delay();
    }

    // Open drain by direction. No output ever sources a high level.
    fn drive_low(&mut self, mask: u32, low: bool) {
        let dir = self.0.read(DIR);
        self.0
            .write(DIR, if low { dir | mask } else { dir & !mask });
        delay();
    }

    fn byte(&mut self, byte: u8) -> Result<(), ()> {
        for bit in (0..8).rev() {
            self.drive_low(SDA, byte & (1 << bit) == 0);
            self.drive_low(SCL, false);
            let clock_high = self.0.read(INPUT) & SCL != 0;
            self.drive_low(SCL, true);
            if !clock_high {
                return Err(());
            }
        }
        self.drive_low(SDA, false);
        self.drive_low(SCL, false);
        let ack = self.0.read(INPUT) & LINES == SCL;
        self.drive_low(SCL, true);
        if ack { Ok(()) } else { Err(()) }
    }

    fn stop(&mut self) -> Result<(), ()> {
        self.drive_low(SDA, true);
        self.drive_low(SCL, false);
        let clock_high = self.0.read(INPUT) & SCL != 0;
        self.drive_low(SDA, false);
        let idle = self.idle();
        if clock_high { idle } else { Err(()) }
    }

    fn idle(&mut self) -> Result<(), ()> {
        if self.0.read(INPUT) & LINES == LINES {
            Ok(())
        } else {
            Err(())
        }
    }
}

impl<R: Registers> Transport for Bus<'_, R> {
    type Error = ();

    fn write(&mut self, address: u8, bytes: &[u8]) -> Result<(), ()> {
        self.idle()?;
        self.drive_low(SDA, true);
        self.drive_low(SCL, true);
        let result = core::iter::once(address << 1)
            .chain(bytes.iter().copied())
            .try_for_each(|byte| self.byte(byte));
        // Attempt STOP and release both pads even after a failed byte.
        result.and(self.stop())
    }
}

/// Configure the stock fallback at mid brightness and send one frame.
/// The caller must already have a powered, reset-ready panel in page mode,
/// pull-ups and exclusive use of the bus. The stock cold-start pulse shares
/// GPIO2.15 with the wheel. Leave all GPIO2 state alone, even on failure.
/// See docs/panel-startup.md.
///
/// False means a line check or acknowledgement failed. Success cannot
/// confirm visible pixels.
pub fn show_with<R: Registers>(io: &mut R, frame: &Framebuffer) -> bool {
    let mut bus = Bus(io);
    bus.prepare();
    let profile = StockProfile::Pages0To3;
    profile
        .configure_after_reset(&mut bus, Brightness::Level2)
        .and_then(|()| profile.flush(&mut bus, frame))
        .is_ok()
}

/// Refresh after a successful show_with, retaining the same bus and panel state.
pub fn refresh_with<R: Registers>(io: &mut R, frame: &Framebuffer) -> bool {
    StockProfile::Pages0To3.flush(&mut Bus(io), frame).is_ok()
}

/// Send the panel standby command and check address, bytes and STOP.
#[cfg(feature = "player")]
pub fn standby_with<R: Registers>(io: &mut R) -> bool {
    Bus(io).write(crate::oled::ADDRESS, &[0, 0xae]).is_ok()
}

/// Refresh a frozen upright OLED mirror in the physical panel orientation.
/// Each step sends one byte and yields with SCL low or the bus released.
/// A staged transfer appends a start-line command after its last packet.
/// Call finish on every exit before releasing exclusive bus ownership.
#[cfg(feature = "player")]
#[derive(Default)]
pub struct Refresh {
    skip: u8,
    bank: bool,
    flip: bool,
    right: bool,
    packet: usize,
    offset: usize,
    pub bytes: u32,
}

#[cfg(feature = "player")]
impl Refresh {
    /// Select the board orientation. The stock A1/C8 setup needs reversed
    /// software pixels for the original left wheel layout.
    pub fn oriented(mut self, right: bool) -> Self {
        self.right = right;
        if right {
            let changed = !self.skip & 15;
            self.skip = !((changed & 1) << 3
                | (changed & 2) << 1
                | (changed & 4) >> 1
                | (changed & 8) >> 3);
            self.packet = 0;
            self.skip_clean();
        }
        self
    }
    /// Send only modified eight-row pages. Skip whole packets, never part of one.
    pub fn pages(changed: u8) -> Self {
        let mut refresh = Self {
            skip: !changed,
            ..Self::default()
        };
        refresh.skip_clean();
        refresh
    }

    /// Write multi-band navigation changes to the hidden 32 rows. Keep sparse
    /// updates (including one-line holds) on the currently visible bank.
    pub fn display(changed: u8, navigation: bool, visible: bool) -> Self {
        let flip = navigation && changed.count_ones() > 1;
        let mut transfer = Self::pages(if flip { 15 } else { changed });
        transfer.flip = flip;
        transfer.bank = visible ^ flip;
        transfer
    }
    pub fn target_bank(&self) -> bool {
        self.bank
    }
    pub fn staged(&self) -> bool {
        self.flip
    }

    fn skip_clean(&mut self) {
        while self.packet < 16 && self.skip & (8 >> (self.packet / 4)) != 0 {
            self.packet += 4;
        }
    }

    pub fn complete(&self) -> bool {
        self.packet == 16
    }

    pub fn step(&mut self, io: &mut impl Registers, frame: &Framebuffer) -> bool {
        if self.complete() {
            return true;
        }
        let mut bus = Bus(io);
        let command = self.packet % 4;
        let page = self.packet / 4;
        let byte = match self.offset {
            0 => {
                if bus.idle().is_err() {
                    return false;
                }
                bus.drive_low(SDA, true);
                bus.drive_low(SCL, true);
                crate::oled::ADDRESS << 1
            }
            1 => {
                if command == 3 {
                    0x40
                } else {
                    0
                }
            }
            _ if command != 3 => [0x10, 0, 0xb0 + 4 * u8::from(self.bank) + page as u8][command],
            n => {
                let mut value = 0;
                for bit in 0..8 {
                    let (x, y) = if self.right {
                        (n - 2, page * 8 + bit)
                    } else {
                        (129 - n, 31 - (page * 8 + bit))
                    };
                    value |= u8::from(frame.pixel(x, y)) << bit;
                }
                value
            }
        };
        self.offset += 1;
        if bus.byte(byte).is_err() {
            self.finish(io);
            return false;
        }
        self.bytes += 1;
        if self.offset == if command == 3 { 130 } else { 3 } {
            self.packet += 1;
            self.skip_clean();
            if !self.finish(io) {
                return false;
            }
            if self.complete() && self.flip {
                // Change display start line only after the last data STOP.
                return Bus(io)
                    .write(
                        crate::oled::ADDRESS,
                        &[0, if self.bank { 0x60 } else { 0x40 }],
                    )
                    .is_ok();
            }
            return true;
        }
        true
    }

    pub fn finish(&mut self, io: &mut impl Registers) -> bool {
        if core::mem::take(&mut self.offset) == 0 {
            return true;
        }
        Bus(io).stop().is_ok()
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use std::vec::Vec;

    // Decode the master's edges from direction changes. A peer pulls SDA
    // down only on each ninth clock, unless that byte is set to NACK.
    struct Mock {
        dir: u32,
        data: u32,
        muxed: bool,
        active: bool,
        clocks: usize,
        byte: u8,
        packets: Vec<Vec<u8>>,
        acknowledgements: usize,
        nack_at: Option<usize>,
        stuck_low: u32,
        hold_stop_clock: bool,
    }

    impl Mock {
        fn new() -> Self {
            Self {
                dir: 0xa755_aa55,
                data: 0x5baa_55aa,
                muxed: false,
                active: false,
                clocks: 0,
                byte: 0,
                packets: Vec::new(),
                acknowledgements: 0,
                nack_at: None,
                stuck_low: 0,
                hold_stop_clock: false,
            }
        }

        fn edge(&mut self, next: u32) {
            let changed = self.dir ^ next;
            assert_eq!(changed.count_ones(), 1);
            let sda = next & SDA == 0;
            let scl = next & SCL == 0;
            if scl && changed == SDA {
                if sda {
                    // STOP has its own rising clock after the last ACK.
                    assert!(self.active);
                    assert_eq!(self.clocks % 9, 1);
                    self.active = false;
                } else {
                    assert!(!self.active);
                    self.packets.push(Vec::new());
                    self.active = true;
                    self.clocks = 0;
                }
            } else if scl {
                assert!(self.active);
                self.clocks += 1;
                if self.clocks.is_multiple_of(9) {
                    assert!(sda, "master must release SDA for ACK");
                    self.packets.last_mut().unwrap().push(self.byte);
                    self.acknowledgements += 1;
                } else {
                    self.byte = (self.byte << 1) | u8::from(sda);
                }
            }
        }
    }

    impl Registers for Mock {
        fn read(&mut self, address: u32) -> u32 {
            match address {
                0x4016_0000 => self.data,
                0x4016_0004 => self.dir,
                0x4016_0050 => {
                    assert!(self.muxed);
                    let mut levels = !self.dir & !self.stuck_low;
                    if self.hold_stop_clock && self.clocks == 10 && self.dir & LINES == SDA {
                        levels &= !SCL;
                    }
                    if self.active
                        && self.clocks != 0
                        && self.clocks.is_multiple_of(9)
                        && self.nack_at != Some(self.acknowledgements)
                    {
                        levels &= !SDA;
                    }
                    levels
                }
                _ => panic!("unexpected read {address:#x}"),
            }
        }

        fn write(&mut self, address: u32, value: u32) {
            match address {
                0x4016_0000 => {
                    assert_eq!(self.dir & LINES, 0);
                    assert_eq!(value, self.data & !LINES);
                    self.data = value;
                }
                0x4016_0004 => {
                    assert_eq!((value ^ self.dir) & !LINES, 0);
                    if self.muxed && value != self.dir {
                        self.edge(value);
                    }
                    self.dir = value;
                }
                0x5001_000c => {
                    assert!(!self.muxed);
                    assert_eq!(value, 0x000f_0000);
                    assert_eq!((self.dir | self.data) & 0x0300_0000, 0);
                    self.muxed = true;
                }
                _ => panic!("unexpected write {address:#x}"),
            }
        }
    }

    #[test]
    fn decodes_configuration_and_all_four_pages() {
        let mut io = Mock::new();
        let frame = Framebuffer::hello();
        assert!(show_with(&mut io, &frame));
        assert!(!io.active);
        assert_eq!(io.dir & LINES, 0);
        assert_eq!(io.acknowledgements, 637);
        assert_eq!(io.packets.len(), 43);
        // M4+744 and M4+266, nonzero profile with brightness index 2.
        // No cold-start ID probe precedes the first display-off command.
        let commands = [
            0xae, 0x00, 0x10, 0x40, 0xb0, 0x81, 0x25, 0xa1, 0xa6, 0x23, 0x07, 0xa8, 0x1f, 0xc8,
            0xd3, 0x10, 0xd5, 0x80, 0xd9, 0xf1, 0xda, 0x02, 0xdb, 0x30, 0x8d, 0x14, 0xaf,
        ];
        for (packet, command) in io.packets[..27].iter().zip(commands) {
            assert_eq!(packet, &[0x78, 0, command]);
        }
        for (page, writes) in io.packets[27..].chunks_exact(4).enumerate() {
            assert_eq!(writes[0], [0x78, 0, 0x10]);
            assert_eq!(writes[1], [0x78, 0, 0]);
            assert_eq!(writes[2], [0x78, 0, 0xb0 + page as u8]);
            assert_eq!(writes[3].len(), 130);
            assert_eq!(writes[3][..2], [0x78, 0x40]);
            for (x, byte) in writes[3][2..].iter().enumerate() {
                for bit in 0..8 {
                    assert_eq!(byte & (1 << bit) != 0, frame.pixel(x, page * 8 + bit));
                }
            }
        }
    }

    #[cfg(feature = "player")]
    #[test]
    fn sliced_refresh_matches_an_upright_mirror_on_the_rotated_panel() {
        let frame = Framebuffer::hello();
        let mut rotated = frame.clone();
        rotated.rotate_180();

        let mut expected = Mock::new();
        assert!(show_with(&mut expected, &rotated));
        let mut actual = Mock::new();
        assert!(show_with(&mut actual, &Framebuffer::default()));
        actual.packets.clear();

        let mut refresh = Refresh::default();
        while !refresh.complete() {
            let bytes = refresh.bytes;
            assert!(refresh.step(&mut actual, &frame));
            assert_eq!(refresh.bytes, bytes + 1);
        }
        assert!(refresh.finish(&mut actual));
        assert_eq!(actual.packets, expected.packets[27..]);
        assert!(!actual.active);
    }

    #[cfg(feature = "player")]
    #[test]
    fn right_orientation_writes_upright_pixels_and_sparse_logical_page() {
        let frame = Framebuffer::hello();
        let mut expected = Mock::new();
        assert!(show_with(&mut expected, &frame));
        let mut actual = Mock::new();
        assert!(show_with(&mut actual, &Framebuffer::default()));
        actual.packets.clear();
        let mut refresh = Refresh::default().oriented(true);
        while !refresh.complete() {
            assert!(refresh.step(&mut actual, &frame));
        }
        assert_eq!(actual.packets, expected.packets[27..]);

        for logical_page in 0..4 {
            let mut io = Mock::new();
            assert!(show_with(&mut io, &Framebuffer::default()));
            io.packets.clear();
            let mut sparse = Refresh::pages(1 << logical_page).oriented(true);
            while !sparse.complete() {
                assert!(sparse.step(&mut io, &frame));
            }
            assert_eq!(
                io.packets,
                expected.packets[27 + 4 * logical_page..31 + 4 * logical_page]
            );
        }
    }

    #[cfg(feature = "player")]
    #[test]
    fn sparse_refresh_keeps_rotated_page_addresses_and_data() {
        let frame = Framebuffer::hello();
        assert!(Refresh::pages(frame.changed_pages(&frame)).complete());
        let mut full = Mock::new();
        assert!(show_with(&mut full, &Framebuffer::default()));
        full.packets.clear();
        let mut all = Refresh::default();
        while !all.complete() {
            assert!(all.step(&mut full, &frame));
        }
        for mask in 0..16 {
            let mut io = Mock::new();
            assert!(show_with(&mut io, &Framebuffer::default()));
            io.packets.clear();
            let mut refresh = Refresh::pages(mask);
            while !refresh.complete() {
                assert!(refresh.step(&mut io, &frame));
            }
            assert_eq!(refresh.bytes, 139 * mask.count_ones());
            let expected: Vec<_> = full
                .packets
                .iter()
                .enumerate()
                .filter(|(i, _)| mask & (8 >> (i / 4)) != 0)
                .map(|(_, p)| p.clone())
                .collect();
            assert_eq!(io.packets, expected);
            assert!(!io.active);
        }
    }

    #[cfg(feature = "player")]
    #[test]
    fn selection_flips_only_after_both_rows_are_complete() {
        let frame = Framebuffer::hello();
        let mut io = Mock::new();
        assert!(show_with(&mut io, &Framebuffer::default()));
        for visible in [false, true] {
            io.packets.clear();
            let mut change = Refresh::display(6, true, visible);
            assert!(change.staged());
            while !change.complete() {
                assert!(change.step(&mut io, &frame));
            }
            assert_eq!(change.target_bank(), !visible);
            assert_eq!(io.packets.len(), 17);
            for i in 0..4 {
                assert_eq!(
                    io.packets[4 * i + 2],
                    [0x78, 0, 0xb0 + 4 * u8::from(!visible) + i as u8]
                );
                assert_eq!(io.packets[4 * i + 3].len(), 130);
            }
            assert_eq!(io.packets[16], [0x78, 0, if visible { 0x40 } else { 0x60 }]);
            io.packets.clear();
            let mut header = Refresh::display(1, false, !visible);
            while !header.complete() {
                assert!(header.step(&mut io, &frame));
            }
            assert_eq!(io.packets.len(), 4);
            assert_eq!(io.packets[2], [0x78, 0, if visible { 0xb3 } else { 0xb7 }]);
        }
    }

    #[test]
    fn nack_stops_immediately_and_releases_lines() {
        // Reject every byte through pump and display enable (8D, 14, AF),
        // then sample failures during the first and last page transfers.
        for index in (1..=27 * 3).chain([100, 637]) {
            let mut io = Mock::new();
            io.nack_at = Some(index);
            assert!(!show_with(&mut io, &Framebuffer::default()));
            assert_eq!(io.acknowledgements, index);
            if index <= 27 * 3 {
                assert_eq!(io.packets.len(), index.div_ceil(3));
            }
            assert!(!io.active);
            assert_eq!(io.dir & LINES, 0);
        }
    }

    #[test]
    fn stop_requires_clock_high_before_releasing_data() {
        let mut io = Mock::new();
        io.hold_stop_clock = true;
        let mut bus = Bus(&mut io);
        bus.prepare();
        assert_eq!(bus.write(0x3c, &[]), Err(()));
        assert_eq!(bus.idle(), Ok(()));
        assert_eq!(io.packets, [Vec::from([0x78])]);
        assert_eq!(io.dir & LINES, 0);
    }

    #[test]
    fn busy_bus_has_no_start() {
        for line in [SCL, SDA] {
            let mut io = Mock::new();
            io.stuck_low = line;
            assert!(!show_with(&mut io, &Framebuffer::default()));
            assert!(io.packets.is_empty());
            assert_eq!(io.dir & LINES, 0);
        }
    }
}
