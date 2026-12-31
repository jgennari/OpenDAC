//! Test-only experiment. Builds a two-module slot in memory and never exports it.

use opendac::nano_layout::COMPANION_BASE;

use super::*;

const PAYLOAD_BYTES: usize = 96 * 1024;
const PAYLOAD_END: u32 = COMPANION_BASE + PAYLOAD_BYTES as u32;

const _: () = assert!(PAYLOAD_END <= COMPANION.end);

fn put_word(bytes: &mut [u8], offset: usize, word: u32) {
    bytes[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
}

fn add_catalog_module(slot: &mut [u8], source: usize, old_mirror: usize, payload: &[u8]) -> usize {
    let end = source + payload.len();
    let mirror = end.next_multiple_of(0x4000);
    assert!(source.is_multiple_of(SECTOR));
    assert!(source <= old_mirror && old_mirror + nano::TABLE <= end);
    assert!(mirror + nano::TABLE <= slot.len());

    // The single-module mirror is inside the appended source span.
    slot[source..end].copy_from_slice(payload);
    put_word(slot, 0x70, (end - nano::TABLE) as u32);
    put_word(slot, 0x1f4, mirror as u32);
    slot.copy_within(..nano::TABLE, mirror);

    put_word(slot, nano::TABLE + 4, 2);
    let module = nano::TABLE + 8 + 32;
    put_word(slot, module, nano::BASE + (source - nano::TABLE) as u32);
    put_word(slot, module + 4, COMPANION_BASE);
    put_word(slot, module + 8, payload.len() as u32);
    mirror
}

#[test]
#[ignore = "requires both saved private NandBoot2 files and a linked native ELF"]
fn catalog_preload_saved_loader_references() {
    let elf = std::env::var("OPENDAC_LOADER_TEST_ELF").expect("set OPENDAC_LOADER_TEST_ELF");
    let data = std::env::var("OPENDAC_LOADER_TEST_DATA").expect("set OPENDAC_LOADER_TEST_DATA");
    let elf = util::read_bounded(Path::new(&elf), 32 << 20).unwrap();
    let profile = nano::PLAYER_PROFILE;
    let rx = nano::elf_rx(&elf, profile).unwrap();
    let reset = nano::vectors(&rx, profile).unwrap();
    let slot = nano::pack(&rx, profile).unwrap();
    nano::verify(&slot, &elf, profile).unwrap();
    let (_, old_mirror) = nano::layout(&slot, 1).unwrap();

    // Xorshift32, with one little-endian word emitted per iteration.
    let mut state = 0x9e37_79b9u32;
    let mut payload: Vec<u8> = (0..PAYLOAD_BYTES / 4)
        .flat_map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state.to_le_bytes()
        })
        .collect();
    if let Some(path) = std::env::var_os("OPENDAC_LOADER_TEST_CAL") {
        let cal = util::read_bounded(Path::new(&path), PAYLOAD_BYTES).unwrap();
        assert_eq!(cal.len(), 39_380);
        assert_eq!(
            sha256::digest(&cal),
            "01f97b11535125e3eb405ab09cadfd7ea13986eb9ba900e639c1432ef4865336"
        );
        assert!(matches!(
            sha256::digest(&rx).as_str(),
            "6af919212b38cecf402305c73cb71ae5fcc3249d09a4d840c00266b4491fdcfd"
                | "97e669c72cdab134aee7950bede24abd716f0000ef21cc3500819a75a8bfc3f0"
        ));
        payload = cal;
        payload.resize(payload.len().next_multiple_of(SECTOR), 0);
    }
    let source = nano::CODE + rx.len();
    let mut experiment = slot.clone();
    let mirror = add_catalog_module(&mut experiment, source, old_mirror as usize, &payload);
    assert_eq!(
        nano::layout(&experiment, 2).unwrap(),
        (rx.clone(), mirror as u32)
    );
    assert_eq!(
        experiment[nano::TABLE + 8..nano::TABLE + 40],
        slot[nano::TABLE + 8..nano::TABLE + 40]
    );
    assert!(nano::verify(&experiment, &elf, profile).is_err());
    println!(
        "RX SHA-256={} catalog SHA-256={} source={source:#08x} mirror={mirror:#08x}",
        sha256::digest(&rx),
        sha256::digest(&payload)
    );

    let paths =
        references(Path::new(&data)).unwrap_or_else(|_| panic!("no saved references in {data}"));
    assert_eq!(paths.len(), 2, "expected the two saved fixtures");
    for path in paths {
        let name = path.file_name().unwrap().to_string_lossy();
        let raw = private_file(&path, RAW_SIZE).unwrap_or_else(|_| panic!("cannot read {name}"));
        let baseline = execute_traced(&raw, &slot).unwrap();
        let mut loaded = execute_traced(&raw, &experiment).unwrap();
        assert_eq!(loaded.cpu.pc(), HANDOFF);
        assert_eq!(loaded.cpu.register(13), nano::SP);
        assert_eq!(loaded.cpu.register(14), reset);
        assert_eq!(loaded.memory.read(VTOR, 4).unwrap(), nano::BASE);
        assert_eq!(loaded.memory.region(nano::BASE, rx.len()).unwrap(), rx);
        assert_eq!(
            loaded.memory.region(COMPANION_BASE, payload.len()).unwrap(),
            payload
        );

        let mut expected_reads = baseline.reads.clone();
        assert_eq!(expected_reads[5].1, 0);
        expected_reads[5] = (source as u32, payload.len() as u32, COMPANION_BASE);
        expected_reads[1].0 = mirror as u32;
        assert_eq!(loaded.reads, expected_reads);
        assert_eq!(loaded.sectors, baseline.sectors + payload.len() / SECTOR);

        assert!(accesses(&baseline.memory, COMPANION).next().is_none());
        assert!(accesses(&loaded.memory, PLAYER).eq(accesses(&baseline.memory, PLAYER)));
        let expected_catalog_writes = (0..payload.len() / SECTOR).map(|index| Access {
            address: COMPANION_BASE + (index * SECTOR) as u32,
            size: SECTOR as u32,
            kind: AccessKind::Sector(source / SECTOR + index),
        });
        let writes = accesses(&loaded.memory, COMPANION).collect::<Vec<_>>();
        assert_eq!(writes, expected_catalog_writes.collect::<Vec<_>>());
        let baseline_summary = handoff(baseline, &rx, reset, nano::BASE).unwrap();
        loaded.cpu.step(&mut loaded.memory).unwrap();
        let pc = loaded.cpu.pc();
        let sp = loaded.cpu.register(13);
        assert_eq!((pc, sp), (reset & !1, nano::SP));
        println!("{name} baseline {baseline_summary}");
        println!(
            "{name} preload PC={pc:#010x} SP={sp:#010x} VTOR={:#010x} sectors={} reads={:?} catalog sector writes={}",
            nano::BASE,
            loaded.sectors,
            loaded.reads,
            writes.len()
        );
    }
}

#[test]
#[ignore = "requires both saved private NandBoot2 files and the linked split ELF"]
fn exact_split_saved_loader_references() {
    let elf = std::env::var_os("OPENDAC_LOADER_TEST_ELF").expect("set OPENDAC_LOADER_TEST_ELF");
    let elf = util::read_bounded(Path::new(&elf), 32 << 20).unwrap();
    let candidate = nano::pack_elf(&elf, nano::PLAYER_PROFILE).unwrap();
    verify_split(&util::root_dir(), &elf, &candidate).unwrap();

    let mut altered = candidate;
    altered[nano::SLOT - 1] ^= 1;
    assert!(verify_split(&util::root_dir(), &elf, &altered).is_err());
}

#[test]
#[ignore = "requires OPENDAC_LOADER_TEST_ELF pointing to the sealed split ELF"]
fn linked_reset_checks_entire_companion_before_foreground() {
    let path = std::env::var_os("OPENDAC_LOADER_TEST_ELF").expect("set OPENDAC_LOADER_TEST_ELF");
    let raw = util::read_bounded(Path::new(&path), 32 << 20).unwrap();
    let rx = nano::elf_rx(&raw, nano::PLAYER_PROFILE).unwrap();
    let companion = crate::split::module(&raw).unwrap().unwrap();
    let mut memory = Memory {
        ram: vec![0; (STACK - RAM_BASE) as usize],
        system: [0; 4096],
        lowest_guard_access: STACK,
        accesses: None,
    };
    memory
        .region(nano::BASE, rx.len())
        .unwrap()
        .copy_from_slice(&rx);
    memory
        .region(COMPANION_BASE, companion.len())
        .unwrap()
        .copy_from_slice(&companion);
    let entry = nano::vectors(&rx, nano::PLAYER_PROFILE).unwrap();
    let cpu = Cpu::new(nano::SP, entry & !1);
    let points = reset::Points::parse(&raw).unwrap();
    points.verify(&cpu, &memory).unwrap();
    points.verify_probe_recheck(&raw, &memory);
}
