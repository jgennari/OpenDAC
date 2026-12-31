use super::*;
use opendac::{device_protocol::crash as wire, nano_layout as layout};
use opendac_xtask::elf::Elf;

struct InjectFault<'a>(&'a mut bus::Board);

impl Bus for InjectFault<'_> {
    fn pending_exception(&mut self) -> Option<(u32, u8)> {
        Some((3, 0)) // One HardFault entry. Subsequent instructions use the normal board.
    }

    fn read(&mut self, address: u32, size: u32) -> Result<u32, String> {
        self.0.read(address, size)
    }

    fn write(&mut self, address: u32, size: u32, value: u32) -> Result<(), String> {
        self.0.write(address, size, value)
    }

    fn exception_enter(&mut self, exception: u32) {
        self.0.exception_enter(exception);
    }
}

fn boot(data: &[u8]) -> Nano {
    let mut nano = Nano::load(data).unwrap();
    nano.device_enumerate().unwrap();
    nano
}

fn read_crash(nano: &mut Nano) -> Option<[u32; wire::WORDS]> {
    let request = wire::request(1, wire::Operation::Read);
    let reply = nano.device_exchange(&request).unwrap();
    wire::decode(&reply, 1, wire::Operation::Read).unwrap()
}

fn warm_boot(data: &[u8], faulted: &mut Nano) -> Nano {
    let mut nano = Nano::load(data).unwrap();
    // Preserve the freshly delivered Loader companion.
    let (delivery_start, delivery_end) = if nano.board.has_extension() {
        (super::image::COMPANION_BASE, super::image::COMPANION_END)
    } else {
        let start = super::image::LEGACY_CATALOG_BASE;
        (start, start + nano.board.cal_module_size() as u32)
    };
    // Model the same SRAM contents through the player handoff, with fresh CPU
    // and peripheral state. The simulator does not emulate a hardware reset.
    for range in [
        layout::STACK_TOP..layout::STACK_TOP + layout::SCRATCH_BYTES,
        layout::CRASH_BASE..delivery_start,
        delivery_end..layout::RX_BASE,
        if nano.board.has_extension() {
            layout::CAL_RX_BASE..layout::HIGHRAM1_END
        } else {
            0..0
        },
    ] {
        for address in range.step_by(4) {
            let word = faulted.board.read(address, 4).unwrap();
            nano.board.write(address, 4, word).unwrap();
        }
    }
    nano.device_enumerate().unwrap();
    nano
}

#[test]
#[ignore = "requires a freshly linked player ELF"]
fn linked_crash_frame_warm_read_and_clear() {
    let data = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    let elf = Elf::parse(&data).unwrap();
    let park = elf.symbols_named("player_crash_park")[0].value as u32 & !1;
    let mut nano = boot(&data);
    assert_eq!(read_crash(&mut nano), None);

    let pc = nano.cpu.pc();
    let sp = nano.cpu.register(13);
    let args = [0x1122, 0x3344, 0x5566, 0x7788];
    for (register, value) in args.into_iter().enumerate() {
        nano.cpu.write_register(register, value);
    }
    let scb = [0x8080, 0x4000_0000, 0x3000_1234, 0x4000_4321];
    for (offset, value) in [0x28, 0x2c, 0x34, 0x38].into_iter().zip(scb) {
        nano.board.write(0xe000_ed00 + offset, 4, value).unwrap();
    }
    nano.cpu.step(&mut InjectFault(&mut nano.board)).unwrap();
    nano.run(15_000).unwrap();
    assert_eq!(nano.cpu.pc(), park);

    // Reuse dirty foreground SRAM as well as the warm crash record.
    super::session_tests::poison_foreground(&mut nano);
    let mut resumed = warm_boot(&data, &mut nano);
    let words = read_crash(&mut resumed).unwrap();
    assert_eq!(
        words[0] & 0xff00_ffff,
        wire::FORMAT | (1 << 12) | wire::FRAME_VALID | wire::FRAME_PSP | 3
    );
    assert_eq!(words[1..5], scb);
    assert_eq!(words[5], layout::STACK_TOP);
    assert_eq!(words[6], (sp & !7) - 32);
    assert_eq!(words[7..11], args);
    assert_eq!(words[13], pc);
    assert_ne!(words[14] & (1 << 24), 0); // xPSR.T
    assert_eq!(read_crash(&mut resumed), Some(words));

    let mut malformed = wire::request(2, wire::Operation::Clear);
    malformed[4] = 1;
    assert_eq!(resumed.device_exchange(&malformed).unwrap()[1], 0xff);
    assert_eq!(read_crash(&mut resumed), Some(words));

    let mut corrupt = warm_boot(&data, &mut resumed);
    let last_word = layout::CRASH_BASE + layout::CRASH_SESSION_OFFSET - 4;
    corrupt.board.write(last_word, 4, words[14] ^ 1).unwrap();
    assert_eq!(read_crash(&mut corrupt), None);

    let clear = wire::request(3, wire::Operation::Clear);
    let reply = resumed.device_exchange(&clear).unwrap();
    assert_eq!(wire::decode(&reply, 3, wire::Operation::Clear), Some(None));
    assert_eq!(read_crash(&mut resumed), None);
    assert_eq!(read_crash(&mut warm_boot(&data, &mut resumed)), None);
}

fn panic_address(elf: &Elf<'_>) -> u32 {
    elf.symtab
        .as_ref()
        .unwrap()
        .symbols
        .iter()
        .find(|symbol| symbol.name.ends_with("4core9panicking9panic_fmt"))
        .expect("Rust panic_fmt carries the player panic handler in this link")
        .value
}

fn playing(data: &[u8]) -> Nano {
    use opendac::device_protocol::{Command, Reply};

    let mut nano = Nano::load(data).unwrap();
    super::session_tests::seed_reserved(&mut nano);
    nano.mount(vec![(
        "PINNED.flac".into(),
        include_bytes!("testdata/replay-96000-24.flac").to_vec(),
    )])
    .unwrap();
    nano.device_enumerate().unwrap();
    nano.run(16_000_000).unwrap();
    for seq in 10..12 {
        assert_eq!(
            nano.device_command(seq, Command::Input(Event::Select))
                .unwrap(),
            Reply::Ack
        );
        nano.run(5_000_000).unwrap();
    }
    assert_eq!(nano.device_ntc1(13, Some(2)).unwrap(), (2, 0));
    assert_eq!(
        nano.device_command(14, Command::Input(Event::Play))
            .unwrap(),
        Reply::Ack
    );

    for _ in 0..1200 {
        nano.run(25_000).unwrap();
        let probe = nano.playback_probe();
        if nano.codec_unmuted() && probe.tx && probe.dma_channels == 1 << 5 {
            break;
        }
    }
    // The first unmute write can be observed before its I²C transaction
    // finishes. Inject in steady playback, after the unmute readback.
    nano.run(240_000).unwrap();
    const CODEC_LINES: u32 = 3 << 12;
    assert_eq!(nano.board.read(0x5003_0004, 4).unwrap() & CODEC_LINES, 0);
    assert_eq!(
        nano.board.read(0x5003_0050, 4).unwrap() & CODEC_LINES,
        CODEC_LINES
    );
    assert!(nano.codec_unmuted());
    assert_eq!(nano.playback_probe().dma_channels, 1 << 5);
    nano
}

#[test]
#[ignore = "requires a freshly linked player ELF"]
fn linked_crash_panic_parks_with_dma_and_codec_muted() {
    let data = std::fs::read(opendac_xtask::player::test_image()).unwrap();
    let elf = Elf::parse(&data).unwrap();
    let park = elf.symbols_named("player_crash_park")[0].value & !1;
    let panic = panic_address(&elf);
    let mut nano = playing(&data);
    super::session_tests::check_reserved(&mut nano, "playback");
    let caller = nano.cpu.pc() | 1;
    // Enter the linked Rust panic function at a clean instruction boundary.
    nano.cpu.write_register(14, caller);
    nano.cpu.set_pc(panic);
    nano.run(500_000).unwrap();
    assert_eq!(nano.cpu.pc(), park);
    let stopped = nano.playback_probe();
    assert!(!stopped.tx);
    assert_eq!(stopped.dma_channels, 0);
    assert!(!nano.codec_unmuted());
    assert!(
        nano.codec_events()
            .iter()
            .any(|event| { event.register == 0x090003 && event.value == 0xcf })
    );

    super::session_tests::check_reserved(&mut nano, "panic");
    // Stale Media, cache and DMA bytes survive the modeled reset. The
    // startup proof clears scratch, while the arena waits for a new owner.
    let overlay_word = (layout::CODEC_BASE..layout::CODEC_BASE + layout::USB_BYTES)
        .step_by(4)
        .find_map(|address| {
            let word = nano.board.read(address, 4).unwrap();
            (word != 0).then_some((address, word))
        })
        .expect("native playback left no overlay data");
    let mut restarted = warm_boot(&data, &mut nano);
    for address in (layout::STACK_TOP..layout::STACK_TOP + layout::SCRATCH_BYTES).step_by(4) {
        assert_eq!(
            restarted.board.read(address, 4).unwrap(),
            0,
            "stale player scratch at {address:#010x} after warm boot"
        );
    }
    assert_eq!(
        restarted.board.read(overlay_word.0, 4).unwrap(),
        overlay_word.1
    );
    let empty = restarted.playback_probe();
    assert!(!empty.tx && empty.dma_channels == 0 && empty.cal_idle);
    super::session_tests::check_reserved(&mut restarted, "warm restart");
    let words = read_crash(&mut restarted).unwrap();
    assert_eq!(words[0], wire::FORMAT | 0xff << 16 | 2 << 12 | wire::PANIC);
    assert_eq!(words[13], caller);
    assert_eq!(words[7..13], [0; 6]);
    assert_eq!(words[14], 0);
}

// Step the guest directly so the scheduler's vector interception cannot
// synthesize a CAL_STATUS fault or skip the firmware's notification store.
const CAL_STACK: std::ops::Range<u32> = 0x0100_1000..0x0100_3000;
const LATCH: u32 = 7 * 4;
const CAL_STATUS: u32 = 0x5001_00e4;

struct CalPanicBus<'a>(&'a mut bus::Board);

impl Bus for CalPanicBus<'_> {
    fn read(&mut self, address: u32, size: u32) -> Result<u32, String> {
        let cal_end = if self.0.has_extension() {
            super::image::HIGH_CATALOG_BASE
        } else {
            layout::HIGHRAM1_END
        };
        assert!(
            CAL_STACK.contains(&address)
                || (layout::CAL_RX_BASE..cal_end).contains(&address)
                || address == 0x5001_00fc,
            "CAL panic read outside private memory or CPU ID: {address:#010x}"
        );
        self.0.read(address, size)
    }

    fn write(&mut self, address: u32, size: u32, value: u32) -> Result<(), String> {
        assert!(
            CAL_STACK.contains(&address) || (address, size, value) == (LATCH, 4, 1),
            "CAL panic write outside private stack or fault latch: {address:#010x}"
        );
        self.0.write(address, size, value)
    }
}

#[test]
#[ignore = "requires a freshly linked player ELF"]
fn linked_crash_cal_panic_notifies_core_a_without_touching_core_a_state() {
    let path = opendac_xtask::player::test_image();
    let data = std::fs::read(&path).unwrap();
    let elf = Elf::parse(&data).unwrap();
    let source = elf.symbols_named("__cal_rx_source")[0].value;
    let delta = source - layout::CAL_RX_BASE;
    let panic = if elf.section_by_name(".cal_module").is_some() {
        let cal = std::fs::read(path.with_file_name("cal.elf")).expect("read sibling cal.elf");
        panic_address(&Elf::parse(&cal).unwrap()) & !1
    } else {
        (panic_address(&elf) & !1) - delta
    };
    let park = (elf.symbols_named("opendac_decode_core_fault_park")[0].value & !1) - delta;
    let mut nano = playing(&data);
    let latch = layout::HIGHRAM0_START + LATCH;
    // A preexisting record marker must survive both panic and orderly stop.
    let marker = 0x1234_abcd;
    nano.board.write(layout::CRASH_BASE, 4, marker).unwrap();
    assert_eq!(nano.board.read(latch, 4).unwrap(), 0);
    assert_eq!(nano.board.read(CAL_STATUS, 4).unwrap(), 0);
    let cal = nano
        .cal
        .as_mut()
        .expect("CAL must be decoding the active track");
    let caller = cal.pc() | 1;
    cal.write_register(14, caller);
    cal.set_pc(panic);
    nano.board.set_core(bus::Core::B);
    for _ in 0..64 {
        cal.step(&mut CalPanicBus(&mut nano.board)).unwrap();
        assert!(CAL_STACK.contains(&cal.register(13)) || cal.register(13) == CAL_STACK.end);
        if cal.pc() == park {
            break;
        }
    }
    assert_eq!(cal.pc(), park);
    nano.board.set_core(bus::Core::A);

    assert_eq!(nano.board.read(latch, 4).unwrap(), 1);
    assert_eq!(nano.board.read(CAL_STATUS, 4).unwrap(), 0);
    assert_eq!(nano.board.read(layout::CRASH_BASE, 4).unwrap(), marker);
    assert!(nano.codec_unmuted());
    let active = nano.playback_probe();
    assert!(active.tx);
    assert_eq!(active.dma_channels, 1 << 5);

    for _ in 0..100 {
        nano.run(250_000).unwrap();
        if nano.board.cal_reset_asserted() {
            break;
        }
    }
    assert!(
        nano.board.cal_reset_asserted(),
        "Core A must retire the faulted CAL worker"
    );
    let stopped = nano.playback_probe();
    assert!(!stopped.tx);
    assert_eq!(stopped.dma_channels, 0);
    assert!(!nano.codec_unmuted());
    assert_eq!(nano.board.read(layout::CRASH_BASE, 4).unwrap(), marker);
    super::session_tests::check_reserved(&mut nano, "CAL fault and retirement");
    let status = nano.device_ntv1(15).unwrap();
    assert_eq!(status[4], 10, "worker fault");
    assert_eq!(status[13], 0x3000_0001, "software fault latch");
}
