//! Exercise the player's exact cutoff sequence with readback failures.
#[path = "../src/bin/player/device/cutoff.rs"]
mod cutoff;
use cutoff::{Bus, Cutoff};
use opendac_board::registers::{GPIO2_BASE, GRF_GPIO2A_IOMUX, NVIC_ICER, NVIC_ISER};
use std::collections::BTreeMap;

const GATE: u32 = 0x4018_00a0;
const WDT: u32 = 0x4012_0000;
const USB: u32 = 0x5001_00e8;
const BUTTON: u32 = GPIO2_BASE + 0x50;

struct Model {
    regs: BTreeMap<u32, u32>,
    writes: Vec<(u32, u32)>,
    ignore: Option<u32>,
}

impl Model {
    fn new() -> Self {
        Self {
            regs: [
                (GPIO2_BASE, 0x10040),
                (GPIO2_BASE + 4, 0x40),
                (NVIC_ISER, 0x101),
                (WDT, 0x17),
                (GATE, 4),
            ]
            .into(),
            writes: vec![],
            ignore: None,
        }
    }
}

impl Bus for Model {
    fn read(&self, addr: u32) -> u32 {
        if addr == WDT {
            assert_eq!(self.read(GATE) & 0x8000, 0);
        }
        self.regs.get(&addr).copied().unwrap_or(0)
    }
    fn write(&mut self, addr: u32, value: u32) {
        self.writes.push((addr, value));
        if Some(addr) == self.ignore {
            return;
        }
        match addr {
            NVIC_ICER => {
                self.regs.insert(NVIC_ISER, self.read(NVIC_ISER) & !value);
            }
            GATE => {
                let mask = value >> 16;
                self.regs
                    .insert(addr, self.read(addr) & !mask | value & mask);
            }
            _ => {
                self.regs.insert(addr, value);
            }
        }
    }
}

#[test]
fn one_shot_preserves_other_outputs_and_stops_watchdog_before_delay() {
    let mut m = Model::new();
    let mut c = Cutoff::default();
    assert!(c.poll(&mut m, 0) && m.writes.is_empty());
    c = Cutoff::Pending;
    assert!(c.poll(&mut m, 23));
    assert!(c.poll(&mut m, 1_000_022));
    assert_eq!(
        m.writes,
        [(NVIC_ICER, 256), (WDT, 0x16), (GATE, 0x8000_8000)]
    );
    assert!(c.poll(&mut m, 1_000_023));
    assert!(c.poll(&mut m, 9_000_000));
    assert_eq!(m.writes.len(), 4);
    assert_eq!(m.writes[3], (GPIO2_BASE, 0x10000));
}

#[test]
fn usb_or_button_restarts_settling_even_with_watchdog_gated() {
    for (addr, value) in [(USB, 2), (BUTTON, 32)] {
        let mut m = Model::new();
        let mut c = Cutoff::Pending;
        assert!(c.poll(&mut m, 0));
        m.regs.insert(addr, value);
        assert!(c.poll(&mut m, 1_000_000));
        m.regs.remove(&addr);
        assert!(c.poll(&mut m, 2_000_000));
        assert!(c.poll(&mut m, 2_999_999));
        assert_eq!(m.read(GPIO2_BASE), 0x10040);
        assert!(c.poll(&mut m, 3_000_000));
        assert_eq!(m.read(GPIO2_BASE), 0x10000);
    }
}

#[test]
fn mismatches_block_cutoff() {
    for addr in [NVIC_ICER, WDT, GATE, GPIO2_BASE] {
        let mut m = Model::new();
        m.ignore = Some(addr);
        let mut c = Cutoff::Pending;
        assert!(!c.poll(&mut m, 0) || !c.poll(&mut m, 1_000_000));
        assert_eq!(m.read(GPIO2_BASE), 0x10040);
    }
    for (addr, value) in [
        (GRF_GPIO2A_IOMUX, 0x1000),
        (GPIO2_BASE + 4, 0),
        (GPIO2_BASE, 0),
    ] {
        let mut m = Model::new();
        m.regs.insert(addr, value);
        assert!(!Cutoff::Pending.poll(&mut m, 0));
        assert!(m.writes.is_empty());
    }
}

#[test]
fn usb_restart_requires_a_fresh_continuous_three_second_hold() {
    let mut bus = Model::new();
    let mut restart = cutoff::UsbRestart::default();
    let mut poll = |now, usb, down| {
        bus.regs.insert(USB, if usb { 2 } else { 0 });
        bus.regs.insert(BUTTON, if down { 1 << 5 } else { 0 });
        restart.poll(&bus, now)
    };
    assert!(!poll(0, true, true));
    assert!(!poll(4_000_000, true, true));
    assert!(!poll(4_010_000, true, false));
    assert!(!poll(4_011_000, true, true)); // switch bounce
    assert!(!poll(7_011_000, true, true));
    assert!(!poll(7_020_000, true, false));
    assert!(!poll(7_040_000, true, true));
    assert!(!poll(9_900_000, true, false));
    assert!(!poll(9_920_000, true, true));
    assert!(!poll(10_040_000, true, true));
    assert!(!poll(12_900_000, false, true));
    assert!(!poll(13_000_000, true, true));
    assert!(!poll(13_100_000, true, false));
    assert!(!poll(13_120_000, true, true));
    assert!(!poll(16_119_999, true, true));
    assert!(poll(16_120_000, true, true));
    assert!(bus.writes.is_empty());
}
