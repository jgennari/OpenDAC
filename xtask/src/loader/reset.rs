//! Run the resident startup gate on the bytes delivered by the saved Loader.

use super::{Bus, COMPANION, Cpu, Memory, PLAYER, VTOR, nano};
use crate::elf::{Elf, SHN_UNDEF};
use opendac::nano_layout::{
    CORE_A_EXTENSION_BASE, CRASH_BASE, CRASH_SESSION_OFFSET, PROCESS_STACK_TOP, STACK_FLOOR,
};

const REMAP: u32 = 0x5001_00c4;
const LOADER_REQUEST: u32 = 0x5002_004c;
const AIRCR: u32 = 0xe000_ed0c;
const RECOVERY: [(u32, u32); 4] = [
    (REMAP, 1 << 24),
    (VTOR, 0),
    (LOADER_REQUEST, 0xffff_18af),
    (AIRCR, 0x05fa_0004),
];

#[derive(Clone, Copy)]
pub(super) struct Points {
    approved: u32,
    idle: u32,
    entry: u32,
}

impl Points {
    pub(super) fn parse(raw: &[u8]) -> Result<Self, String> {
        let elf = Elf::parse(raw)?;
        let symbol = |name, range: std::ops::Range<u32>| match elf.symbols_named(name).as_slice() {
            [s] if s.shndx != SHN_UNDEF && s.value & 1 == 1 && range.contains(&(s.value & !1)) => {
                Ok(s.value & !1)
            }
            _ => Err(format!("missing or out-of-range Thumb symbol {name}")),
        };
        Ok(Self {
            approved: symbol("companion_validated", PLAYER)?,
            idle: symbol("idle", PLAYER)?,
            entry: symbol("companion_entry", CORE_A_EXTENSION_BASE..COMPANION.end)?,
        })
    }

    pub(super) fn verify(self, cpu: &Cpu, memory: &Memory) -> Result<(), String> {
        for damage in [
            None,
            Some(COMPANION.start),
            Some(CORE_A_EXTENSION_BASE - 1),
            Some(CORE_A_EXTENSION_BASE),
            Some(COMPANION.end - 1),
        ] {
            let mut cpu = cpu.clone();
            let mut bus = ResetBus {
                memory: memory.clone(),
                recovery: Vec::new(),
                entry: None,
            };
            bus.memory.accesses = None;
            if let Some(address) = damage {
                bus.memory.region(address, 1)?[0] ^= 1;
            }

            for _ in 0..200_000 {
                if [self.approved, self.idle].contains(&cpu.pc()) {
                    break;
                }
                cpu.step(&mut bus)?;
            }
            match damage {
                Some(address) => nano::require(
                    cpu.pc() == self.idle && bus.recovery == RECOVERY,
                    &format!("Reset failed to request Loader after damage at {address:#010x}"),
                )?,
                None => {
                    nano::require(
                        cpu.pc() == self.approved && bus.recovery.is_empty(),
                        "Reset did not approve the intact companion",
                    )?;
                    cpu.step(&mut bus)?;
                    nano::require(
                        cpu.pc() == self.entry,
                        "validated Reset skipped extension entry",
                    )?;
                    bus.entry = Some(self.entry);
                    cpu.step(&mut bus)?;
                    nano::require(
                        PLAYER.contains(&cpu.pc()),
                        "extension entry missed resident foreground",
                    )?;
                }
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn verify_probe_recheck(self, raw: &[u8], memory: &Memory) {
        let elf = Elf::parse(raw).unwrap();
        let recheck = elf.symbols_named("recheck_companion")[0].value;
        assert!(recheck & 1 == 1 && PLAYER.contains(&(recheck & !1)));

        for (damage, restore_failed) in [
            (None, false),
            (Some(COMPANION.start), false),
            (Some(CORE_A_EXTENSION_BASE), false),
            (None, true),
        ] {
            let mut bus = ResetBus {
                memory: memory.clone(),
                recovery: Vec::new(),
                entry: None,
            };
            if let Some(address) = damage {
                bus.memory.region(address, 1).unwrap()[0] ^= 1;
            }
            // Model the call after the probe with interrupts initially enabled.
            // The resident approved point serves as the return sentinel.
            let mut cpu = Cpu::new(opendac::nano_layout::PROCESS_STACK_TOP, recheck);
            cpu.write_register(0, u32::from(restore_failed));
            cpu.write_register(14, self.approved | 1);
            for _ in 0..200_000 {
                if [self.approved, self.idle].contains(&cpu.pc()) {
                    break;
                }
                cpu.step(&mut bus).unwrap();
            }
            if damage.is_some() || restore_failed {
                assert_eq!(
                    cpu.pc(),
                    self.idle,
                    "{damage:?}, restore_failed={restore_failed}"
                );
                assert_eq!(bus.recovery, RECOVERY);
            } else {
                assert_eq!(cpu.pc(), self.approved);
                assert!(bus.recovery.is_empty());
            }
        }
    }
}

struct ResetBus {
    memory: Memory,
    recovery: Vec<(u32, u32)>,
    entry: Option<u32>,
}

impl Bus for ResetBus {
    fn fetch16(&mut self, address: u32) -> Result<u16, String> {
        nano::require(
            PLAYER.contains(&address)
                || self
                    .entry
                    .is_some_and(|entry| (entry..entry + 4).contains(&address)),
            "Reset fetch outside resident RX or validated entry",
        )?;
        Ok(self.memory.read(address, 2)? as u16)
    }

    fn read(&mut self, address: u32, size: u32) -> Result<u32, String> {
        self.memory.read(address, size)
    }

    fn write(&mut self, address: u32, size: u32, value: u32) -> Result<(), String> {
        nano::require(size == 4, "unexpected Reset write size")?;
        match address {
            REMAP | LOADER_REQUEST | AIRCR => {
                self.recovery.push((address, value));
                Ok(())
            }
            VTOR => {
                if value == 0 {
                    self.recovery.push((address, value));
                }
                self.memory.write(address, size, value)
            }
            _ if (STACK_FLOOR..PROCESS_STACK_TOP).contains(&address)
                || address == CRASH_BASE + CRASH_SESSION_OFFSET =>
            {
                self.memory.write(address, size, value)
            }
            _ => Err(format!("unexpected Reset write at {address:#010x}")),
        }
    }
}
