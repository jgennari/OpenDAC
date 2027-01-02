//! Replay one pinned NandBoot2 loader without executing application code.

use std::fs;
use std::io::ErrorKind;
use std::ops::Range;
use std::path::{Path, PathBuf};

use opendac::nano_layout::{CODEC_PAGE_END, COMPANION_BYTES, RX_END};
use opendac_thumb::{Bus, Cpu};

use crate::{nano, sha256, util};

#[cfg(test)]
mod cap_loader;
mod reset;

const USAGE: &str = "usage: opendac-xtask verify-loader --elf PATH [--data DIR]";
const RAW_HASH: &str = "54ae844a83e21a02008d040801001f02177127efd8c2fc18b05b8ef5c6f76366";
const RAW_SIZE: usize = 18432;
const SECTOR: usize = nano::SECTOR_BYTES;
const RAM_BASE: u32 = 0x0300_0000;
const STACK: u32 = 0x0309_0000;
const LOADER_BASE: u32 = 0x0304_a000;
const LOADER_SIZE: usize = 0x4494;
const ENTRY: u32 = 0x0304_d34c;
const HANDOFF: u32 = 0x0304_ab80;
const RETURN: u32 = 0x0304_f000;
const READ_BYTES: u32 = 0x0304_d2c4;
const READ_SECTOR: u32 = 0x0304_cabc;
const CLEANUP: u32 = 0x0304_ca3e;
const LOG: u32 = 0x0304_de80;
const SYSTEM: u32 = 0xe000_e000;
const VTOR: u32 = 0xe000_ed08;

const COMPANION: Range<u32> = nano::SPLIT_DESTINATION..nano::SPLIT_DESTINATION + COMPANION_BYTES;
const PLAYER: Range<u32> = nano::BASE..RX_END;

const _: () = {
    assert!(CODEC_PAGE_END <= COMPANION.start);
    assert!(COMPANION.end <= LOADER_BASE);
    assert!(LOADER_BASE + LOADER_SIZE as u32 <= PLAYER.start);
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AccessKind {
    Read,
    Write,
    Sector(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Access {
    address: u32,
    size: u32,
    kind: AccessKind,
}

impl Access {
    fn overlaps(self, range: Range<u32>) -> bool {
        self.address < range.end && self.address.saturating_add(self.size) > range.start
    }
}

fn accesses(memory: &Memory, range: Range<u32>) -> impl Iterator<Item = Access> + '_ {
    memory
        .accesses
        .iter()
        .flatten()
        .copied()
        .filter(move |access| access.overlaps(range.clone()))
}

#[cfg(test)]
fn assert_playback_gap_clear(access: Access) {
    const GAP: Range<u32> = COMPANION.end..LOADER_BASE;
    const _: () = assert!(GAP.start <= 0x0304_0000 && GAP.end >= 0x0304_8000);
    assert!(!access.overlaps(GAP), "playback gap touched by {access:?}");
}

#[test]
#[should_panic(expected = "playback gap touched")]
fn playback_gap_catches_straddling_sector() {
    assert_playback_gap_clear(Access {
        address: COMPANION.end - 4,
        size: SECTOR as u32,
        kind: AccessKind::Sector(0),
    });
}

#[derive(Clone)]
struct Memory {
    ram: Vec<u8>,
    system: [u8; 4096],
    lowest_guard_access: u32,
    accesses: Option<Vec<Access>>,
}

impl Memory {
    fn record_access(&mut self, address: u32, size: u32, kind: AccessKind) {
        // Placement experiment only. Check before trace filtering so Reset
        // (which disables collection) and sector transfers are both covered.
        #[cfg(test)]
        assert_playback_gap_clear(Access {
            address,
            size,
            kind,
        });
        if let Some(trace) = &mut self.accesses {
            let access = Access {
                address,
                size,
                kind,
            };
            if access.overlaps(COMPANION) || access.overlaps(PLAYER) {
                trace.push(access);
            }
        }
    }

    fn region(&mut self, address: u32, size: usize) -> Result<&mut [u8], String> {
        let (base, data) = if address >= SYSTEM {
            (SYSTEM, self.system.as_mut_slice())
        } else {
            (RAM_BASE, self.ram.as_mut_slice())
        };
        if let Some(offset) = address.checked_sub(base) {
            let start = offset as usize;
            if let Some(region) = data.get_mut(start..start + size) {
                return Ok(region);
            }
        }
        Err(format!("unmapped access at {address:#010x} ({size} bytes)"))
    }
}

impl Bus for Memory {
    fn fetch16(&mut self, address: u32) -> Result<u16, String> {
        // The application is data only. The final BX may update PC, but
        // even an unexpected branch cannot fetch any application instruction.
        if !(LOADER_BASE..LOADER_BASE + LOADER_SIZE as u32 - 1).contains(&address) {
            return Err(format!(
                "instruction fetch outside Loader at {address:#010x}"
            ));
        }
        Ok(self.read(address, 2)? as u16)
    }

    fn read(&mut self, address: u32, size: u32) -> Result<u32, String> {
        self.record_access(address, size, AccessKind::Read);
        // Loader reads the initial SP and reset vector during handoff.
        if (nano::BASE + 8..STACK).contains(&address) {
            self.lowest_guard_access = self.lowest_guard_access.min(address);
        }
        let mut word = [0; 4];
        word[..size as usize].copy_from_slice(self.region(address, size as usize)?);
        Ok(u32::from_le_bytes(word))
    }

    fn write(&mut self, address: u32, size: u32, value: u32) -> Result<(), String> {
        self.record_access(address, size, AccessKind::Write);
        if (nano::BASE..STACK).contains(&address) {
            self.lowest_guard_access = self.lowest_guard_access.min(address);
        }
        self.region(address, size as usize)?
            .copy_from_slice(&value.to_le_bytes()[..size as usize]);
        Ok(())
    }
}

struct Execution {
    cpu: Cpu,
    memory: Memory,
    reads: Vec<(u32, u32, u32)>,
    sectors: usize,
}

fn check_raw(raw: &[u8]) -> Result<(), String> {
    nano::require(
        raw.len() == RAW_SIZE && sha256::digest(raw) == RAW_HASH,
        "unknown NandBoot2 SHA-256",
    )
}

fn execute(raw: &[u8], slot: &[u8]) -> Result<Execution, String> {
    execute_with_trace(raw, slot, false)
}

fn execute_traced(raw: &[u8], slot: &[u8]) -> Result<Execution, String> {
    execute_with_trace(raw, slot, true)
}

fn execute_with_trace(raw: &[u8], slot: &[u8], trace: bool) -> Result<Execution, String> {
    check_raw(raw)?;
    nano::require(slot.len() == nano::SLOT, "wrong slot size")?;

    let mut memory = Memory {
        ram: vec![0; (STACK - RAM_BASE) as usize],
        system: [0; 4096],
        lowest_guard_access: STACK,
        accesses: trace.then(Vec::new),
    };
    memory
        .region(LOADER_BASE, LOADER_SIZE)?
        .copy_from_slice(&raw[0x114..0x114 + LOADER_SIZE]);

    let mut cpu = Cpu::new(STACK, ENTRY);
    cpu.write_register(14, RETURN | 1);
    let mut sectors = 0;
    let mut reads = Vec::new();
    for _ in 0..500_000 {
        let pc = cpu.pc();
        match pc {
            RETURN | HANDOFF => {
                return Ok(Execution {
                    cpu,
                    memory,
                    reads,
                    sectors,
                });
            }
            READ_SECTOR | CLEANUP | LOG => {
                if pc == READ_SECTOR {
                    let sector = cpu.register(1) as usize;
                    nano::require(
                        cpu.register(2) == 1 && sector < slot.len() / SECTOR,
                        "unexpected sector request",
                    )?;
                    memory.record_access(
                        cpu.register(3),
                        SECTOR as u32,
                        AccessKind::Sector(sector),
                    );
                    memory
                        .region(cpu.register(3), SECTOR)?
                        .copy_from_slice(&slot[sector * SECTOR..(sector + 1) * SECTOR]);
                    sectors += 1;
                }
                cpu.write_register(0, 0);
                let target = cpu.register(14);
                nano::require(target & 1 != 0, "invalid Thumb hook return")?;
                cpu.set_pc(target);
                continue;
            }
            READ_BYTES => reads.push((cpu.register(0), cpu.register(1), cpu.register(2))),
            _ => {}
        }
        cpu.step(&mut memory)?;
    }
    Err("Loader instruction budget exhausted".into())
}

fn handoff(
    mut run: Execution,
    rx: &[u8],
    reset: u32,
    expected_vtor: u32,
) -> Result<String, String> {
    let (pc, sp, vtor) = check_handoff(&mut run, rx, reset, expected_vtor)?;
    nano::require(run.reads.len() == 9, "unexpected descriptor loop")?;
    if vtor == nano::BASE {
        nano::require(
            run.reads[3] == (nano::CODE as u32, rx.len() as u32, nano::BASE)
                && run.reads[4..].iter().all(|&(_, size, _)| size == 0),
            "unexpected startup reads",
        )?;
        nano::require(
            run.sectors == 3 + rx.len().div_ceil(SECTOR),
            "extra sector reads",
        )?;
        println!(
            "Lowest Loader CPU data access beyond startup vectors: {:#010x}",
            run.memory.lowest_guard_access
        );
        nano::require(
            run.memory.lowest_guard_access >= opendac::nano_layout::RX_END,
            "Loader CPU overlaps player image",
        )?;
    }
    let lengths: Vec<_> = run.reads.iter().map(|&(_, size, _)| size).collect();
    Ok(format!(
        "PC={pc:#010x} SP={sp:#010x} VTOR={vtor:#010x} RX={} sectors={} lengths={lengths:?}",
        rx.len(),
        run.sectors,
    ))
}

fn check_handoff(
    run: &mut Execution,
    rx: &[u8],
    reset: u32,
    expected_vtor: u32,
) -> Result<(u32, u32, u32), String> {
    nano::require(run.cpu.pc() == HANDOFF, "did not reach handoff")?;
    let sp = run.cpu.register(13);
    let lr = run.cpu.register(14);
    let vtor = run.memory.read(VTOR, 4)?;
    nano::require(
        run.memory.region(nano::BASE, rx.len())? == rx,
        "loaded RX mismatch",
    )?;
    nano::require(
        (sp, lr) == (nano::SP, reset),
        &format!("wrong handoff VTOR={vtor:#010x} SP={sp:#010x} LR={lr:#010x}"),
    )?;
    nano::require(vtor == expected_vtor, &format!("wrong VTOR {vtor:#010x}"))?;
    run.cpu.step(&mut run.memory)?;
    let pc = run.cpu.pc();
    nano::require(
        pc == (reset & !1) && run.cpu.register(13) == nano::SP,
        "wrong PC or SP",
    )?;
    Ok((pc, sp, vtor))
}

enum Failure {
    Unavailable(String),
    Rejected(String),
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self::Rejected(message)
    }
}

fn private_io_error(path: &Path, error: std::io::Error) -> Failure {
    let message = format!("{}: {error}", path.display());
    if error.kind() == ErrorKind::NotFound {
        Failure::Unavailable(message)
    } else {
        Failure::Rejected(message)
    }
}

fn private_file(path: &Path, max: usize) -> Result<Vec<u8>, Failure> {
    let metadata = fs::symlink_metadata(path).map_err(|error| private_io_error(path, error))?;
    if !metadata.is_file() {
        return Err(Failure::Rejected(format!(
            "expected a regular file at {}",
            path.display()
        )));
    }
    util::read_bounded(path, max)
        .map_err(|error| Failure::Rejected(format!("{}: {error}", path.display())))
}

fn references(data: &Path) -> Result<Vec<PathBuf>, Failure> {
    let dir = data.join("ref");
    let mut refs = Vec::new();
    for entry in fs::read_dir(&dir).map_err(|error| private_io_error(&dir, error))? {
        let entry = entry.map_err(|error| format!("{}: {error}", dir.display()))?;
        let name = entry.file_name();
        let name = name.as_encoded_bytes();
        if name.starts_with(b"NANO_") && name.ends_with(b".img.raw") {
            refs.push(entry.path());
        }
    }
    refs.sort_unstable();
    if refs.is_empty() {
        return Err(Failure::Unavailable(format!(
            "saved Loader files are unavailable in {}",
            dir.display()
        )));
    }
    Ok(refs)
}

/// Verify and replay the exact candidate supplied by the caller, through the
/// final Loader branch and resident Reset checks.
pub fn verify_split(root: &Path, elf: &[u8], candidate: &[u8]) -> Result<(), String> {
    let companion = crate::split::module(elf)?.ok_or("expected split player ELF")?;
    let rx = nano::verify(candidate, elf, nano::PLAYER_PROFILE)?;
    let reset = nano::vectors(&rx, nano::PLAYER_PROFILE)?;
    let reset_points = reset::Points::parse(elf)?;
    let unified = nano::pack(&rx, nano::PLAYER_PROFILE)?;
    let data = match std::env::var_os("OPENDAC_LOADER_TEST_DATA") {
        Some(path) => {
            let path = PathBuf::from(path);
            nano::require(
                !path.as_os_str().is_empty(),
                "empty Loader fixture directory",
            )?;
            path
        }
        None => {
            let data = root.join("target");
            let pointer =
                private_file(&data.join("usb/backup-path"), 4096).map_err(Failure::message)?;
            let pointer = std::str::from_utf8(&pointer)
                .map_err(|error| format!("invalid backup-path: {error}"))?;
            let backup = Path::new(pointer.trim());
            nano::require(
                backup.is_absolute(),
                "expected an absolute backup directory",
            )?;
            let installed =
                private_file(&backup.join("slot-0.bin"), nano::SLOT).map_err(Failure::message)?;
            nano::reference(&installed)?;
            data
        }
    };
    let paths = references(&data).map_err(Failure::message)?;
    nano::require(paths.len() == 2, "expected both saved Loader fixtures")?;
    for path in paths {
        let raw = private_file(&path, RAW_SIZE).map_err(Failure::message)?;
        replay_split(
            &raw,
            candidate,
            &unified,
            &rx,
            &companion,
            reset,
            reset_points,
        )?;
        println!(
            "PASS: split Loader handoff and Reset checks, {} player bytes and {} companion bytes, Reset {reset:#010x}",
            rx.len(),
            companion.len()
        );
    }
    Ok(())
}

fn replay_split(
    raw: &[u8],
    candidate: &[u8],
    unified: &[u8],
    rx: &[u8],
    companion: &[u8],
    reset: u32,
    reset_points: reset::Points,
) -> Result<(), String> {
    let baseline = execute_traced(raw, unified)?;
    let mut loaded = execute_traced(raw, candidate)?;
    let source = nano::CODE + rx.len();
    let padded = companion.len().next_multiple_of(SECTOR);
    let mirror = (source + padded).next_multiple_of(0x4000);
    let destination = COMPANION.start;

    nano::require(
        baseline.reads.len() == 9 && baseline.reads[5].1 == 0,
        "unexpected baseline descriptor loop",
    )?;
    let mut expected_reads = baseline.reads.clone();
    expected_reads[1].0 = mirror as u32;
    expected_reads[5] = (source as u32, padded as u32, destination);
    nano::require(
        loaded.reads == expected_reads && loaded.sectors == baseline.sectors + padded / SECTOR,
        "unexpected split Loader reads",
    )?;
    nano::require(
        accesses(&baseline.memory, COMPANION).next().is_none()
            && accesses(&loaded.memory, PLAYER).eq(accesses(&baseline.memory, PLAYER)),
        "Loader changed player access trace or baseline touched companion RAM",
    )?;
    let expected_writes = (0..padded / SECTOR).map(|index| Access {
        address: destination + (index * SECTOR) as u32,
        size: SECTOR as u32,
        kind: AccessKind::Sector(source / SECTOR + index),
    });
    nano::require(
        accesses(&loaded.memory, COMPANION).eq(expected_writes),
        "unexpected Loader access in companion reservation",
    )?;
    let ram = loaded.memory.region(destination, padded)?;
    nano::require(
        ram[..companion.len()] == *companion
            && ram[companion.len()..].iter().all(|&byte| byte == 0),
        "loaded companion bytes or sector padding differ",
    )?;
    check_handoff(&mut loaded, rx, reset, nano::BASE)?;
    reset_points.verify(&loaded.cpu, &loaded.memory)?;
    handoff(baseline, rx, reset, nano::BASE)?;
    Ok(())
}

impl Failure {
    fn message(self) -> String {
        match self {
            Self::Unavailable(message) | Self::Rejected(message) => message,
        }
    }
}

fn negative_checks(raw: &[u8], slot: &mut [u8], mirror: u32) -> Result<(), String> {
    const DATA_DESTINATION: usize = nano::TABLE + 0x18;
    let destination = &mut slot[DATA_DESTINATION..DATA_DESTINATION + 4];
    let saved: [u8; 4] = destination.try_into().unwrap();
    destination.copy_from_slice(&nano::SP.to_le_bytes());
    let old = execute(raw, slot);
    slot[DATA_DESTINATION..DATA_DESTINATION + 4].copy_from_slice(&saved);
    let mut old = old?;
    nano::require(
        old.cpu.pc() == HANDOFF
            && old.memory.read(VTOR, 4)? == nano::SP
            && old.cpu.register(13) == 0
            && old.cpu.register(14) == 0,
        "unexpected handoff with legacy data destination",
    )?;

    for (offset, label) in [
        (nano::TABLE - 8, "damaged signature"),
        (mirror as usize + nano::TABLE - 1, "damaged mirror"),
    ] {
        slot[offset] ^= 1;
        let broken = execute(raw, slot);
        slot[offset] ^= 1;
        let broken = broken?;
        nano::require(
            broken.cpu.pc() == RETURN && broken.cpu.register(0) == u32::MAX,
            &format!("expected Loader rejection for {label}"),
        )?;
    }
    Ok(())
}

fn verify(elf: &Path, data: &Path) -> Result<(), Failure> {
    let profile = nano::PLAYER_PROFILE;
    let metadata = fs::metadata(elf).map_err(|error| format!("{}: {error}", elf.display()))?;
    nano::require(metadata.is_file(), "expected a regular ELF file")?;
    let candidate = elf.with_extension("candidate");
    let elf = util::read_bounded(elf, 32 << 20)?;
    let companion =
        crate::split::module(&elf)?.ok_or_else(|| "expected split firmware".to_string())?;
    let mut slot = if candidate.try_exists().map_err(|e| e.to_string())? {
        util::read_bounded(&candidate, nano::SLOT)?
    } else {
        nano::pack_elf(&elf, profile)?
    };
    let rx = nano::verify(&slot, &elf, profile)?;
    let reset = nano::vectors(&rx, profile)?;
    let reset_points = reset::Points::parse(&elf)?;
    let baseline = nano::pack(&rx, profile)?;
    let mirror = (nano::CODE + rx.len() + companion.len().next_multiple_of(SECTOR))
        .next_multiple_of(0x4000) as u32;

    let raws = references(data)?
        .into_iter()
        .map(|path| {
            let raw = private_file(&path, RAW_SIZE)?;
            check_raw(&raw).map_err(|error| format!("{}: {error}", path.display()))?;
            Ok((path, raw))
        })
        .collect::<Result<Vec<_>, Failure>>()?;
    let pointer = private_file(&data.join("usb/backup-path"), 4096)?;
    let pointer = std::str::from_utf8(&pointer).map_err(|error| format!("backup-path: {error}"))?;
    let backup = Path::new(pointer.trim());
    nano::require(
        backup.is_absolute(),
        "expected an absolute backup directory",
    )?;
    let backup = private_file(&backup.join("slot-0.bin"), nano::SLOT)?;
    println!("{}", nano::reference(&backup)?);
    let (installed_rx, _) = nano::layout(&backup, 91)?;
    for (path, raw) in raws {
        let mut replay = || -> Result<(), String> {
            println!(
                "{} installed {}",
                path.display(),
                handoff(
                    execute(&raw, &backup)?,
                    &installed_rx,
                    0x0305_8941,
                    nano::SP
                )?
            );
            replay_split(&raw, &slot, &baseline, &rx, &companion, reset, reset_points)?;
            println!(
                "{} {profile} split handoff, {} companion bytes",
                path.display(),
                companion.len()
            );
            negative_checks(&raw, &mut slot, mirror)?;
            println!(
                "{} legacy destination, signature and mirror checks passed",
                path.display()
            );
            Ok(())
        };
        replay().map_err(|error| format!("{}: {error}", path.display()))?;
    }
    Ok(())
}

pub fn cli(args: &[String]) -> i32 {
    if matches!(args, [arg] if arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return 0;
    }
    let mut elf = None;
    let mut data = None;
    let mut pairs = args.chunks_exact(2);
    for pair in &mut pairs {
        let destination = match pair[0].as_str() {
            "--elf" => &mut elf,
            "--data" => &mut data,
            _ => {
                eprintln!("{USAGE}");
                return 2;
            }
        };
        if destination.is_some() || pair[1].is_empty() || pair[1].starts_with('-') {
            eprintln!("{USAGE}");
            return 2;
        }
        *destination = Some(Path::new(&pair[1]));
    }
    let Some(elf) = elf.filter(|_| pairs.remainder().is_empty()) else {
        eprintln!("{USAGE}");
        return 2;
    };
    let default_data = nano::target_dir();
    match verify(elf, data.unwrap_or(&default_data)) {
        Ok(()) => 0,
        Err(Failure::Rejected(error)) => {
            eprintln!("verify-loader: {error}");
            1
        }
        Err(Failure::Unavailable(error)) => {
            eprintln!("verify-loader: skipped: {error}");
            77
        }
    }
}
