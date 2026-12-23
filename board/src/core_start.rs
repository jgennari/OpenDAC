//! Opt-in, non-audio CAL-core qualification. The caller supplies the backend.

use core::{num::NonZeroU32, ops::Range};

use crate::decode_core::boot::{BootImage, VECTOR_BASE};

const CRU: u32 = 0x4018_0000;
const GATES: [u32; 8] = [0x80, 0x8c, 0x90, 0x94, 0x98, 0x9c, 0xa0, 0xa4];
const RESETS: [u32; 3] = [0xc4, 0xc8, 0xcc];
const GATE0: u32 = CRU + GATES[0];
const RESET3: u32 = CRU + RESETS[2];
const CAL_BIT: u32 = 1 << 2;
const MASK: u32 = CAL_BIT << 16;
const PMU_POWER_REQUEST: u32 = 0x5002_000c;
const PMU_POWER_STATUS: u32 = 0x5002_0010;
const CAL_STATUS: u32 = 0x5001_00e4;
const CPU_ID: u32 = 0x5001_00fc;
const READY: u32 = u32::from_le_bytes(*b"CALB");

/// First HIGHRAM0 page. The existing boot image occupies the beginning.
pub const HIGH_RESERVATION: Range<u32> = VECTOR_BASE..VECTOR_BASE + 0x1000;
/// Descending stack in the second half of the reserved page.
pub const STACK: Range<u32> = VECTOR_BASE + 0x800..HIGH_RESERVATION.end;
/// Standalone probe's line inside the CPU-tested scratch window. Reserve
/// against player, DMA and loader use throughout the attempt.
pub const MARKER_LINE: Range<u32> = 0x0300_7fe0..0x0300_8000;

const _: () = assert!(VECTOR_BASE + core::mem::size_of::<BootImage>() as u32 <= STACK.start);

pub trait ReadRegisters {
    /// Ordered, bounded word read at an absolute register address.
    fn read_register(&mut self, address: u32) -> u32;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    PmuOrGrfInaccessible,
    WrongCore,
    CoreAlreadyReleased,
    HighDomainOff,
    MemoryPathGatedOrReset,
    ClockProfile,
    InvalidImage,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Handoff {
    pub apll: [u32; 3],
    pub mode: u32,
    pub clock_select: u32,
    /// CRU gate registers 0, 3, 4, 5, 6, 7, 8 and 9, in that order.
    pub gates: [u32; 8],
    /// CRU reset registers 1, 2 and 3, in that order.
    pub resets: [u32; 3],
    /// PMU power-down request and status. Absent when the path is gated.
    pub power: Option<[u32; 2]>,
    /// CPU ID and CAL status. Absent when the path is gated.
    pub core: Option<[u32; 2]>,
}

impl Handoff {
    /// Read configuration and status only, guarding the PMU/GRF accesses
    /// with their documented parent clocks, bridge and peripheral states.
    pub fn capture(io: &mut impl ReadRegisters) -> Self {
        let gates = GATES.map(|offset| io.read_register(CRU + offset));
        let resets = RESETS.map(|offset| io.read_register(CRU + offset));
        let pmu_bus = gates[0] & ((1 << 13) | (1 << 6)) == 0
            && gates[6] & 1 == 0
            && resets[2] & (1 << 3) == 0;
        let power = (pmu_bus && gates[3] & 1 == 0 && resets[2] & (1 << 5) == 0)
            .then(|| [PMU_POWER_REQUEST, PMU_POWER_STATUS].map(|reg| io.read_register(reg)));
        let core = (pmu_bus && gates[3] & (1 << 3) == 0)
            .then(|| [CPU_ID, CAL_STATUS].map(|reg| io.read_register(reg)));
        Self {
            apll: [0, 4, 8].map(|offset| io.read_register(CRU + offset)),
            mode: io.read_register(CRU + 0x10),
            clock_select: io.read_register(CRU + 0x14),
            gates,
            resets,
            power,
            core,
        }
    }

    pub fn validate(&self) -> Result<(), Refusal> {
        let (Some([request, status]), Some([cpu_id, _])) = (self.power, self.core) else {
            return Err(Refusal::PmuOrGrfInaccessible);
        };
        if cpu_id != 0 {
            return Err(Refusal::WrongCore);
        }
        if self.resets[2] & CAL_BIT == 0 {
            return Err(Refusal::CoreAlreadyReleased);
        }
        if request & 2 != 0 || status & 3 != 0 {
            return Err(Refusal::HighDomainOff);
        }

        // Conservative dependencies for HIGHRAM0, SYSRAM0/1, the matrices
        // and the cross-domain bridge. Reject gated or reset dependencies.
        if self.gates[0] & (1 << 3) != 0
            || self.gates[1] & 0x1ff != 0
            || self.gates[2] & 0x1600 != 0
            // The RX224 mirror uses an additional 32 KiB block. Require
            // the entire gate field and the interface to be clear.
            || self.gates[2] & 0x01ff != 0
            || self.gates[4] & 0x1ff != 0
            || self.gates[5] & 0x1dff != 0
            || self.gates[7] & 0x180 != 0
            || self.resets[0] & (1 << 3) != 0
            || self.resets[1] & 5 != 0
            || self.resets[2] & (1 << 6) != 0
        {
            return Err(Refusal::MemoryPathGatedOrReset);
        }

        // Use the observed 48 MHz USB Loader profile for the first trial.
        if self.apll != [0x4020, 0x9501, 1]
            || self.mode & 0x3f01 != 1
            || self.clock_select != 0x0330
        {
            return Err(Refusal::ClockProfile);
        }
        Ok(())
    }
}

pub trait ProbeIo: ReadRegisters {
    /// A single ordered, upper-half-masked CRU write.
    fn write_cru(&mut self, address: u32, masked: u32);
    /// Coherent SRAM read with acquire ordering.
    fn read_sram(&mut self, address: u32) -> u32;
    fn write_sram(&mut self, address: u32, word: u32);
    /// Complete preceding memory and register accesses with platform barriers
    /// and allow at least 5 µs for reset propagation before any gate transition.
    fn synchronize_and_settle(&mut self);
    /// Monotonic wrapping ticks from Core A with a known, stable period.
    fn ticks(&mut self) -> u32;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Ready,
    ClockGateReadback(u32),
    ResetReadback(u32),
    SramReadback(u32),
    UnexpectedMarker(u32),
    CoreFault(u32),
    Timeout { marker: u32, status: u32 },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cleanup {
    Restored,
    ResetUnconfirmed(u32),
    GateUnconfirmed(u32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Report {
    pub outcome: Outcome,
    pub cleanup: Cleanup,
}

/// Run one qualification attempt and recover the inherited CAL reset/gate.
/// The deadline starts after reset release settles. The poll cap also bounds
/// work if the timer stalls.
///
/// # Safety
///
/// The caller must reserve both SRAM ranges and the image's executable range,
/// serialize CRU/PMU changes, and establish bounded register and SRAM access.
/// On device use the non-audio image from probe_image and keep its RX resident.
/// Quarantine the allocations if cleanup reports an unconfirmed state.
#[allow(unsafe_code)]
pub unsafe fn run_probe(
    io: &mut impl ProbeIo,
    image: &BootImage,
    rx: Range<u32>,
    timeout_ticks: NonZeroU32,
    max_polls: NonZeroU32,
) -> Result<Report, Refusal> {
    let words = image.words();
    let sysram = crate::memory::SYSRAM1;
    if rx.is_empty()
        || rx.start < sysram.start
        || rx.end > sysram.end
        || [words[1], words[2], words[256]].iter().any(|pc| {
            let address = pc & !1;
            pc & 1 == 0 || address < rx.start || address.saturating_add(2) > rx.end
        })
        || words[0] != STACK.end
        || words[257] != MARKER_LINE.start
    {
        return Err(Refusal::InvalidImage);
    }
    let handoff = Handoff::capture(io);
    handoff.validate()?;

    let gate = handoff.gates[0] & CAL_BIT;
    let outcome = attempt(io, image, gate, timeout_ticks, max_polls);
    let cleanup = restore(io, gate);
    Ok(Report { outcome, cleanup })
}

fn attempt(
    io: &mut impl ProbeIo,
    image: &BootImage,
    gate: u32,
    timeout_ticks: NonZeroU32,
    max_polls: NonZeroU32,
) -> Outcome {
    if gate != 0 {
        io.write_cru(GATE0, MASK);
        io.synchronize_and_settle();
        let gate = io.read_register(GATE0);
        if gate & CAL_BIT != 0 {
            return Outcome::ClockGateReadback(gate);
        }
    }
    let reset = io.read_register(RESET3);
    if reset & CAL_BIT == 0 {
        return Outcome::ResetReadback(reset);
    }

    io.write_sram(MARKER_LINE.start, 0);
    for (index, word) in image.words().iter().enumerate() {
        io.write_sram(VECTOR_BASE + index as u32 * 4, *word);
    }
    io.synchronize_and_settle();
    if io.read_sram(MARKER_LINE.start) != 0 {
        return Outcome::SramReadback(MARKER_LINE.start);
    }
    for (index, word) in image.words().iter().enumerate() {
        let address = VECTOR_BASE + index as u32 * 4;
        if io.read_sram(address) != *word {
            return Outcome::SramReadback(address);
        }
    }
    io.write_cru(RESET3, MASK);
    io.synchronize_and_settle();
    let reset = io.read_register(RESET3);
    if reset & CAL_BIT != 0 {
        return Outcome::ResetReadback(reset);
    }

    let start = io.ticks();
    let (mut marker, mut status) = (0, 0);
    for _ in 0..max_polls.get() {
        if io.ticks().wrapping_sub(start) >= timeout_ticks.get() {
            break;
        }
        status = io.read_register(CAL_STATUS);
        if status & 0xc != 0 {
            return Outcome::CoreFault(status);
        }
        marker = io.read_sram(MARKER_LINE.start);
        match marker {
            READY => return Outcome::Ready,
            0 => {}
            _ => return Outcome::UnexpectedMarker(marker),
        }
    }
    Outcome::Timeout { marker, status }
}

fn restore(io: &mut impl ProbeIo, original_gate: u32) -> Cleanup {
    if io.read_register(RESET3) & CAL_BIT == 0 {
        io.write_cru(RESET3, MASK | CAL_BIT);
        io.synchronize_and_settle();
    }
    let reset = io.read_register(RESET3);
    if reset & CAL_BIT == 0 {
        return Cleanup::ResetUnconfirmed(reset);
    }

    if io.read_register(GATE0) & CAL_BIT != original_gate {
        io.write_cru(GATE0, MASK | original_gate);
        io.synchronize_and_settle();
    }
    let gate = io.read_register(GATE0);
    if gate & CAL_BIT != original_gate {
        return Cleanup::GateUnconfirmed(gate);
    }
    Cleanup::Restored
}

#[cfg(all(target_arch = "arm", target_os = "none"))]
#[allow(unsafe_code)]
mod arm {
    use core::{
        ptr::{read_volatile, write_volatile},
        sync::atomic::{AtomicU32, Ordering},
    };

    use super::*;
    use crate::decode_core::boot::{
        InvalidBootImage, PROBE_READY, image_for, park, probe_entry, synchronize_before_release,
    };

    const _: () = assert!(READY == PROBE_READY);

    struct Hardware<T, S> {
        ticks: T,
        settle: S,
    }

    impl<T, S> ReadRegisters for Hardware<T, S> {
        fn read_register(&mut self, address: u32) -> u32 {
            // SAFETY: constructed only by the explicit handoff/probe entry.
            unsafe { read_volatile(address as *const u32) }
        }
    }

    impl<T: FnMut() -> u32, S: FnMut()> ProbeIo for Hardware<T, S> {
        fn write_cru(&mut self, address: u32, masked: u32) {
            // SAFETY: the probe only writes the documented CAL bit.
            unsafe { write_volatile(address as *mut u32, masked) };
        }

        fn read_sram(&mut self, address: u32) -> u32 {
            // SAFETY: the probe reserves the marker and HIGHRAM0 image.
            unsafe {
                if address == MARKER_LINE.start {
                    (&*(address as *const AtomicU32)).load(Ordering::Acquire)
                } else {
                    read_volatile(address as *const u32)
                }
            }
        }

        fn write_sram(&mut self, address: u32, word: u32) {
            // SAFETY: the probe initializes both ranges with CAL in reset.
            // The marker's atomic accesses follow initialization.
            unsafe { write_volatile(address as *mut u32, word) };
        }

        fn synchronize_and_settle(&mut self) {
            synchronize_before_release();
            (self.settle)();
        }

        fn ticks(&mut self) -> u32 {
            (self.ticks)()
        }
    }

    /// Read-only NanoD handoff snapshot for a standalone diagnostic.
    ///
    /// # Safety
    ///
    /// Run on Core A with the CRU accessible. Serialize clock and power
    /// changes for the duration of the snapshot.
    pub unsafe fn capture_hardware() -> Handoff {
        Handoff::capture(&mut Hardware {
            ticks: (),
            settle: (),
        })
    }

    /// Perform a one-shot hardware trial with the built-in non-audio image.
    /// Supply a stable tick source and a bounded settling delay.
    ///
    /// # Safety
    ///
    /// Meet all run_probe requirements, including exclusive RAM ownership
    /// and coherent, bounded access on this particular handoff. Run on Core A.
    /// The callbacks must leave the reserved resources alone. The settle
    /// callback must wait at least 5 µs and allow propagation before the
    /// next operation. Keep allocations quarantined on unconfirmed cleanup.
    pub unsafe fn run_hardware_probe(
        rx: Range<u32>,
        timeout_ticks: NonZeroU32,
        max_polls: NonZeroU32,
        ticks: impl FnMut() -> u32,
        settle: impl FnMut(),
    ) -> Result<Report, Refusal> {
        let image = probe_image().map_err(|_| Refusal::InvalidImage)?;
        // SAFETY: the caller supplies the verified handoff and reservations.
        unsafe {
            run_probe(
                &mut Hardware { ticks, settle },
                &image,
                rx,
                timeout_ticks,
                max_polls,
            )
        }
    }

    pub fn probe_image() -> Result<BootImage, InvalidBootImage> {
        image_for(STACK.end, checked_entry, MARKER_LINE.start)
    }

    unsafe extern "C" fn checked_entry(context: u32) -> ! {
        // SAFETY: preflight requires GRF accessible and its path stays reserved.
        let id = unsafe { core::ptr::read_volatile(CPU_ID as *const u32) };
        if id == 1 && context == MARKER_LINE.start {
            // SAFETY: the reserved marker word was initialized before release.
            unsafe { probe_entry(context) }
        }
        park()
    }
}

#[cfg(all(target_arch = "arm", target_os = "none"))]
pub use arm::{capture_hardware, probe_image, run_hardware_probe};

#[cfg(test)]
#[allow(unsafe_code)]
mod tests {
    extern crate std;

    use self::std::{collections::BTreeMap, vec::Vec};
    use super::*;

    const RX: Range<u32> = 0x0305_0000..0x0305_4000;

    struct Model {
        regs: BTreeMap<u32, u32>,
        ram: BTreeMap<u32, u32>,
        reads: Vec<u32>,
        writes: Vec<(u32, u32)>,
        reply: u32,
        fault: u32,
        ignore: Option<(u32, u32)>,
        corrupt: Option<u32>,
        tick: u32,
        tick_step: u32,
        polls: usize,
        dirty: bool,
    }

    impl Model {
        fn new() -> Self {
            Self {
                regs: BTreeMap::from([
                    (CRU, 0x4020),
                    (CRU + 4, 0x9501),
                    (CRU + 8, 1),
                    (CRU + 0x10, 1),
                    (CRU + 0x14, 0x0330),
                    (GATE0, CAL_BIT | 1 << 14),
                    (RESET3, CAL_BIT | 1 << 7),
                ]),
                ram: BTreeMap::from([(MARKER_LINE.start, READY)]),
                reads: Vec::new(),
                writes: Vec::new(),
                reply: READY,
                fault: 0,
                ignore: None,
                corrupt: None,
                tick: 0,
                tick_step: 1,
                polls: 0,
                dirty: false,
            }
        }

        fn run(&mut self) -> Result<Report, Refusal> {
            // SAFETY: this backend only accesses the offline model.
            unsafe {
                run_probe(
                    self,
                    &image(),
                    RX,
                    3.try_into().unwrap(),
                    8.try_into().unwrap(),
                )
            }
        }
    }

    impl ReadRegisters for Model {
        fn read_register(&mut self, address: u32) -> u32 {
            self.reads.push(address);
            if address == CAL_STATUS && self.regs[&RESET3] & CAL_BIT == 0 {
                return self.fault;
            }
            self.regs.get(&address).copied().unwrap_or(0)
        }
    }

    impl ProbeIo for Model {
        fn write_cru(&mut self, address: u32, value: u32) {
            assert!(matches!(address, GATE0 | RESET3));
            assert!(matches!(value, 0x0004_0000 | 0x0004_0004));
            self.writes.push((address, value));
            if self.ignore == Some((address, value)) {
                return;
            }
            let register = self.regs.get_mut(&address).unwrap();
            *register = (*register & !CAL_BIT) | (value & CAL_BIT);
            if (address, value) == (RESET3, MASK) {
                assert_eq!(self.regs[&GATE0] & CAL_BIT, 0);
                assert!(!self.dirty);
                assert_eq!(self.ram[&MARKER_LINE.start], 0);
                assert_eq!(self.ram[&VECTOR_BASE], STACK.end);
                self.ram.insert(MARKER_LINE.start, self.reply);
            }
        }

        fn read_sram(&mut self, address: u32) -> u32 {
            if self.regs[&RESET3] & CAL_BIT == 0 {
                assert_eq!(address, MARKER_LINE.start);
                self.polls += 1;
            }
            self.ram[&address] ^ u32::from(self.corrupt == Some(address))
        }

        fn write_sram(&mut self, address: u32, word: u32) {
            assert_ne!(self.regs[&RESET3] & CAL_BIT, 0);
            assert!(address == MARKER_LINE.start || (VECTOR_BASE..STACK.start).contains(&address));
            self.ram.insert(address, word);
            self.dirty = true;
        }

        fn synchronize_and_settle(&mut self) {
            self.dirty = false;
        }

        fn ticks(&mut self) -> u32 {
            let value = self.tick;
            self.tick = value.wrapping_add(self.tick_step);
            value
        }
    }

    fn image() -> BootImage {
        BootImage::new(
            STACK.end,
            RX.start + 0x401,
            RX.start + 0x405,
            RX.start + 0x409,
            MARKER_LINE.start,
        )
        .unwrap()
    }

    #[test]
    fn stock_masks_leave_neighboring_fields_and_restore_gate_after_reset() {
        assert_eq!((GATE0, RESET3), (0x4018_0080, 0x4018_00cc));
        let mut model = Model::new();
        assert_eq!(
            model.run(),
            Ok(Report {
                outcome: Outcome::Ready,
                cleanup: Cleanup::Restored,
            })
        );
        assert_eq!(
            model.writes,
            [
                (GATE0, MASK),
                (RESET3, MASK),
                (RESET3, MASK | CAL_BIT),
                (GATE0, MASK | CAL_BIT)
            ]
        );
        assert_eq!(model.regs[&GATE0], CAL_BIT | 1 << 14);
        assert_eq!(model.regs[&RESET3], CAL_BIT | 1 << 7);
        assert_eq!(model.ram.len(), image().words().len() + 1);

        let mut model = Model::new();
        *model.regs.get_mut(&GATE0).unwrap() &= !CAL_BIT;
        assert_eq!(model.run().unwrap().cleanup, Cleanup::Restored);
        assert_eq!(model.writes, [(RESET3, MASK), (RESET3, MASK | CAL_BIT)]);
    }

    #[test]
    fn inherited_owner_or_unavailable_paths_are_read_only() {
        for (address, value, expected) in [
            (RESET3, 0, Refusal::CoreAlreadyReleased),
            (CPU_ID, 1, Refusal::WrongCore),
            (PMU_POWER_REQUEST, 2, Refusal::HighDomainOff),
            (PMU_POWER_STATUS, 2, Refusal::HighDomainOff),
            (CRU + GATES[1], 1, Refusal::MemoryPathGatedOrReset),
            (CRU + GATES[3], 1, Refusal::PmuOrGrfInaccessible),
            (CRU + GATES[6], 1, Refusal::PmuOrGrfInaccessible),
            (CRU + 0x14, 0x8330, Refusal::ClockProfile),
        ] {
            let mut model = Model::new();
            model.regs.insert(address, value);
            assert_eq!(model.run(), Err(expected));
            assert!(model.writes.is_empty());
            assert_eq!(model.ram.len(), 1);
            if expected == Refusal::PmuOrGrfInaccessible {
                assert!(!model.reads.contains(&PMU_POWER_STATUS));
            }
        }
    }

    #[test]
    fn bad_image_and_sram_readback_prevent_release() {
        let mut model = Model::new();
        let result = unsafe {
            run_probe(
                &mut model,
                &image(),
                0..4,
                1.try_into().unwrap(),
                1.try_into().unwrap(),
            )
        };
        assert_eq!(result, Err(Refusal::InvalidImage));
        assert!(model.reads.is_empty());
        assert!(model.writes.is_empty());

        let corrupt = VECTOR_BASE + 4;
        model.corrupt = Some(corrupt);
        assert_eq!(model.run().unwrap().outcome, Outcome::SramReadback(corrupt));
        assert!(!model.writes.contains(&(RESET3, MASK)));
    }

    #[test]
    fn deadline_wraps_and_poll_cap_handles_a_stalled_timer() {
        for (step, polls) in [(1, 2), (0, 8)] {
            let mut model = Model::new();
            model.reply = 0;
            model.tick = u32::MAX;
            model.tick_step = step;
            assert_eq!(
                model.run(),
                Ok(Report {
                    outcome: Outcome::Timeout {
                        marker: 0,
                        status: 0
                    },
                    cleanup: Cleanup::Restored,
                })
            );
            assert_eq!(model.polls, polls);
        }
    }

    #[test]
    fn fault_and_unexpected_marker_trigger_cleanup() {
        let mut model = Model::new();
        model.reply = 7;
        assert_eq!(model.run().unwrap().outcome, Outcome::UnexpectedMarker(7));
        model.fault = 4;
        assert_eq!(model.run().unwrap().outcome, Outcome::CoreFault(4));
        assert_eq!(model.regs[&RESET3] & CAL_BIT, CAL_BIT);
    }

    #[test]
    fn unconfirmed_reset_leaves_gate_running() {
        let mut model = Model::new();
        model.ignore = Some((RESET3, MASK | CAL_BIT));
        let report = model.run().unwrap();
        assert_eq!(report.outcome, Outcome::Ready);
        assert_eq!(report.cleanup, Cleanup::ResetUnconfirmed(1 << 7));
        assert_eq!(model.regs[&GATE0] & CAL_BIT, 0);
        assert!(!model.writes.contains(&(GATE0, MASK | CAL_BIT)));
    }

    #[test]
    fn failed_gate_and_reset_writes_report_the_correct_phase() {
        let mut model = Model::new();
        model.ignore = Some((GATE0, MASK));
        let report = model.run().unwrap();
        assert_eq!(
            report.outcome,
            Outcome::ClockGateReadback(CAL_BIT | 1 << 14)
        );
        assert_eq!(report.cleanup, Cleanup::Restored);
        assert_eq!(model.ram.len(), 1);

        let mut model = Model::new();
        model.ignore = Some((RESET3, MASK));
        let report = model.run().unwrap();
        assert_eq!(report.outcome, Outcome::ResetReadback(CAL_BIT | 1 << 7));
        assert_eq!(report.cleanup, Cleanup::Restored);
        assert_eq!(model.polls, 0);

        let mut model = Model::new();
        model.ignore = Some((GATE0, MASK | CAL_BIT));
        let report = model.run().unwrap();
        assert_eq!(report.outcome, Outcome::Ready);
        assert_eq!(report.cleanup, Cleanup::GateUnconfirmed(1 << 14));
        assert_ne!(model.regs[&RESET3] & CAL_BIT, 0);
    }
}
