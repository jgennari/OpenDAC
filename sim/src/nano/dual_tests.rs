use super::*;

const CODE_BASE: u32 = 0x0305_0400;
const HIGH_VECTORS: u32 = 0x0100_0000;
const HIGH_MIRROR: u32 = opendac::nano_layout::CAL_RX_BASE;
const SHARED: u32 = 0x0100_4000;
const CPU_ID: u32 = 0x5001_00fc;
const CAL_STATUS: u32 = 0x5001_00e4;
const CRU: u32 = 0x4018_0000;
const GATE: u32 = CRU + 0x80;
const RESET: u32 = CRU + 0xcc;
const CAL: u32 = 4;
const SYSTICK: u32 = 0xe000_e000;

fn firmware(code: &[u16]) -> Vec<u8> {
    let mut rx = vec![0; 1024];
    rx[..4].copy_from_slice(&0x0300_4000u32.to_le_bytes());
    for i in 1..256 {
        if !matches!(i, 7..=10 | 13) {
            rx[i * 4..i * 4 + 4].copy_from_slice(&0x0305_0401u32.to_le_bytes());
        }
    }
    rx.extend(code.iter().flat_map(|op| op.to_le_bytes()));
    if !rx.len().is_multiple_of(4) {
        rx.resize((rx.len() + 3) & !3, 0);
    }
    rx
}

#[derive(Default)]
struct Asm(Vec<u16>);

impl Asm {
    fn h(&mut self, value: u16) -> &mut Self {
        self.0.push(value);
        self
    }

    fn movs(&mut self, rd: u8, value: u8) -> &mut Self {
        self.h(0x2000 | u16::from(rd) << 8 | u16::from(value))
    }

    fn movw(&mut self, rd: u8, value: u16) -> &mut Self {
        let i = (value >> 11) & 1;
        let imm4 = (value >> 12) & 0xf;
        let imm3 = (value >> 8) & 7;
        let imm8 = value & 0xff;
        self.h(0xf240 | (i << 10) | imm4);
        self.h((imm3 << 12) | u16::from(rd) << 8 | imm8)
    }

    fn movt(&mut self, rd: u8, value: u16) -> &mut Self {
        let i = (value >> 11) & 1;
        let imm4 = (value >> 12) & 0xf;
        let imm3 = (value >> 8) & 7;
        let imm8 = value & 0xff;
        self.h(0xf2c0 | (i << 10) | imm4);
        self.h((imm3 << 12) | u16::from(rd) << 8 | imm8)
    }

    fn mov32(&mut self, rd: u8, value: u32) -> &mut Self {
        self.movw(rd, value as u16);
        self.movt(rd, (value >> 16) as u16)
    }

    fn ldr(&mut self, rt: u8, rn: u8, offset: u8) -> &mut Self {
        assert_eq!(offset & 3, 0);
        self.h(0x6800 | u16::from(offset / 4) << 6 | u16::from(rn) << 3 | u16::from(rt))
    }

    fn str(&mut self, rt: u8, rn: u8, offset: u8) -> &mut Self {
        assert_eq!(offset & 3, 0);
        self.h(0x6000 | u16::from(offset / 4) << 6 | u16::from(rn) << 3 | u16::from(rt))
    }

    fn ldrb(&mut self, rt: u8, rn: u8, offset: u8) -> &mut Self {
        assert!(offset < 32);
        self.h(0x7800 | u16::from(offset) << 6 | u16::from(rn) << 3 | u16::from(rt))
    }

    fn strb(&mut self, rt: u8, rn: u8, offset: u8) -> &mut Self {
        assert!(offset < 32);
        self.h(0x7000 | u16::from(offset) << 6 | u16::from(rn) << 3 | u16::from(rt))
    }

    fn cmp_imm(&mut self, rn: u8, value: u8) -> &mut Self {
        self.h(0x2800 | u16::from(rn) << 8 | u16::from(value))
    }

    fn adds(&mut self, rd: u8, imm: u8) -> &mut Self {
        self.h(0x3000 | u16::from(rd) << 8 | u16::from(imm))
    }

    fn subs(&mut self, rd: u8, imm: u8) -> &mut Self {
        self.h(0x3800 | u16::from(rd) << 8 | u16::from(imm))
    }

    fn nop(&mut self) -> &mut Self {
        self.h(0xbf00)
    }

    fn wfi(&mut self) -> &mut Self {
        self.h(0xbf30)
    }

    fn udf(&mut self) -> &mut Self {
        self.h(0xde00)
    }

    fn b_to(&mut self, target: usize) -> &mut Self {
        let delta = target as i32 - self.0.len() as i32 - 2;
        assert!((-1024..=1023).contains(&delta));
        self.h(0xe000 | (delta as u16 & 0x07ff))
    }

    fn b_cond(&mut self, condition: u8, target: usize) -> &mut Self {
        let delta = target as i32 - self.0.len() as i32 - 2;
        assert!((-128..=127).contains(&delta));
        self.h(0xd000 | u16::from(condition) << 8 | (delta as i8 as u8 as u16))
    }

    fn ldrex(&mut self, rt: u8, rn: u8) -> &mut Self {
        self.h(0xe850 | u16::from(rn));
        self.h(u16::from(rt) << 12 | 0x0f00)
    }

    fn strex(&mut self, rd: u8, rt: u8, rn: u8) -> &mut Self {
        self.h(0xe840 | u16::from(rn));
        self.h(u16::from(rt) << 12 | u16::from(rd) << 8)
    }
}

fn load_loop() -> Nano {
    Nano::load(&firmware(&[0xe7fe])).unwrap()
}

fn poke_high(nano: &mut Nano, address: u32, value: u32) {
    nano.board.write(address, 4, value).unwrap();
}

fn peek_high(nano: &mut Nano, address: u32) -> u32 {
    nano.board.read(address, 4).unwrap()
}

fn peek_board(nano: &mut Nano, address: u32) -> u32 {
    nano.board.read(address, 4).unwrap()
}

fn poke_board(nano: &mut Nano, address: u32, value: u32) {
    nano.board.write(address, 4, value).unwrap();
}

fn stage_core_b(nano: &mut Nano, asm: &Asm) {
    poke_high(nano, HIGH_VECTORS, 0x0100_3000);
    poke_high(nano, HIGH_VECTORS + 4, 0x0000_0801);
    poke_high(nano, HIGH_VECTORS + 8, 0x0000_0c01);
    let mut fault = Asm::default();
    fault.wfi();
    let fault_index = fault.0.len();
    fault.b_to(fault_index);
    place(nano, 0x0100_0c00, &fault.0);
    place(nano, 0x0100_0800, &asm.0);
}

fn place(nano: &mut Nano, address: u32, words: &[u16]) {
    for (index, pair) in words.chunks(2).enumerate() {
        let mut bytes = [0; 4];
        bytes[..2].copy_from_slice(&pair[0].to_le_bytes());
        if pair.len() == 2 {
            bytes[2..].copy_from_slice(&pair[1].to_le_bytes());
        }
        nano.board
            .write(address + index as u32 * 4, 4, u32::from_le_bytes(bytes))
            .unwrap();
    }
}

fn release_cal(nano: &mut Nano) {
    poke_board(nano, GATE, CAL << 16);
    poke_board(nano, RESET, CAL << 16);
}

fn assert_cal_reset(nano: &mut Nano) {
    poke_board(nano, RESET, (CAL << 16) | CAL);
}

fn playback_clocks(nano: &mut Nano) {
    poke_board(nano, CRU + 0x04, 0x01c0_0040);
    poke_board(nano, CRU + 0x14, 0x7007_0333);
}

#[test]
fn dual_core_cpu_id_zero_alias_and_shared_high_ram() {
    let mut nano = load_loop();
    assert_eq!(peek_board(&mut nano, CPU_ID), 0);
    assert_eq!(peek_board(&mut nano, GATE), CAL);
    assert_eq!(peek_board(&mut nano, RESET), CAL);
    assert!(nano.board.read(0x0000_0004, 4).is_err());

    let mut b = Asm::default();
    b.mov32(0, CPU_ID);
    b.ldr(1, 0, 0);
    b.mov32(2, SHARED);
    b.str(1, 2, 0);
    b.movs(3, 0x5a);
    b.movw(4, 0x4004);
    b.str(3, 4, 0);
    let loop_at = b.0.len();
    b.b_to(loop_at);
    stage_core_b(&mut nano, &b);

    release_cal(&mut nano);
    nano.run(200).unwrap();
    assert_eq!(peek_high(&mut nano, SHARED), 1);
    assert_eq!(peek_high(&mut nano, SHARED + 4), 0x5a);
    assert_eq!(peek_high(&mut nano, HIGH_VECTORS), 0x0100_3000);
    assert_eq!(peek_board(&mut nano, CPU_ID), 0);
}

#[test]
fn higher_ram_mirror_is_separate_from_sysram_and_rx() {
    let mut nano = load_loop();
    let original = peek_board(&mut nano, CODE_BASE);
    poke_high(&mut nano, HIGH_MIRROR, 0x1122_3344);
    poke_high(&mut nano, HIGH_MIRROR + 0x24ffc, 0x5566_7788);
    poke_high(&mut nano, HIGH_MIRROR - 4, 0x99aa_bbcc);
    assert_eq!(peek_high(&mut nano, HIGH_MIRROR), 0x1122_3344);
    assert_eq!(peek_high(&mut nano, HIGH_MIRROR + 0x24ffc), 0x5566_7788);
    assert_eq!(peek_high(&mut nano, HIGH_MIRROR - 4), 0x99aa_bbcc);
    assert_eq!(peek_high(&mut nano, 0x0100_0000 + 0x14ffc), 0);
    assert_eq!(peek_board(&mut nano, CODE_BASE), original);
    assert!(nano.board.write(CODE_BASE, 4, 0).is_err());
}

#[test]
fn cru_masked_writes_gate_pause_reset_restart_and_clock_rate() {
    let mut nano = load_loop();
    let mut b = Asm::default();
    b.mov32(0, SHARED);
    let loop_at = b.0.len();
    b.ldr(1, 0, 0);
    b.adds(1, 1);
    b.str(1, 0, 0);
    b.b_to(loop_at);
    stage_core_b(&mut nano, &b);

    // Upper-half write mask leaves unselected CRU bits untouched.
    poke_board(&mut nano, CRU + 0x04, 0x01c0_0000);
    assert_eq!(peek_board(&mut nano, CRU + 0x04), 0x9401);
    playback_clocks(&mut nano);
    assert_eq!(peek_board(&mut nano, CRU + 0x04), 0x9441);
    assert_eq!(peek_board(&mut nano, CRU + 0x14), 0x0333);
    assert_eq!(nano.board.cal_steps_per_core_a(), 4);

    release_cal(&mut nano);
    nano.run(4).unwrap();
    let first = peek_high(&mut nano, SHARED);
    assert!(first > 0);

    // Gating pauses the calculation core without discarding its state.
    poke_board(&mut nano, GATE, (CAL << 16) | CAL);
    let paused = peek_high(&mut nano, SHARED);
    nano.run(40).unwrap();
    assert_eq!(peek_high(&mut nano, SHARED), paused);
    poke_board(&mut nano, GATE, CAL << 16);
    nano.run(4).unwrap();
    assert!(peek_high(&mut nano, SHARED) > paused);

    // Reset discards the context; release restarts from the staged vectors.
    assert_cal_reset(&mut nano);
    nano.run(4).unwrap();
    assert_eq!(peek_board(&mut nano, CAL_STATUS), 0);
    poke_high(&mut nano, SHARED, 0);
    poke_board(&mut nano, RESET, CAL << 16);
    nano.run(4).unwrap();
    assert_eq!(peek_high(&mut nano, SHARED), first);
}

#[test]
fn per_core_systick_is_independent_and_advances_between_reads() {
    let mut a = Asm::default();
    a.mov32(0, SYSTICK);
    a.mov32(1, 0x00ff_ffff);
    a.str(1, 0, 0x14);
    a.movs(1, 0);
    a.str(1, 0, 0x18);
    a.movs(1, 5);
    a.str(1, 0, 0x10);
    a.mov32(4, 0x0301_0000);
    a.ldr(2, 0, 0x18);
    a.nop();
    a.nop();
    a.ldr(3, 0, 0x18);
    a.str(2, 4, 0);
    a.str(3, 4, 4);
    a.str(1, 4, 8);
    let loop_at = a.0.len();
    a.b_to(loop_at);
    let firmware_words = a.0.clone();

    // Core B uses a distinct reload and records its own timestamp.
    let mut b = Asm::default();
    b.mov32(0, SYSTICK);
    b.mov32(1, 0x0000_1234);
    b.str(1, 0, 0x14);
    b.movs(1, 0);
    b.str(1, 0, 0x18);
    b.movs(1, 5);
    b.str(1, 0, 0x10);
    b.mov32(4, SHARED);
    b.ldr(2, 0, 0x18);
    b.nop();
    b.nop();
    b.nop();
    b.ldr(3, 0, 0x18);
    b.str(2, 4, 0);
    b.str(3, 4, 4);
    b.ldr(5, 0, 0x14);
    b.str(5, 4, 8);
    let loop_at = b.0.len();
    b.b_to(loop_at);

    let mut nano = Nano::load(&firmware(&firmware_words)).unwrap();
    stage_core_b(&mut nano, &b);
    playback_clocks(&mut nano);
    release_cal(&mut nano);
    nano.run(64).unwrap();
    let first_a = peek_board(&mut nano, 0x0301_0000);
    let second_a = peek_board(&mut nano, 0x0301_0004);
    assert_ne!(first_a, second_a);
    assert_eq!(peek_high(&mut nano, SHARED + 8), 0x1234);
    let first_b = peek_high(&mut nano, SHARED);
    let second_b = peek_high(&mut nano, SHARED + 4);
    assert_ne!(first_b, second_b);
    // The boosted calculation core ticks four times per Core A cycle.
    let delta_a = first_a.wrapping_sub(second_a) & 0x00ff_ffff;
    let delta_b = first_b.wrapping_sub(second_b) & 0x00ff_ffff;
    assert!(delta_b > delta_a, "{delta_b} <= {delta_a}");
    assert_ne!(peek_board(&mut nano, SYSTICK + 0x14), 0x1234);
}

#[test]
fn missing_ack_and_fault_paths_report_through_cal_status() {
    let mut nano = load_loop();
    let mut park = Asm::default();
    let loop_at = park.0.len();
    park.wfi();
    park.b_to(loop_at);
    stage_core_b(&mut nano, &park);
    poke_board(&mut nano, SYSTICK + 0x14, 0x00ff_ffff);
    poke_board(&mut nano, SYSTICK + 0x18, 0);
    poke_board(&mut nano, SYSTICK + 0x10, 5);
    release_cal(&mut nano);
    let before = peek_board(&mut nano, SYSTICK + 0x18);
    nano.run(64).unwrap();
    let after = peek_board(&mut nano, SYSTICK + 0x18);
    assert_ne!(before, after);
    assert_eq!(peek_board(&mut nano, CAL_STATUS), 0);

    // Invalid instruction faults only the calculation core.
    assert_cal_reset(&mut nano);
    let mut fault = Asm::default();
    fault.udf();
    stage_core_b(&mut nano, &fault);
    poke_board(&mut nano, RESET, CAL << 16);
    nano.run(32).unwrap();
    assert_eq!(peek_board(&mut nano, CAL_STATUS), 0xc);
    assert_cal_reset(&mut nano);
    assert_eq!(peek_board(&mut nano, CAL_STATUS), 0);
}

#[test]
fn missing_ack_times_out_on_core_a_without_a_fault() {
    let result = 0x0301_0100u32;
    let mut a = Asm::default();
    a.mov32(0, SHARED);
    a.movs(4, 10);
    let wait = a.0.len();
    a.ldrb(1, 0, 0);
    a.cmp_imm(1, 0);
    let ack_branch = a.0.len();
    a.h(0);
    a.subs(4, 1);
    a.b_cond(1, wait);
    a.mov32(2, result);
    a.mov32(3, 0xdead_beef);
    a.str(3, 2, 0);
    let done = a.0.len();
    let delta = done as i32 - ack_branch as i32 - 2;
    a.0[ack_branch] = 0xd000 | (1 << 8) | (delta as i8 as u8 as u16);
    let end = a.0.len();
    a.b_to(end);

    let mut b = Asm::default();
    let park = b.0.len();
    b.wfi();
    b.b_to(park);

    let mut nano = Nano::load(&firmware(&a.0)).unwrap();
    stage_core_b(&mut nano, &b);
    release_cal(&mut nano);
    nano.run(400).unwrap();
    assert_eq!(peek_board(&mut nano, result), 0xdead_beef);
    assert_eq!(peek_board(&mut nano, CAL_STATUS), 0);
}

#[test]
fn cross_core_exclusive_monitor_invalidation() {
    let mut nano = load_loop();
    let shared = 0x0301_0040;
    poke_board(&mut nano, shared, 0x1111);

    let mut a = Asm::default();
    a.mov32(0, shared);
    a.movw(1, 0x1111);
    a.str(1, 0, 0);
    a.ldrex(2, 0);
    a.movs(1, 1);
    a.str(1, 0, 0x20);
    let poll = a.0.len();
    a.ldr(3, 0, 0);
    a.movw(4, 0x2222);
    // SUBS r3, r3, r4 so zero flag marks equality.
    a.h(0x1b1b);
    // bne poll
    a.b_cond(1, poll);
    a.movw(1, 0x3333);
    a.strex(5, 1, 0);
    a.str(5, 0, 4);
    a.ldr(6, 0, 0);
    a.str(6, 0, 8);
    a.ldrex(2, 0);
    a.strex(5, 1, 0);
    a.str(5, 0, 12);
    a.ldr(6, 0, 0);
    a.str(6, 0, 16);
    let loop_at = a.0.len();
    a.b_to(loop_at);

    let mut b = Asm::default();
    b.mov32(0, shared);
    let wait = b.0.len();
    b.ldr(2, 0, 0x20);
    b.cmp_imm(2, 0);
    b.b_cond(0, wait);
    b.movw(1, 0x2222);
    b.str(1, 0, 0);
    let loop_at = b.0.len();
    b.b_to(loop_at);

    let firmware_words = a.0;
    let mut nano = Nano::load(&firmware(&firmware_words)).unwrap();
    poke_board(&mut nano, shared, 0x1111);
    stage_core_b(&mut nano, &b);
    release_cal(&mut nano);
    nano.run(200).unwrap();
    assert_eq!(peek_board(&mut nano, shared + 4), 1);
    assert_eq!(peek_board(&mut nano, shared + 8), 0x2222);
    assert_eq!(peek_board(&mut nano, shared + 12), 0);
    assert_eq!(peek_board(&mut nano, shared + 16), 0x3333);
}

#[test]
fn synthetic_mailbox_requests_and_pcm_publication() {
    let shared = 0x0100_4000u32;
    let log = 0x0301_0100u32;

    let mut a = Asm::default();
    a.mov32(0, shared);
    a.mov32(4, log);
    a.movs(5, 3);
    a.movs(6, 0);
    let request = a.0.len();
    a.str(6, 0, 4);
    a.movs(1, 1);
    a.strb(1, 0, 0);
    let wait_ready = a.0.len();
    a.ldrb(2, 0, 1);
    a.cmp_imm(2, 0);
    a.b_cond(0, wait_ready);
    a.ldr(3, 0, 0x20);
    a.str(3, 4, 0);
    a.adds(4, 4);
    a.movs(2, 0);
    a.strb(2, 0, 1);
    a.adds(6, 0x10);
    a.subs(5, 1);
    a.b_cond(1, request);
    let done = a.0.len();
    a.b_to(done);

    let mut b = Asm::default();
    b.mov32(0, shared);
    let wait_request = b.0.len();
    b.ldrb(1, 0, 0);
    b.cmp_imm(1, 1);
    b.b_cond(1, wait_request);
    b.ldr(3, 0, 4);
    b.adds(3, 1);
    b.str(3, 0, 0x20);
    b.movs(2, 1);
    b.strb(2, 0, 1);
    b.movs(2, 0);
    b.strb(2, 0, 0);
    let wait_ack = b.0.len();
    b.ldrb(1, 0, 1);
    b.cmp_imm(1, 0);
    b.b_cond(1, wait_ack);
    b.b_to(wait_request);

    let mut nano = Nano::load(&firmware(&a.0)).unwrap();
    stage_core_b(&mut nano, &b);
    release_cal(&mut nano);
    nano.run(400).unwrap();
    for (index, expected) in [1u32, 0x11, 0x21].into_iter().enumerate() {
        assert_eq!(peek_board(&mut nano, log + index as u32 * 4), expected);
    }
    assert_eq!(peek_high(&mut nano, shared), 0);
    assert_eq!(peek_high(&mut nano, shared + 4), 0x20);
}

#[test]
fn branch_to_staged_fault_vector_reports_cal_fault() {
    let mut nano = load_loop();
    let mut b = Asm::default();
    b.mov32(0, 0x0000_0c01);
    // mov pc, r0
    b.h(0x4687);
    stage_core_b(&mut nano, &b);
    release_cal(&mut nano);
    nano.run(16).unwrap();
    assert_eq!(peek_board(&mut nano, CAL_STATUS), 0xc);
}

#[test]
fn i2s_clock_registers_derive_native_word_cadence() {
    let mut nano = load_loop();
    let ckr = 0x4003_0008u32;
    for (fraction, clock, parent_playback) in [
        (0x0093_0271u32, 0x0003_3f3f, true),
        (0x0020_007d, 0x0003_3f3f, true),
        (0x0093_0271, 0x0001_3f3f, true),
        (0x0020_007d, 0x0001_3f3f, true),
        (0x0020_007d, 0x0003_3f3f, false),
    ] {
        if parent_playback {
            poke_board(&mut nano, CRU + 0x04, 0x01c0_0040);
            poke_board(&mut nano, CRU + 0x14, 0x7007_0333);
            poke_board(&mut nano, CRU + 0x20, (0x937f << 16) | 0x0103);
        } else {
            poke_board(&mut nano, CRU + 0x04, 0x01c0_0100);
            poke_board(&mut nano, CRU + 0x14, 0x7007_0330);
            poke_board(&mut nano, CRU + 0x20, (0x937f << 16) | 0x0100);
        }
        poke_board(&mut nano, ckr, clock);
        poke_board(&mut nano, CRU + 0x54, fraction);
        let expected = match (clock, fraction) {
            (0x0003_3f3f, 0x0093_0271) => (147, 80_000), // 44.1 kHz
            (0x0003_3f3f, 0x0020_007d) => (1, 500),      // 48 kHz
            (0x0001_3f3f, 0x0093_0271) => (147, 40_000), // 88.2 kHz
            (0x0001_3f3f, 0x0020_007d) => (1, 250),      // 96 kHz
            _ => unreachable!(),
        };
        assert_eq!(nano.board.audio.clock_ratio(), expected);
    }
}

#[test]
fn wfi_sleeps_core_a_until_nvic_pending_and_parks_core_b() {
    let mut a = Asm::default();
    a.movs(0, 0);
    a.wfi();
    a.movs(0, 0x42);
    let end = a.0.len();
    a.b_to(end);
    let handler_index = a.0.len();
    a.h(0x4770); // bx lr
    let handler_addr = CODE_BASE + handler_index as u32 * 2;

    let mut b = Asm::default();
    let park = b.0.len();
    b.wfi();
    b.b_to(park);

    let mut rx = firmware(&a.0);
    // Point IRQ 6 (exception 22) to the `bx lr` handler in RX.
    rx[22 * 4..22 * 4 + 4].copy_from_slice(&(handler_addr | 1).to_le_bytes());
    let mut nano = Nano::load(&rx).unwrap();
    // Point VTOR at RX vectors and enable IRQ 6 in NVIC ISER.
    poke_board(&mut nano, 0xe000_ed08, 0x0305_0000);
    poke_board(&mut nano, 0xe000_e100, 1 << 6);

    stage_core_b(&mut nano, &b);
    release_cal(&mut nano);
    poke_board(&mut nano, SYSTICK + 0x14, 0x00ff_ffff);
    poke_board(&mut nano, SYSTICK + 0x18, 0);
    poke_board(&mut nano, SYSTICK + 0x10, 5);

    nano.run(1_000).unwrap();
    assert!(nano.cpu.waiting());
    assert!(nano.cal.as_ref().unwrap().waiting());
    assert_eq!(nano.cpu.register(0), 0);
    assert_eq!(nano.cycles(), 2_000);
    assert_eq!(peek_board(&mut nano, SYSTICK + 0x18), 0x0100_0000 - 2_000);

    // Pend IRQ 6 through ISPR and confirm Core A wakes, handles it, and resumes.
    poke_board(&mut nano, 0xe000_e200, 1 << 6);
    nano.run(64).unwrap();
    assert!(!nano.cpu.waiting());
    assert_eq!(nano.cpu.register(0), 0x42);
    // Core B stays parked until reset.
    assert!(nano.cal.as_ref().unwrap().waiting());
}

#[test]
fn core_a_write_during_spin_detection_prevents_stale_sleep() {
    let mut b = Asm::default();
    b.mov32(0, SHARED);
    let wait = b.0.len();
    b.ldrb(1, 0, 0);
    b.cmp_imm(1, 0);
    b.b_cond(0, wait);
    b.movs(2, 0x77);
    b.str(2, 0, 4);
    let end = b.0.len();
    b.b_to(end);

    let mut nano = load_loop();
    stage_core_b(&mut nano, &b);
    release_cal(&mut nano);
    nano.sync_cal().unwrap();
    for _ in 0..256 {
        nano.run_cal(1, false).unwrap();
        if nano.board.cal_watch_tracking && nano.cal_track_steps == 1 {
            break;
        }
    }
    assert!(nano.board.cal_watch_tracking);
    assert_eq!(nano.cal_track_steps, 1);
    poke_high(&mut nano, SHARED + 16, 1);
    assert!(!nano.board.cal_track_watch.dirty);
    poke_high(&mut nano, SHARED, 1);
    assert!(nano.board.cal_track_watch.dirty);
    nano.run(64).unwrap();
    assert_eq!(peek_high(&mut nano, SHARED + 4), 0x77);
}

#[test]
fn core_b_pure_spin_loop_sleeps_and_wakes_on_core_a_write() {
    let mut b = Asm::default();
    b.mov32(0, SHARED);
    let wait = b.0.len();
    b.ldrb(1, 0, 0);
    b.cmp_imm(1, 0);
    b.b_cond(0, wait);
    b.movs(2, 0x77);
    b.str(2, 0, 4);
    let end = b.0.len();
    b.b_to(end);

    let mut nano = load_loop();
    stage_core_b(&mut nano, &b);
    release_cal(&mut nano);
    nano.run(2_000).unwrap();
    assert!(nano.board.cal_sleep_active);
    assert_eq!(peek_high(&mut nano, SHARED + 4), 0);

    // An unrelated write in HIGHRAM must not wake the watcher.
    poke_high(&mut nano, SHARED + 0x10, 0x1234_5678);
    assert!(nano.board.cal_sleep_active);

    // Writing the watched word wakes Core B immediately.
    poke_high(&mut nano, SHARED, 1);
    assert!(!nano.board.cal_sleep_active);
    nano.run(64).unwrap();
    assert_eq!(peek_high(&mut nano, SHARED + 4), 0x77);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
#[ignore = "requires a linked audio-engine-output-irq ELF and a release build"]
fn linked_core_b_serves_requests_and_publishes_pcm() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let path = opendac_xtask::player::test_image();
    let elf =
        std::fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    let file = std::fs::read(root.join("board/tests/fixtures/pulse.flac")).unwrap();
    let packed = u64::from_be_bytes(file[18..26].try_into().unwrap());
    let declared_frames = (packed & ((1 << 36) - 1)) as usize;

    let mut nano = Nano::load(&elf).unwrap();
    use opendac::nano_layout::CAL_RX_BASE;
    let image = opendac_xtask::elf::Elf::parse(&elf).unwrap();
    let symbol = |name| image.symbols_named(name)[0].value;
    let source = symbol("__cal_rx_source");
    let run_end = CAL_RX_BASE + (symbol("__cal_rx_limit") - source);
    for address in (CAL_RX_BASE - 4..run_end + 4).step_by(4) {
        poke_high(&mut nano, address, 0x5a5a_a5a5);
    }
    nano.mount(vec![("track.flac".into(), file.clone())])
        .unwrap();
    for _ in 0..16 {
        nano.run(1_000_000).unwrap();
        nano.drain();
    }
    for _ in 0..2 {
        nano.input(opendac::ui::Event::Select);
        for _ in 0..5 {
            nano.run(1_000_000).unwrap();
            nano.drain();
        }
    }
    nano.input(opendac::ui::Event::Play);
    let mut released = false;
    for _ in 0..40 {
        if let Err(error) = nano.run(500_000) {
            panic!("linked player failed before CAL release: {error}");
        }
        nano.drain();
        let reset = peek_board(&mut nano, RESET);
        let gate = peek_board(&mut nano, GATE);
        if reset & CAL == 0 && gate & CAL == 0 {
            released = true;
            break;
        }
    }
    assert!(released, "linked firmware did not release CAL");
    for address in (CAL_RX_BASE..run_end).step_by(4) {
        let expected = peek_board(&mut nano, source + (address - CAL_RX_BASE));
        assert_eq!(peek_high(&mut nano, address), expected, "{address:#010x}");
    }
    assert_eq!(peek_high(&mut nano, CAL_RX_BASE - 4), 0x5a5a_a5a5);
    assert_eq!(peek_high(&mut nano, run_end), 0x5a5a_a5a5);
    // CAL waits for the startup PEQ bank before reading any input. Allow
    // the foreground to submit it, then intercept the first metadata read.
    let shared = 0x0100_3000u32;
    let input_state = shared + 0xc22;
    for _ in 0..1_000_000 {
        if nano.board.read(input_state, 1).unwrap() == 1 {
            break;
        }
        nano.run(32).unwrap();
    }
    assert_eq!(nano.board.read(input_state, 1).unwrap(), 1);
    // Park Core A to service CAL directly through the mailbox.
    let park = 0x0301_0000u32;
    nano.board.write(park, 2, 0xe7fe).unwrap();
    nano.cpu.set_pc(park);

    // The IRQ mailbox stores the decoder timing peak after the two PCM slots.
    // Target-side assertions in decode_core.rs guard these offsets.
    let input_bytes = shared + 0x814;
    let request_offset = input_bytes + 1024;
    let request_len = request_offset + 4;
    let input_len = request_len + 4;
    let flags = input_len + 4;
    let read_byte = |nano: &mut Nano, address: u32| nano.board.read(address, 1).unwrap() as u8;
    let write_byte = |nano: &mut Nano, address: u32, value: u8| {
        nano.board.write(address, 1, u32::from(value)).unwrap();
    };

    write_byte(&mut nano, flags, 0);
    let mut frames = Vec::new();
    let mut requests = 0u32;
    let mut finished = false;
    for _ in 0..2_000 {
        nano.run(20_000).unwrap();
        nano.drain();
        for slot in 0..2u32 {
            let base = shared + slot * 0x408;
            if read_byte(&mut nano, base + 0x404) == 0 {
                continue;
            }
            let len = peek_high(&mut nano, base + 0x400) as usize;
            assert!((1..=128).contains(&len), "invalid PCM length {len}");
            for index in 0..len {
                let address = base + index as u32 * 8;
                let left = peek_high(&mut nano, address) as i32;
                let right = peek_high(&mut nano, address + 4) as i32;
                frames.push([left, right]);
            }
            write_byte(&mut nano, base + 0x404, 0);
        }
        if read_byte(&mut nano, flags + 2) == 1 {
            let offset = peek_high(&mut nano, request_offset) as usize;
            let len = peek_high(&mut nano, request_len) as usize;
            assert!(len <= 1024 && offset + len <= file.len());
            for index in 0..len {
                write_byte(&mut nano, input_bytes + index as u32, file[offset + index]);
            }
            poke_high(&mut nano, input_len, len as u32);
            write_byte(&mut nano, flags + 2, 2);
            requests += 1;
        }
        let status = read_byte(&mut nano, flags + 1);
        if status >= 2 {
            assert!(status == 2, "linked Core B terminal status {status}");
            finished = true;
            break;
        }
    }
    assert!(finished, "linked Core B did not reach EOF");
    // Drain any final slot published before the terminal status was visible.
    for slot in 0..2u32 {
        let base = shared + slot * 0x408;
        if read_byte(&mut nano, base + 0x404) != 0 {
            let len = peek_high(&mut nano, base + 0x400) as usize;
            for index in 0..len {
                let address = base + index as u32 * 8;
                frames.push([
                    peek_high(&mut nano, address) as i32,
                    peek_high(&mut nano, address + 4) as i32,
                ]);
            }
        }
    }
    assert!(requests > 0, "no compressed input request was served");
    assert_eq!(frames.len(), declared_frames);
    assert!(frames.iter().flatten().any(|&sample| sample != 0));
}

pub(super) const PLAYBACK_CANDIDATE: std::ops::Range<u32> = 0x0304_0000..0x0304_8000;

// Simulator-only placement experiment. This does not claim ownership of the
// gap or enable player fetches. The guest writes every instruction, calls
// from resident RX and replaces the code only after returning.
#[test]
fn core_a_replaces_full_playback_window() {
    use opendac::nano_layout::{COMPANION_END, FOREGROUND_START, KIB};
    const BASE: u32 = PLAYBACK_CANDIDATE.start;
    const END: u32 = PLAYBACK_CANDIDATE.end;
    const SIZE: u32 = END - BASE;
    const _: () = assert!(SIZE == 32 * KIB);
    const _: () = assert!(COMPANION_END < BASE && END < FOREGROUND_START);
    let mut code = Asm::default();
    for (pass, increment) in [1u32, 3, 1].into_iter().enumerate() {
        // Two ADDS r0, #imm per word except the final BX LR.
        let add = 0x3000 | increment;
        code.mov32(1, BASE)
            .mov32(2, add | (add << 16))
            .mov32(3, SIZE / 4 - 1);
        let fill = code.0.len();
        code.str(2, 1, 0)
            .adds(1, 4)
            .subs(3, 1)
            .b_cond(1, fill)
            .mov32(2, add | 0x4770_0000)
            .str(2, 1, 0)
            .h(0xf3bf)
            .h(0x8f4f) // DSB
            .h(0xf3bf)
            .h(0x8f6f) // ISB
            .movs(0, 0)
            .mov32(1, BASE | 1)
            .h(0x4788) // BLX r1
            .mov32(1, 0x0300_4000)
            .str(0, 1, pass as u8 * 4);
    }
    let done = CODE_BASE + 2 * code.0.len() as u32;
    code.h(0xe7fe);
    let mut nano = Nano::load(&firmware(&code.0)).unwrap();
    let guards = || {
        (COMPANION_END..BASE)
            .chain(END..FOREGROUND_START)
            .step_by(4)
    };
    for address in guards() {
        poke_board(&mut nano, address, !address);
    }
    nano.run(160_000).unwrap();
    assert_eq!(nano.cpu.pc(), done);
    let results = [0, 4, 8].map(|offset| peek_board(&mut nano, 0x0300_4000 + offset));
    assert_eq!(results, [16383, 49149, 16383]);
    for address in guards() {
        assert_eq!(peek_board(&mut nano, address), !address, "{address:#x}");
    }
}
