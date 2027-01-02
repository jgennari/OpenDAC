use opendac::{
    nano_layout::{COMPANION_BASE, COMPANION_END, FOREGROUND_END, FOREGROUND_START, STACK_TOP},
    playback_store::{BASE, EXTENT},
};

use super::{Failure, PAGE, Probe, idle};

const END: u32 = BASE + EXTENT as u32;
const PAGES: u32 = EXTENT as u32 / PAGE;
const GUARD_PAGES: usize = ((FOREGROUND_END - COMPANION_BASE) / PAGE) as usize;
// Corresponding page in alternate bank decodes, including the resident
// RX mirror and the HIGHRAM1 catalog. CAL is held in reset.
const ALIAS_BASES: [u32; 6] = [
    0x0305_0000,
    0x0306_0000,
    0x0308_0000,
    0x0100_0000,
    0x0102_0000,
    0x0104_0000,
];
const ALIASES: usize = GUARD_PAGES + ALIAS_BASES.len();
const WITNESSES: usize = ALIASES + 1 + 11; // scratch alias, word zero and A2..A11
const SCRATCH_PAGE: u32 = PAGES / 2;

const _: () = {
    assert!(BASE == 0x0304_0000 && END == 0x0304_8000);
    assert!(COMPANION_END <= BASE - PAGE && END + PAGE <= FOREGROUND_START);
    assert!(FOREGROUND_END == crate::memory::SYSRAM0.end);
    assert!((BASE + SCRATCH_PAGE * PAGE) ^ (1 << 18) == STACK_TOP);
};

/// Qualify the fixed screen window after validated split handoff and before
/// any staging. Call from resident code with the window exclusively reserved,
/// other bus masters retired, and clocks, reset and witnesses held stable
/// through return. The inherited idle profile includes CAL held in reset.
///
/// The backend must snapshot physical SRAM as raw words, including the gap,
/// unused arena bytes and retained contents. Those bytes need not hold
/// initialized Rust objects. All explicit reads stay within mapped SRAM and
/// omit live stacks. The backend must allow writes to witnesses for repair
/// if the candidate write affected them. If restoration cannot be verified,
/// use resident recovery.
/// A pass covers the sampled data paths, with Thumb fetch and runtime ownership
/// qualified separately.
#[inline(never)]
pub fn prove_screens(io: &mut impl Probe) -> Result<(), Failure> {
    ready(io)?;
    io.synchronize();

    // Check the A18 fold onto known scratch before probing pages that would
    // fold onto the below-stack reservation or the live MSP page.
    for index in 0..PAGES {
        let page = BASE + ((SCRATCH_PAGE + index) % PAGES) * PAGE;
        check_word(io, page)?;
        check_word(io, page + PAGE - 4)?;
        // Toggling both zero and each one-hot word catches bits stuck in
        // either state and pairs of word-address lines shorted together.
        for bit in 2..12 {
            check_word(io, page + (1 << bit))?;
        }
    }

    ready(io)
}

fn ready(io: &mut impl Probe) -> Result<(), Failure> {
    idle(io)?;
    if !io.quiescent() {
        return Err(Failure::Busy);
    }
    Ok(())
}

// Return the target itself for a missing (lower-half scratch) witness.
#[inline(never)]
fn witness(address: u32, index: usize) -> u32 {
    let offset = address - BASE;
    let lane = offset % PAGE;
    if index < GUARD_PAGES {
        COMPANION_BASE + index as u32 * PAGE + lane
    } else if index < ALIASES {
        ALIAS_BASES[index - GUARD_PAGES] + offset
    } else if index == ALIASES {
        // The lower half folds below scratch, including the live MSP page.
        if offset < SCRATCH_PAGE * PAGE {
            address
        } else {
            address ^ (1 << 18)
        }
    } else {
        let line = index - ALIASES;
        let word = if line == 1 { 0 } else { 1 << line };
        address - lane + word
    }
}

#[inline(never)]
fn check_word(io: &mut impl Probe, address: u32) -> Result<(), Failure> {
    let mut original = [0; WITNESSES];
    let saved = io.read_word(address);
    for (index, slot) in original.iter_mut().enumerate() {
        let other = witness(address, index);
        if other != address {
            *slot = io.read_word(other);
        }
    }
    let matches = |io: &mut _| {
        original.iter().enumerate().all(|(index, &word)| {
            let other = witness(address, index);
            other == address || Probe::read_word(io, other) == word
        })
    };

    io.write_word(address, !saved);
    io.synchronize();
    let readback = io.read_word(address) == !saved && matches(io);

    // A symmetric alias is restored through the candidate. If a write was
    // broadcast to a separately readable witness, repair it through its
    // own address. Once a mismatch occurs, all further writes are cleanup.
    io.write_word(address, saved);
    io.synchronize();
    let mut repaired_witness = false;
    for (index, &word) in original.iter().enumerate() {
        let other = witness(address, index);
        if other != address && io.read_word(other) != word {
            io.write_word(other, word);
            io.synchronize();
            repaired_witness = true;
        }
    }

    if io.read_word(address) != saved || (repaired_witness && !matches(io)) {
        Err(Failure::Restore)
    } else if !readback || repaired_witness {
        Err(Failure::Readback)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use self::std::{collections::BTreeMap, vec::Vec};
    use super::*;
    use crate::core_start::{ReadRegisters, Refusal};

    const FIRST_PAGE: u32 = BASE + SCRATCH_PAGE * PAGE;
    const CLKSEL1: u32 = 0x4018_0018;

    #[derive(Default)]
    struct Model {
        ram: BTreeMap<u32, u32>,
        writes: Vec<(u32, u32)>,
        ram_reads: usize,
        barriers: usize,
        busy: bool,
        bad_register: Option<(u32, u32)>,
        bad_exit_clock: bool,
        mirror: Option<(u32, u32)>,
        broadcast: Option<(u32, u32)>,
        drop_write: Option<usize>,
        bad_readback: Option<u32>,
    }

    fn initial(address: u32) -> u32 {
        address.wrapping_mul(0x9e37_79b1)
    }

    impl Model {
        fn physical(&self, address: u32) -> u32 {
            if let Some((from, to)) = self.mirror
                && address == from
            {
                return to;
            }
            address
        }

        fn validate_address(address: u32) {
            use crate::memory::{HIGHRAM0, HIGHRAM1, SYSRAM1};
            assert!(address.is_multiple_of(4));
            assert!(
                (STACK_TOP..opendac::nano_layout::PROCESS_STACK_FLOOR).contains(&address)
                    || (COMPANION_BASE..FOREGROUND_END).contains(&address)
                    || SYSRAM1.contains(&address)
                    || HIGHRAM0.contains(&address)
                    || HIGHRAM1.contains(&address),
                "unexpected access at {address:#010x}"
            );
        }

        fn store(&mut self, address: u32, value: u32) {
            Self::validate_address(address);
            if value == initial(address) {
                self.ram.remove(&address);
            } else {
                self.ram.insert(address, value);
            }
        }
    }

    impl ReadRegisters for Model {
        fn read_register(&mut self, address: u32) -> u32 {
            if let Some((register, value)) = self.bad_register
                && address == register
            {
                return value;
            }
            match address {
                0x4018_0000 => 0x4020,
                0x4018_0004 => 0x9501,
                0x4018_0008 | 0x4018_0010 => 1,
                0x4018_0014 => 0x0330,
                CLKSEL1 if self.bad_exit_clock && !self.writes.is_empty() => 0,
                CLKSEL1 => 0x0100,
                0x4018_00cc => 4, // CAL reset asserted
                _ => 0,
            }
        }
    }

    impl Probe for Model {
        fn quiescent(&mut self) -> bool {
            !self.busy
        }

        fn read_word(&mut self, address: u32) -> u32 {
            Self::validate_address(address);
            self.ram_reads += 1;
            let physical = self.physical(address);
            let value = self
                .ram
                .get(&physical)
                .copied()
                .unwrap_or_else(|| initial(physical));
            if self.bad_readback == Some(address) && self.writes.len() == 1 {
                value ^ 1
            } else {
                value
            }
        }

        fn write_word(&mut self, address: u32, value: u32) {
            self.writes.push((address, value));
            if self.drop_write == Some(self.writes.len()) {
                return;
            }
            self.store(self.physical(address), value);
            if let Some((from, to)) = self.broadcast
                && address == from
            {
                self.store(to, value);
            }
        }

        fn synchronize(&mut self) {
            self.barriers += 1;
        }
    }

    #[test]
    fn covers_both_ends_and_all_word_address_lines_in_every_page() {
        let mut io = Model::default();
        assert_eq!(prove_screens(&mut io), Ok(()));
        assert_eq!(io.writes.first().unwrap().0, FIRST_PAGE);
        assert_eq!(io.writes.len(), PAGES as usize * 12 * 2);
        assert_eq!(io.barriers, 1 + io.writes.len());
        for page in (BASE..END).step_by(PAGE as usize) {
            for offset in [0, PAGE - 4].into_iter().chain((2..12).map(|bit| 1 << bit)) {
                let address = page + offset;
                let index = io
                    .writes
                    .iter()
                    .position(|&(word, _)| word == address)
                    .unwrap();
                assert_eq!(
                    io.writes[index..index + 2],
                    [(address, !initial(address)), (address, initial(address))]
                );
            }
        }
        assert!(io.ram.is_empty());
    }

    #[test]
    fn refuses_to_touch_ram_before_quiescence_and_fabric_checks() {
        for (register, expected) in [
            (
                (0x4018_00cc, 0),
                Failure::Handoff(Refusal::CoreAlreadyReleased),
            ),
            (
                (0x4018_0090, 1),
                Failure::Handoff(Refusal::MemoryPathGatedOrReset),
            ),
            (
                (0x4018_00c8, 2),
                Failure::Handoff(Refusal::MemoryPathGatedOrReset),
            ),
            ((CLKSEL1, 0), Failure::Handoff(Refusal::ClockProfile)),
        ] {
            let mut io = Model {
                bad_register: Some(register),
                ..Model::default()
            };
            assert_eq!(prove_screens(&mut io), Err(expected));
            assert_eq!(io.ram_reads, 0);
            assert!(io.writes.is_empty());
        }

        let mut io = Model {
            busy: true,
            ..Model::default()
        };
        assert_eq!(prove_screens(&mut io), Err(Failure::Busy));
        assert_eq!(io.ram_reads, 0);
        assert!(io.writes.is_empty());
    }

    #[test]
    fn stops_at_the_first_target_readback_fault_and_restores() {
        let mut io = Model {
            bad_readback: Some(FIRST_PAGE),
            ..Model::default()
        };
        assert_eq!(prove_screens(&mut io), Err(Failure::Readback));
        assert_eq!(io.writes.len(), 2);
        assert!(io.ram.is_empty());
    }

    #[test]
    fn detects_page_and_bank_aliases_and_restores_shared_words() {
        for witness in [
            BASE,
            COMPANION_BASE,
            COMPANION_END - PAGE,
            BASE - PAGE,
            END,
            FOREGROUND_START,
            FOREGROUND_END - PAGE,
            STACK_TOP,
            0x0305_4000,
            0x0308_4000,
            0x0104_4000,
            FIRST_PAGE + 4,
        ] {
            let mut io = Model {
                mirror: Some((FIRST_PAGE, witness)),
                ..Model::default()
            };
            assert_eq!(
                prove_screens(&mut io),
                Err(Failure::Readback),
                "{witness:#010x}"
            );
            assert_eq!(
                io.writes,
                [
                    (FIRST_PAGE, !initial(witness)),
                    (FIRST_PAGE, initial(witness))
                ]
            );
            assert!(io.ram.is_empty());
        }
    }

    #[test]
    fn detects_a_short_between_nonzero_address_lines() {
        let from = FIRST_PAGE + 4;
        let to = FIRST_PAGE + 8;
        let mut io = Model {
            mirror: Some((from, to)),
            ..Model::default()
        };
        assert_eq!(prove_screens(&mut io), Err(Failure::Readback));
        assert_eq!(io.writes.len(), 6);
        assert_eq!(io.writes[5], (from, initial(to)));
        assert!(io.ram.is_empty());
    }

    #[test]
    fn restores_a_witness_with_a_different_original_after_broadcast() {
        let from = FIRST_PAGE + PAGE - 4;
        let to = FOREGROUND_END - 4;
        let mut io = Model {
            broadcast: Some((from, to)),
            ..Model::default()
        };
        assert_eq!(prove_screens(&mut io), Err(Failure::Readback));
        assert_eq!(io.writes.len(), 5);
        assert_eq!(io.writes[4], (to, initial(to)));
        assert!(io.ram.is_empty());
    }

    #[test]
    fn reports_unverified_restoration_of_candidate_or_witness() {
        let mut io = Model {
            drop_write: Some(2),
            ..Model::default()
        };
        assert_eq!(prove_screens(&mut io), Err(Failure::Restore));
        assert_eq!(io.writes[1], (FIRST_PAGE, initial(FIRST_PAGE)));

        let mut io = Model {
            broadcast: Some((FIRST_PAGE, FOREGROUND_START)),
            drop_write: Some(3),
            ..Model::default()
        };
        assert_eq!(prove_screens(&mut io), Err(Failure::Restore));
        assert_eq!(io.writes[2], (FOREGROUND_START, initial(FOREGROUND_START)));
    }

    #[test]
    fn rechecks_fabric_after_all_words_are_restored() {
        let mut io = Model {
            bad_exit_clock: true,
            ..Model::default()
        };
        assert_eq!(
            prove_screens(&mut io),
            Err(Failure::Handoff(Refusal::ClockProfile))
        );
        assert!(io.ram.is_empty());
    }
}
