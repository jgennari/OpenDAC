#![cfg(test)]

mod abi;

use abi::*;
use opendac_thumb::{Bus, Cpu};
use std::path::Path;

const STACK_BYTES: u32 = 4096;
const STACK: u32 = STACK_TOP - STACK_BYTES;
const LIMIT: u64 = 1_000_000;

#[derive(Clone, Copy, Debug)]
struct Fault {
    name: &'static str,
    source: FaultSource,
    rejection: Reject,
}

#[derive(Clone, Copy, Debug)]
enum FaultSource {
    Word(usize, u32),
    Payload,
    ReplaceWithA,
    Copy,
}

struct ProofBus {
    resident: Vec<u8>,
    flash: [Vec<u8>; 2],
    window: [u8; WINDOW_BYTES as usize],
    stack: [u8; STACK_BYTES as usize],
    samples: [i32; 2],
    events: Vec<(u32, u32)>,
    active: u32,
    barriers: u8,
    corrupt_copy: bool,
    copy_faults: usize,
}

fn region(address: u32, size: u32, base: u32, len: usize) -> Option<std::ops::Range<usize>> {
    let start = address.checked_sub(base)? as usize;
    let end = start.checked_add(size as usize)?;
    (end <= len).then_some(start..end)
}

impl Bus for ProofBus {
    fn fetch16(&mut self, address: u32) -> Result<u16, String> {
        for (base, data) in [(RESIDENT, self.resident.as_slice()), (WINDOW, &self.window)] {
            if let Some(range) = region(address, 2, base, data.len()) {
                return Ok(u16::from_le_bytes(data[range].try_into().unwrap()));
            }
        }
        Err(format!(
            "instruction fetch outside executable memory at {address:#010x}"
        ))
    }

    fn read(&mut self, address: u32, size: u32) -> Result<u32, String> {
        for (base, data) in [
            (RESIDENT, self.resident.as_slice()),
            (FLASH_A, &self.flash[0]),
            (FLASH_B, &self.flash[1]),
            (WINDOW, &self.window),
            (STACK, &self.stack),
        ] {
            if let Some(range) = region(address, size, base, data.len()) {
                let mut word = [0; 4];
                word[..size as usize].copy_from_slice(&data[range]);
                return Ok(u32::from_le_bytes(word));
            }
        }
        match (address.wrapping_sub(PORT), size) {
            (8, 4) => Ok(self.samples[0] as u32),
            (12, 4) => Ok(self.samples[1] as u32),
            _ => Err(format!("unmapped read at {address:#010x} ({size} bytes)")),
        }
    }

    fn write(&mut self, address: u32, size: u32, value: u32) -> Result<(), String> {
        let mut bytes = value.to_le_bytes();
        let offset = address.wrapping_sub(PORT);
        if size == 4 && matches!(offset, 0 | 4) {
            if offset == 0 && matches!(value, 0x11 | 0x12) {
                self.active = value - START;
                self.barriers = 0;
            }
            self.events.push((offset, value));
            return Ok(());
        }
        if let Some(range) = region(address, size, STACK, self.stack.len()) {
            self.stack[range].copy_from_slice(&bytes[..size as usize]);
            return Ok(());
        }
        if let Some(range) = region(address, size, WINDOW, self.window.len()) {
            self.barriers = 0;
            if self.corrupt_copy && self.active == 2 && address == WINDOW {
                bytes[0] ^= 1;
                self.copy_faults += 1;
                self.corrupt_copy = false;
            }
            self.window[range].copy_from_slice(&bytes[..size as usize]);
            return Ok(());
        }
        Err(format!(
            "unmapped or read-only write at {address:#010x} ({size} bytes)"
        ))
    }
}

fn flash_record(id: u32, payload: &[u8]) -> Vec<u8> {
    assert!((2..=WINDOW_BYTES as usize).contains(&payload.len()) && payload.len() % 2 == 0);
    let header = [
        MAGIC,
        VERSION,
        id,
        payload.len() as u32,
        ENTRY,
        crc32(payload.iter().copied()),
    ];
    let mut record: Vec<_> = header.into_iter().flat_map(u32::to_le_bytes).collect();
    record.extend_from_slice(payload);
    record.resize((HEADER_BYTES + WINDOW_BYTES) as usize, 0xff);
    record
}

fn execute(resident: &[u8], modules: [&[u8]; 2], samples: [i32; 2], fault: Option<Fault>) {
    let mut flash = [flash_record(1, modules[0]), flash_record(2, modules[1])];
    let corrupt_copy = match fault.map(|fault| fault.source) {
        Some(FaultSource::Word(offset, value)) => {
            flash[1][offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            false
        }
        Some(FaultSource::Payload) => {
            flash[1][HEADER_BYTES as usize] ^= 1;
            false
        }
        Some(FaultSource::ReplaceWithA) => {
            flash[1] = flash[0].clone();
            false
        }
        Some(FaultSource::Copy) => true,
        None => false,
    };
    let mut bus = ProofBus {
        resident: resident.to_vec(),
        flash,
        window: [0xa5; WINDOW_BYTES as usize],
        stack: [0; STACK_BYTES as usize],
        samples,
        events: Vec::new(),
        active: 0,
        barriers: 0,
        corrupt_copy,
        copy_faults: 0,
    };

    let mut cpu = Cpu::new(STACK_TOP, RESIDENT);
    let mut entries = Vec::new();
    let mut cycles = 0;
    let mut instructions = 0;
    let mut overlay_steps = 0;
    let mut overlay_cycles = 0;
    let mut start = (0, 0);
    let mut ready = (0, 0);
    let mut last_pc_in_window = false;
    let mut processed = 0;

    while !cpu.waiting() && instructions < LIMIT {
        let pc = cpu.pc();
        let in_window = (WINDOW..WINDOW + WINDOW_BYTES).contains(&pc);
        if in_window {
            if !last_pc_in_window {
                assert_eq!(pc, WINDOW);
                assert_eq!(bus.barriers, 2, "missing DSB/ISB after last window write");
                assert_eq!(bus.events.last(), Some(&(0, READY + bus.active)));
                let payload = modules[(bus.active - 1) as usize];
                assert_eq!(&bus.window[..payload.len()], payload);
                assert!(bus.window[payload.len()..].iter().all(|&b| b == 0));
                entries.push(bus.active);
            }
            let len = modules[(bus.active - 1) as usize].len() as u32;
            assert!(pc < WINDOW + len, "execution ran outside the module");
            overlay_steps += 1;
        } else if let Ok(0xf3bf) = bus.fetch16(pc) {
            // Track the actual DSB SY and ISB SY instructions following writes.
            match bus.fetch16(pc + 2).unwrap() {
                0x8f4f => bus.barriers = 1,
                0x8f6f if bus.barriers == 1 => bus.barriers = 2,
                _ => {}
            }
        }
        last_pc_in_window = in_window;
        cpu.step(&mut bus)
            .unwrap_or_else(|error| panic!("PC {pc:#010x}: {error}"));
        instructions += 1;
        cycles += u64::from(cpu.cycles());
        if in_window {
            overlay_cycles += u64::from(cpu.cycles());
        }
        if let Some(&(offset, value)) = bus.events.get(processed) {
            processed += 1;
            match (offset, value) {
                (0, 0x11 | 0x12) => {
                    start = (instructions, cycles);
                    overlay_steps = 0;
                    overlay_cycles = 0;
                }
                (0, 0x21 | 0x22) => ready = (instructions, cycles),
                (4, _) => {
                    assert!(overlay_steps > 0);
                    if fault.is_none() {
                        println!(
                            "ID {} returned {value:#010x}: load {} insns/{} modeled cycles, \
                             call/report {} insns/{} modeled cycles (overlay {overlay_steps} insns/\
                             {overlay_cycles} modeled cycles)",
                            bus.active,
                            ready.0 - start.0,
                            ready.1 - start.1,
                            instructions - ready.0,
                            cycles - ready.1,
                        );
                    }
                }
                _ => {}
            }
        }
    }

    assert!(
        cpu.waiting(),
        "resident failed to halt within the step limit"
    );
    let [left, right] = samples;
    let average = ((i64::from(left) + i64::from(right)) >> 1) as u32;
    let peak = left.unsigned_abs().max(right.unsigned_abs());
    let mut expected = vec![(0, START + 1), (0, READY + 1), (4, average), (0, START + 2)];
    if let Some(fault) = fault {
        expected.push((0, FAULT + fault.rejection as u32));
        assert_eq!(entries, [1], "the rejected image must never execute");
        assert!(bus.window.iter().all(|&b| b == 0));
        assert_eq!(bus.barriers, 2, "missing barriers after invalidation");
        assert_eq!(bus.copy_faults, usize::from(corrupt_copy));
        println!(
            "Rejected {} ({:?}) with zero overlay entries after A",
            fault.name, fault.rejection
        );
    } else {
        expected.extend([
            (0, READY + 2),
            (4, peak),
            (0, START + 1),
            (0, READY + 1),
            (4, average),
            (0, DONE),
        ]);
        assert_eq!(entries, [1, 2, 1]);
    }
    assert_eq!(bus.events, expected);
}

#[test]
fn crc32_standard_vector() {
    assert_eq!(crc32(b"123456789".iter().copied()), 0xcbf4_3926);
}

#[test]
fn executes_and_rejects_linked_thumb_images() {
    let output = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/overlay-proof");
    let read = |name: &str| {
        std::fs::read(output.join(name))
            .unwrap_or_else(|err| panic!("Run scripts/overlay-proof.sh to build {name}: {err}"))
    };
    let resident = read("resident.bin");
    let a = read("overlay-a.bin");
    let b = read("overlay-b.bin");
    assert_ne!(a, b);
    let modules = [a.as_slice(), b.as_slice()];
    for samples in [[i32::MIN, i32::MAX], [12, -5]] {
        execute(&resident, modules, samples, None);
    }

    use FaultSource::{Copy, Payload, ReplaceWithA, Word};
    for (name, source, rejection) in [
        ("magic", Word(0, 0), Reject::Magic),
        ("ABI", Word(4, VERSION + 1), Reject::Abi),
        (
            "identity (A record in B slot)",
            ReplaceWithA,
            Reject::Identity,
        ),
        ("empty length", Word(12, 0), Reject::Length),
        ("unaligned length", Word(12, 3), Reject::Length),
        (
            "oversize length",
            Word(12, WINDOW_BYTES + 2),
            Reject::Length,
        ),
        ("shortened length", Word(12, 2), Reject::Checksum),
        ("entry without Thumb bit", Word(16, 0), Reject::Entry),
        (
            "entry outside payload",
            Word(16, WINDOW_BYTES + 1),
            Reject::Entry,
        ),
        (
            "saved checksum",
            Word(20, crc32(b.iter().copied()) ^ 1),
            Reject::Checksum,
        ),
        ("saved payload", Payload, Reject::Checksum),
        ("destination write", Copy, Reject::Checksum),
    ] {
        execute(
            &resident,
            modules,
            [12, -5],
            Some(Fault {
                name,
                source,
                rejection,
            }),
        );
    }
}
