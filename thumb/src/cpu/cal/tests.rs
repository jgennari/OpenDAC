use super::*;

const CODE: u32 = 0x0307_012a; // Deliberately different from the profiling ELF.
const DATA_LEN: usize = 0x1000;

#[derive(Clone)]
struct TestBus {
    code: [u16; 128],
    code_base: u32,
    data: Vec<u8>,
    direct: bool,
    pending: Option<(u32, u8)>,
}

impl TestBus {
    fn new(code: &[u16]) -> Self {
        let mut bus = Self {
            code: [0; 128],
            code_base: CODE,
            data: (0..DATA_LEN).map(|i| ((i * 73) ^ (i >> 3)) as u8).collect(),
            direct: true,
            pending: None,
        };
        bus.put_code(0, code);
        bus
    }

    fn put_code(&mut self, byte_offset: usize, code: &[u16]) {
        let offset = byte_offset / 2;
        self.code[offset..offset + code.len()].copy_from_slice(code);
    }

    fn put_word(&mut self, offset: u32, value: u32) {
        write_word(&mut self.data, HIGH + offset, value);
    }
}

impl Bus for TestBus {
    fn cal_data(&mut self) -> Option<&mut [u8]> {
        self.direct.then_some(&mut self.data)
    }

    fn fetch16(&mut self, address: u32) -> Result<u16, String> {
        self.code
            .get((address.wrapping_sub(self.code_base) / 2) as usize)
            .copied()
            .ok_or_else(|| format!("unmapped fetch at {address:#x}"))
    }

    fn read(&mut self, address: u32, size: u32) -> Result<u32, String> {
        let offset = address.wrapping_sub(HIGH) as usize;
        let bytes = self
            .data
            .get(offset..)
            .and_then(|bytes| bytes.get(..size as usize));
        let mut value = [0u8; 4];
        value[..size as usize]
            .copy_from_slice(bytes.ok_or_else(|| format!("unmapped read at {address:#x}"))?);
        Ok(u32::from_le_bytes(value))
    }

    fn write(&mut self, address: u32, size: u32, value: u32) -> Result<(), String> {
        let offset = address.wrapping_sub(HIGH) as usize;
        self.data
            .get_mut(offset..)
            .and_then(|bytes| bytes.get_mut(..size as usize))
            .ok_or_else(|| format!("unmapped write at {address:#x}"))?
            .copy_from_slice(&value.to_le_bytes()[..size as usize]);
        Ok(())
    }

    fn pending_exception(&mut self) -> Option<(u32, u8)> {
        self.pending
    }
}

fn compare(configure: impl Fn() -> Cpu, bus: TestBus, budget: u32, expected_steps: u32) {
    let mut fast = configure();
    let mut slow = configure();
    let mut fast_bus = bus.clone();
    let mut slow_bus = bus;
    let steps = fast.run_cal_block(&mut fast_bus, budget);
    assert_eq!(steps, expected_steps);
    for _ in 0..steps {
        slow.step(&mut slow_bus).unwrap();
    }
    assert_eq!(fast.registers, slow.registers);
    assert!(fast.same_arch_state(&slow));
    assert_eq!(fast.back_edge, slow.back_edge);
    assert_eq!(fast.div48, slow.div48);
    assert_eq!(fast.apsr(), slow.apsr());
    assert_eq!(fast.cycles, slow.cycles);
    assert_eq!(fast.it, slow.it);
    assert_eq!(fast.exclusive, slow.exclusive);
    assert_eq!(fast_bus.data, slow_bus.data);
}

#[test]
fn multiply_accumulate_loops_match_interpreter() {
    for (wide, code) in [(false, DOT32), (true, DOT64)] {
        for (budget, steps) in [(6, 0), (8, 7), (23, 21), (100, 30)] {
            compare(
                || {
                    let mut cpu = Cpu::new(HIGH + 0x40, CODE);
                    cpu.set_apsr(0xf800_0000);
                    cpu.registers[0] = 0xd780_0000;
                    cpu.registers[5] = HIGH + 0x61;
                    if wide {
                        cpu.registers[1] = 0xffff_fffe;
                        cpu.registers[2] = 12;
                        cpu.registers[3] = HIGH + 0x121;
                    } else {
                        cpu.registers[1] = 12;
                        cpu.registers[2] = HIGH + 0x121;
                    }
                    cpu
                },
                TestBus::new(&code),
                budget,
                steps,
            );
        }
    }
}

#[test]
fn predictor_matches_interpreter_across_sample_boundaries() {
    for taps in [4u32, 8, 12] {
        let width = (taps * 4) as u16;
        let head = [
            0xf1ba,
            0x0f00 | (taps + 1) as u16,
            0xd331,
            0xf8d5,
            0x8000 | width,
            0x2000,
            0xf1be,
            0x0f00,
            0xd00a,
        ];
        let tail = [
            0x9901,
            0x4108,
            0x4440,
            0xeb00,
            0x010b,
            0x4561,
            0xd204,
            0x6028 | (width << 4),
            0x3504,
            0xf1aa,
            0x0a01,
            0xe7ca,
        ];
        let mut bus = TestBus::new(&head);
        bus.put_code(0x28, &[0x2100 | (width - 4), 0x464a]);
        bus.put_code(0x2c, &DOT32);
        bus.put_code(0x52, &tail);
        let steps = 20 + taps * 7;
        for shift in [0, 5, 31, 33, 256] {
            bus.put_word(0x44, shift);
            // Exercise normal, coefficient/output alias, and guard failure.
            for (coefficients, limit, budget, expected) in [
                (0x180, u32::MAX, steps, steps),
                (0x121, u32::MAX, steps * 4 - 1, steps * 3),
                (0x180, 0, steps, 0),
                (0xfff, u32::MAX, steps, 0),
            ] {
                compare(
                    || {
                        let mut cpu = Cpu::new(HIGH + 0x40, CODE);
                        cpu.set_apsr(0xf800_0000);
                        cpu.registers[5] = HIGH + 0x121;
                        cpu.registers[9] = HIGH + coefficients;
                        cpu.registers[10] = taps + 3;
                        cpu.registers[11] = 0x8000_0000;
                        cpu.registers[12] = limit;
                        cpu
                    },
                    bus.clone(),
                    budget,
                    expected,
                );
            }
        }
    }
}

fn fast_cpu(valid: u32, output: u32) -> Cpu {
    let mut cpu = Cpu::new(HIGH + 0x40, CODE);
    cpu.set_apsr(0xf800_0000);
    cpu.registers[0] = HIGH + output;
    cpu.registers[1] = HIGH + 0x300;
    cpu.registers[3] = 5;
    cpu.registers[4] = valid;
    cpu.registers[6] = HIGH + 0x401;
    cpu.registers[8] = 50;
    cpu.registers[9] = 0xe94c_f000;
    cpu
}

fn fast_bus() -> TestBus {
    let mut bus = TestBus::new(&FAST);
    bus.put_word(0x48, HIGH + 0x300);
    bus.put_word(0x4c, 0xf);
    bus.put_word(0x50, 4);
    bus.put_word(0x6c, u32::MAX);
    bus
}

#[test]
fn fast_sample_loop_matches_interpreter_with_refills_and_aliasing() {
    for (valid, output, budget, steps) in [
        (16, 0x200, 34, 0),
        (16, 0x200, 79, 35),
        (16, 0x200, 80, 80),
        (12, 0x200, 45, 45),
        (12, 0x58, 45, 45), // Output aliases the pointer spill.
        (12, 0x6c, 45, 45), // Output aliases the index spill.
        (12, 0xfff, 45, 0),
    ] {
        compare(|| fast_cpu(valid, output), fast_bus(), budget, steps);
    }
}

#[test]
fn fusion_declines_changed_code_and_ineligible_cpu_or_memory() {
    let mut bus = fast_bus();
    bus.code[FAST.len() - 1] ^= 1;
    compare(|| fast_cpu(16, 0x200), bus, 100, 0);
    let mut bus = fast_bus();
    bus.direct = false;
    compare(|| fast_cpu(16, 0x200), bus, 100, 0);
    let mut bus = fast_bus();
    bus.pending = Some((15, 0));
    compare(|| fast_cpu(16, 0x200), bus, 100, 0);
    compare(
        || {
            let mut cpu = fast_cpu(16, 0x200);
            cpu.exclusive = Some((HIGH + 0x200, 4));
            cpu
        },
        fast_bus(),
        100,
        0,
    );
    compare(
        || {
            let mut cpu = fast_cpu(16, 0x200);
            cpu.it = 8;
            cpu
        },
        fast_bus(),
        100,
        0,
    );
}

#[test]
fn mirror_fusion_revalidates_code_and_declines_mirror_stores() {
    let mut bus = fast_bus();
    bus.code_base = MIRROR.start + 0x24;
    bus.data.resize(0x60000, 0);
    let configure = |output| {
        let mut cpu = fast_cpu(16, output);
        cpu.registers[PC] = MIRROR.start + 0x24;
        cpu
    };
    compare(|| configure(0x200), bus.clone(), 35, 35);
    compare(|| configure(MIRROR.start - HIGH), bus.clone(), 35, 0);
    // A word that straddles the mirror boundary would also modify code.
    compare(|| configure(MIRROR.start - HIGH - 2), bus.clone(), 35, 0);
    bus.code[FAST.len() - 1] ^= 1;
    compare(|| configure(0x200), bus, 35, 0);
}

#[test]
fn o3_multiply_accumulate_loops_match_interpreter() {
    let mut bus64 = TestBus::new(&DOT64_O3);
    for i in 0..12u32 {
        bus64.put_word(0x100 + i * 4, (i as i32 * -131_071 + 42) as u32);
        bus64.put_word(0x200 + i * 4, (i as i32 * 513 - 900) as u32);
    }
    let cpu64 = || {
        let mut cpu = Cpu::new(HIGH + 0x400, CODE);
        cpu.registers[0] = 11;
        cpu.registers[1] = HIGH + 0x100;
        cpu.registers[3] = HIGH + 0x200 - 4;
        cpu.registers[5] = 0xffff_fffe;
        cpu.registers[6] = 0x8000_0001;
        cpu
    };
    compare(cpu64, bus64.clone(), 20, 18);
    compare(cpu64, bus64, 100, 72);

    let mut bus32 = TestBus::new(&DOT32_O3);
    for i in 0..8u32 {
        bus32.put_word(0x100 + i * 4, (i as i32 * 9_173 - 5_000) as u32);
        bus32.put_word(0x200 + i * 4, (i as i32 * -37 + 19) as u32);
    }
    let cpu32 = || {
        let mut cpu = Cpu::new(HIGH + 0x400, CODE);
        cpu.registers[0] = HIGH + 0x200 - 4;
        cpu.registers[1] = HIGH + 0x100;
        cpu.registers[5] = 0x1234_5678;
        cpu.registers[6] = 7;
        cpu
    };
    compare(cpu32, bus32.clone(), 17, 12);
    compare(cpu32, bus32, 100, 48);
}

#[test]
fn o3_fast_sample_loop_matches_interpreter_with_refills_and_exit() {
    let mut bus = TestBus::new(&FAST_O3_BODY);
    bus.put_word(0x414, HIGH + 0x210); // end_out: 4 samples at 0x200..0x210
    bus.put_word(0x418, 0x0f); // rice_mask (rice_param = 4)
    bus.put_word(0x41c, 4); // rice_param & 31
    bus.put_word(0x420, 16); // remaining bytes
    for (i, &byte) in [
        0x8b, 0x52, 0xc3, 0x91, 0x7a, 0x44, 0xe2, 0x6f, 0x99, 0xaa, 0xbb, 0xcc,
    ]
    .iter()
    .enumerate()
    {
        bus.data[0x300 + i] = byte;
    }
    let entry = CODE + 0x42;
    let cpu = || {
        let mut cpu = Cpu::new(HIGH + 0x400, entry);
        cpu.registers[1] = 5; // rice_param + 1
        cpu.registers[4] = 0xb540_0000; // left-aligned bit buffer (10 valid bits)
        cpu.registers[5] = HIGH + 0x200; // out ptr
        cpu.registers[8] = 0; // sample index
        cpu.registers[11] = 10; // valid bits <= 15 triggers 16-bit refill
        cpu.registers[12] = 12; // remaining input bytes
        cpu.registers[LR] = HIGH + 0x300; // input ptr
        cpu
    };
    compare(cpu, bus.clone(), 39, 39);
    compare(cpu, bus.clone(), 68, 68);
    compare(cpu, bus, 200, 136);
}

fn put_branch(bus: &mut TestBus, from: usize, to: usize, link: bool) {
    let offset = (to as i32 - (from as i32 + 4)) as u32;
    let s = (offset >> 24) & 1;
    let j1 = 1 ^ ((offset >> 23) & 1) ^ s;
    let j2 = 1 ^ ((offset >> 22) & 1) ^ s;
    let first = 0xf000 | (s << 10) | ((offset >> 12) & 0x3ff);
    let second =
        (if link { 0xd000 } else { 0x9000 }) | (j1 << 13) | (j2 << 11) | ((offset >> 1) & 0x7ff);
    bus.put_code(from, &[first as u16, second as u16]);
}

#[test]
fn outlined_dot_matches_interpreter_at_loop_and_exit_boundaries() {
    for wide in [false, true] {
        for (entry, helper) in [(0, 0x90), (0x90, 0)] {
            let mut bus = TestBus::new(&[]);
            let (adds, beq, body) = if wide {
                (0x1d15, 0xd009, DOT64_OUTLINED)
            } else {
                (0x1d0b, 0xd008, DOT32_OUTLINED)
            };
            bus.put_code(entry, &[adds, beq, 0, 0, 0xe7fa]);
            bus.put_code(helper, &body);
            put_branch(&mut bus, entry + 4, helper, true);
            let cpu = |index, pointer| {
                let mut cpu = Cpu::new(HIGH + 0x40, CODE + entry as u32);
                cpu.set_apsr(0xf800_0000);
                cpu.registers[LR] = 0xabcd;
                cpu.registers[6] = HIGH + 0x103;
                cpu.registers[0] = 0xd780_0000;
                if wide {
                    cpu.registers[1] = u32::MAX;
                    cpu.registers[2] = index;
                    cpu.registers[3] = pointer;
                } else {
                    cpu.registers[1] = index;
                    cpu.registers[2] = pointer;
                }
                cpu
            };
            for (index, pointer, budget, steps) in [
                (12, HIGH + 0x103, 8, 0),
                (12, HIGH + 0x103, 9, 9),
                (12, HIGH + 0x103, 37, 36),
                (12, HIGH + 0x103, 38, 38),
                (12, HIGH + 0xffc, 100, 9),
                (u32::MAX - 3, 0, 7, 2),
            ] {
                compare(|| cpu(index, pointer), bus.clone(), budget, steps);
            }

            // Changing a helper or turning the call into B.W must reject the block.
            let mut altered = bus.clone();
            altered.code[helper / 2 + 5] ^= 1;
            compare(|| cpu(12, HIGH + 0x103), altered, 100, 0);
            put_branch(&mut bus, entry + 4, helper, false);
            compare(|| cpu(12, HIGH + 0x103), bus, 100, 0);
        }
    }
}

fn outlined_predictor_bus(taps: u32) -> TestBus {
    let width = (taps * 4) as u16;
    let mut bus = TestBus::new(&[
        0xf1ba,
        0x0f00 | (taps + 1) as u16,
        0xd326,
        0xf8d6,
        0x8000 | width,
        0x2000,
        0xf1bb,
        0x0f00,
        0xd007,
    ]);
    bus.put_code(
        0x22,
        &[0x2100 | (width - 4), 0x464a, 0x1d0b, 0xd008, 0, 0, 0xe7fa],
    );
    bus.put_code(
        0x3c,
        &[0x9901, 0x4108, 0x4440, 0, 0, 0xd205, 0x6030 | (width << 4)],
    );
    bus.put_code(0x4e, &[0x4606, 0x468a, 0xe7d5]);
    bus.put_code(0x80, &DOT32_OUTLINED);
    bus.put_code(0x90, &PREDICT_RANGE);
    bus.put_code(0xa0, &PREDICT_ADVANCE);
    bus.put_code(0xb0, &[0x4630, 0x4651]);
    put_branch(&mut bus, 0x2a, 0x80, true);
    put_branch(&mut bus, 0x42, 0x90, true);
    put_branch(&mut bus, 0x4a, 0xb0, true);
    put_branch(&mut bus, 0xb4, 0xa0, false);
    bus
}

#[test]
fn outlined_predictor_matches_interpreter_with_aliased_windows_and_spills() {
    for taps in [4, 8, 12] {
        let width = taps * 4;
        let steps = 32 + taps * 9;
        for shift in [0, 5, 31, 33, 256] {
            for (base, coefficients, limit, budget, expected) in [
                (0x120, 0x200, u32::MAX, steps - 1, 0),
                (0x120, 0x200, u32::MAX, steps * 4, steps * 3),
                (0x121, 0x121, u32::MAX, steps * 3 - 1, steps * 2),
                (0x44 - width, 0x200, u32::MAX, steps * 2, steps * 2),
                (0x4c - width, 0x200, u32::MAX, steps, steps),
                (0x50 - width, 0x200, u32::MAX, steps, steps),
                (0x120, 0x200, 0, steps, 0),
                (0x120, 0xfff, u32::MAX, steps, 0),
            ] {
                let mut bus = outlined_predictor_bus(taps);
                bus.put_word(0x44, shift);
                bus.put_word(0x4c, 0x8000_0001);
                bus.put_word(0x50, limit);
                compare(
                    || {
                        let mut cpu = Cpu::new(HIGH + 0x40, CODE);
                        cpu.set_apsr(0xf800_0000);
                        cpu.registers[6] = HIGH + base;
                        cpu.registers[9] = HIGH + coefficients;
                        cpu.registers[10] = taps + 3;
                        cpu.registers[12] = 0x1234;
                        cpu.registers[LR] = 0xabcd;
                        cpu
                    },
                    bus,
                    budget,
                    expected,
                );
            }
        }
    }
}

#[test]
fn outlined_predictor_requires_narrow_mode_and_validated_callees() {
    let mut bus = outlined_predictor_bus(4);
    bus.put_word(0x50, u32::MAX);
    let cpu = |wide| {
        let mut cpu = Cpu::new(HIGH + 0x40, CODE);
        cpu.registers[6] = HIGH + 0x120;
        cpu.registers[9] = HIGH + 0x200;
        cpu.registers[10] = 9;
        cpu.registers[11] = wide;
        cpu
    };
    compare(|| cpu(1), bus.clone(), 200, 0);
    for offset in [0x42, 0x4e, 0x8a, 0x96, 0xa2, 0xb4] {
        let mut altered = bus.clone();
        altered.code[offset / 2] ^= 1;
        compare(|| cpu(0), altered, 200, 0);
    }
    put_branch(&mut bus, 0x42, 0x90, false);
    compare(|| cpu(0), bus, 200, 0);
}

#[test]
fn size_optimized_rice_loop_matches_interpreter() {
    let mut bus = TestBus::new(&FAST_SIZE_OPT);
    bus.put_word(0x44, 0xf);
    bus.put_word(0x48, 4);
    bus.put_word(0x64, u32::MAX);
    let cpu = |valid, output, remaining, bits| {
        let mut cpu = Cpu::new(HIGH + 0x40, CODE);
        cpu.set_apsr(0xf800_0000);
        cpu.registers[0] = HIGH + output;
        cpu.registers[3] = 5;
        cpu.registers[4] = HIGH + 0x401;
        cpu.registers[6] = valid;
        cpu.registers[8] = remaining;
        cpu.registers[10] = bits;
        cpu.registers[11] = HIGH + 0x300;
        cpu
    };
    for (valid, output, remaining, bits, budget, steps) in [
        (16, 0x200, 50, 0xe94c_f000, 32, 0),
        (16, 0x200, 50, 0xe94c_f000, 75, 33),
        (16, 0x200, 50, 0xe94c_f000, 76, 76),
        (12, 0x200, 50, 0xe94c_f000, 42, 0),
        (12, 0x200, 50, 0xe94c_f000, 43, 43),
        (12, 0x44, 50, 0xe94c_f000, 43, 43),  // Mask spill.
        (12, 0x48, 50, 0xe94c_f000, 43, 43),  // Shift spill.
        (12, 0x4c, 50, 0xe94c_f000, 43, 43),  // Next-output spill.
        (12, 0x62, 50, 0xe94c_f000, 43, 43),  // Partial index spill overlap.
        (12, 0x402, 50, 0xe94c_f000, 43, 43), // Refill source overlap.
        (12, 0x200, 1, 0xe94c_f000, 43, 0),
        (16, 0x200, 50, 0, 100, 0),           // Byte refill path.
        (16, 0x300, 50, 0xe94c_f000, 100, 0), // Loop exit.
        (16, 0xfff, 50, 0xe94c_f000, 100, 0),
    ] {
        compare(
            || cpu(valid, output, remaining, bits),
            bus.clone(),
            budget,
            steps,
        );
    }
    bus.code[FAST_SIZE_OPT.len() - 1] ^= 1;
    compare(|| cpu(16, 0x200, 50, 0xe94c_f000), bus, 100, 0);
}
