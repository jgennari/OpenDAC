use opendac_board::{
    core_start::{ReadRegisters, Refusal},
    library::highram::{Bounds, END, Failure, Probe, START, prove},
};
use std::collections::BTreeMap;

const CRU: u32 = 0x4018_0000;
const PMU: u32 = 0x5002_0000;

fn bounds() -> Bounds {
    Bounds {
        start: START,
        end: END,
        cal_source: 0x0302_4000,
        cal_limit: 0x0303_0000,
        cal_base: 0x0102_8000,
        cal_end: 0x0103_4000,
    }
}

#[derive(Default)]
struct Model {
    registers: BTreeMap<u32, u32>,
    memory: BTreeMap<u32, u32>,
    alias: Option<(u32, u32)>,
    accesses: usize,
    stores: usize,
    busy: bool,
    drop_store: Option<usize>,
}

impl Model {
    fn location(&self, address: u32) -> u32 {
        match self.alias {
            Some((from, to)) if from == address => to,
            _ => address,
        }
    }

    fn initial(address: u32) -> u32 {
        address.rotate_left(11)
    }
}

impl ReadRegisters for Model {
    fn read_register(&mut self, address: u32) -> u32 {
        self.registers
            .get(&address)
            .copied()
            .unwrap_or_else(|| match address - CRU {
                0 => 0x4020,
                4 => 0x9501,
                8 | 0x10 => 1,
                0x14 => 0x0330,
                0x18 => 0x0100,
                0xcc => 4,
                _ => 0,
            })
    }
}

impl Probe for Model {
    fn quiescent(&mut self) -> bool {
        !self.busy
    }

    fn read_word(&mut self, address: u32) -> u32 {
        self.accesses += 1;
        assert!(address.is_multiple_of(4));
        assert!(
            (0x0100_0000..0x0106_0000).contains(&address)
                || (0x0302_4000..0x0303_c000).contains(&address)
        );
        let address = self.location(address);
        self.memory
            .get(&address)
            .copied()
            .unwrap_or_else(|| Self::initial(address))
    }

    fn write_word(&mut self, address: u32, value: u32) {
        assert!((START..END).contains(&address));
        self.accesses += 1;
        self.stores += 1;
        if self.drop_store != Some(self.stores) {
            self.memory.insert(self.location(address), value);
        }
    }

    fn synchronize(&mut self) {}
}

#[test]
fn checks_every_page_and_restores_retained_words_on_each_boot() {
    let mut model = Model::default();
    let first = START;
    let last = END - 4;
    for (address, value) in [(first, 0x1234), (last, 0xfedc_ba98)] {
        model.memory.insert(address, value);
    }
    for _ in 0..2 {
        assert_eq!(prove(&mut model, bounds()), Ok(()));
        assert_eq!(model.memory[&first], 0x1234);
        assert_eq!(model.memory[&last], 0xfedc_ba98);
        for address in (START..END).step_by(4096) {
            assert!(model.memory.contains_key(&address));
            assert!(model.memory.contains_key(&(address + 4092)));
        }
    }
}

#[test]
fn refuses_invalid_bounds_before_any_sram_access() {
    for broken in [
        Bounds {
            end: END + 4,
            ..bounds()
        },
        Bounds {
            start: 0x0302_4000,
            ..bounds()
        },
        Bounds {
            cal_end: START + 4,
            ..bounds()
        },
        Bounds {
            cal_limit: 0x0303_0004,
            cal_end: 0x0103_4004,
            ..bounds()
        },
    ] {
        let mut model = Model::default();
        assert_eq!(prove(&mut model, broken), Err(Failure::Bounds));
        assert_eq!(model.accesses, 0);
    }
}

#[test]
fn refuses_power_clock_reset_and_active_audio_before_sram_access() {
    for (address, value, fault) in [
        (PMU + 0x0c, 2, Refusal::HighDomainOff),
        (PMU + 0x10, 2, Refusal::HighDomainOff),
        (CRU + 0x8c, 1, Refusal::MemoryPathGatedOrReset),
        (CRU + 0x90, 1 << 7, Refusal::MemoryPathGatedOrReset),
        (CRU + 0xc8, 2, Refusal::MemoryPathGatedOrReset),
        (CRU + 0xcc, 0, Refusal::CoreAlreadyReleased),
        (CRU + 0x18, 0, Refusal::ClockProfile),
    ] {
        let mut model = Model::default();
        model.registers.insert(address, value);
        assert_eq!(prove(&mut model, bounds()), Err(Failure::Handoff(fault)));
        assert_eq!(model.accesses, 0);
    }
    let mut model = Model {
        busy: true,
        ..Model::default()
    };
    assert_eq!(prove(&mut model, bounds()), Err(Failure::Busy));
    assert_eq!(model.accesses, 0);
}

#[test]
fn rejects_and_restores_aliases_including_cal_and_upper_guard() {
    for other in [
        START + 0x1000,
        START + 4,
        START - 0x1000,
        END,
        0x0102_8000,
        0x0100_3000,
        0x0302_4000,
        0x0303_0000,
    ] {
        let mut model = Model {
            alias: Some((START, other)),
            ..Model::default()
        };
        assert_eq!(prove(&mut model, bounds()), Err(Failure::Readback));
        assert_eq!(model.memory[&other], Model::initial(other));
    }
}

#[test]
fn rejects_low_address_alias_inside_peq_tail() {
    let last_page = END - 4096;
    let neighbor = last_page + 128;
    let mut model = Model {
        alias: Some((last_page, neighbor)),
        ..Model::default()
    };
    assert_eq!(prove(&mut model, bounds()), Err(Failure::Readback));
    assert_eq!(model.memory[&neighbor], Model::initial(neighbor));
}

#[test]
fn refuses_failed_marker_or_restore_readback() {
    for (store, failure) in [(1, Failure::Readback), (2, Failure::Restore)] {
        let mut model = Model {
            drop_store: Some(store),
            ..Model::default()
        };
        assert_eq!(prove(&mut model, bounds()), Err(failure));
        assert_eq!(model.stores, 2);
    }
}

#[test]
fn failed_alias_restore_leaves_companion_word_corrupt() {
    let companion = 0x0303_0000;
    let mut model = Model {
        alias: Some((START, companion)),
        drop_store: Some(2),
        ..Model::default()
    };
    assert_eq!(prove(&mut model, bounds()), Err(Failure::Restore));
    assert_eq!(model.memory[&companion], !Model::initial(companion));
}
