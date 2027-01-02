//! Exact fusions of hot Thumb loops in the CAL firmware. Recognition depends
//! on instruction encodings, including relative branches, rather than symbols.

use crate::nano_layout::{
    CAL_RX_BASE, HIGHRAM0_START as HIGH, RX_BASE, SYSRAM1_END, compatibility::UNIFIED_CAL_RX_END,
};

use super::{Bus, Cpu, LR, PC, SP, sign_extend};

const RX: std::ops::Range<u32> = RX_BASE..SYSRAM1_END;
const MIRROR: std::ops::Range<u32> = CAL_RX_BASE..UNIFIED_CAL_RX_END;

impl Cpu {
    /// Execute up to `max_steps` guest instructions while CAL runs alone.
    /// The caller accounts for elapsed time and limits the batch to a window
    /// with no asynchronous guest events. A zero return leaves CPU and RAM
    /// unchanged so the caller can take a regular interpreter step.
    pub fn run_cal_block(&mut self, bus: &mut impl Bus, max_steps: u32) -> u32 {
        let pc = self.pc();
        if max_steps < 7
            || self.it != 0
            || self.exclusive.is_some()
            || self.wfi
            || code_end(pc).is_none()
        {
            return 0;
        }
        if let Some((number, priority)) = bus.pending_exception()
            && self.can_take_exception(number, priority)
        {
            return 0;
        }

        // Inspect only ordinary RAM or RX. The HIGHRAM1 mirror is writable,
        // so verify its opcodes on each call and keep fused stores below it.
        let Some(op) = bus.fetch16(pc).ok() else {
            return 0;
        };
        match op {
            0x1d0b if matches_code(bus, pc, &DOT32) => self.cal_dot::<false, false>(bus, max_steps),
            0x1d16 if matches_code(bus, pc, &DOT64) => self.cal_dot::<true, false>(bus, max_steps),
            0x1d0b if matches_outlined_dot::<false>(bus, pc) => {
                self.cal_dot::<false, true>(bus, max_steps)
            }
            0x1d15 if matches_outlined_dot::<true>(bus, pc) => {
                self.cal_dot::<true, true>(bus, max_steps)
            }
            0xf851 if matches_code(bus, pc, &DOT64_O3) => self.cal_dot_o3::<true>(bus, max_steps),
            0xf851 if matches_code(bus, pc, &DOT32_O3) => self.cal_dot_o3::<false>(bus, max_steps),
            0xf1ba if max_steps >= 48 => {
                if self.registers[LR] == 0
                    && let Some(taps) = predictor_size::<false>(bus, pc)
                {
                    self.cal_predict::<false>(bus, max_steps, taps)
                } else if max_steps >= 68
                    && self.registers[11] == 0
                    && let Some(taps) = predictor_size::<true>(bus, pc)
                {
                    self.cal_predict::<true>(bus, max_steps, taps)
                } else {
                    0
                }
            }
            0x4288 if max_steps >= 35 && matches_code(bus, pc, &FAST) => {
                self.cal_fast_samples::<false>(bus, max_steps)
            }
            0x4558 if max_steps >= 33 && matches_code(bus, pc, &FAST_SIZE_OPT) => {
                self.cal_fast_samples::<true>(bus, max_steps)
            }
            0xf1bb
                if max_steps >= 29 && pc >= 0x42 && matches_code(bus, pc - 0x42, &FAST_O3_BODY) =>
            {
                self.cal_fast_samples_o3(bus, max_steps)
            }
            _ => 0,
        }
    }

    fn cal_dot<const WIDE: bool, const OUTLINED: bool>(
        &mut self,
        bus: &mut impl Bus,
        max_steps: u32,
    ) -> u32 {
        let Some(data) = bus.cal_data() else {
            return 0;
        };
        let r = &mut self.registers;
        let (base, index, pointer, sample, coefficient, exit) = match (WIDE, OUTLINED) {
            (false, false) => (5, 1, 2, 3, 6, 0x26),
            (true, false) => (5, 2, 3, 6, 4, 0x24),
            (false, true) => (6, 1, 2, 3, 5, 0x16),
            (true, true) => (6, 2, 3, 5, 4, 0x18),
        };
        let steps = if OUTLINED { 9 } else { 7 };
        let mut count = 0;
        while max_steps - count >= steps && r[index].wrapping_add(4) != 0 {
            let end = r[pointer].wrapping_add(4);
            let address = r[base].wrapping_add(r[index]);
            let (Some(x), Some(y)) = (read_word(data, address), read_word(data, r[pointer])) else {
                break;
            };
            r[sample] = x;
            r[coefficient] = y;
            r[pointer] = end;
            r[index] = r[index].wrapping_sub(4);
            if WIDE {
                let accumulator = (u64::from(r[1]) << 32) | u64::from(r[0]);
                let product = i64::from(x as i32) * i64::from(y as i32);
                let sum = accumulator.wrapping_add(product as u64);
                r[0] = sum as u32;
                r[1] = (sum >> 32) as u32;
            } else {
                r[0] = r[0].wrapping_add(x.wrapping_mul(y));
            }
            if OUTLINED {
                r[LR] = (r[PC] + 8) | 1;
            }
            count += steps;
        }
        let index_value = r[index];
        if index_value.wrapping_add(4) == 0 && max_steps - count >= 2 {
            self.registers[sample] = self.add(index_value, 4, false, true);
            self.registers[PC] += exit;
            self.back_edge = false;
            self.cycles = 1;
            return count + 2;
        }
        if count != 0 {
            self.add(index_value.wrapping_add(4), !4, true, true);
            self.back_edge = true;
            self.cycles = 1;
        }
        count
    }

    fn cal_dot_o3<const WIDE: bool>(&mut self, bus: &mut impl Bus, max_steps: u32) -> u32 {
        let Some(data) = bus.cal_data() else {
            return 0;
        };
        let r = &mut self.registers;
        let (index, pointer, sample, check) = if WIDE { (0, 3, 11, 4) } else { (6, 0, 3, 3) };
        let mut count = 0;
        let mut exited = false;
        while max_steps - count >= 6 {
            let sample_addr = r[1].wrapping_add(r[index].wrapping_shl(2));
            let coeff_addr = r[pointer].wrapping_add(4);
            let (Some(x), Some(y)) = (read_word(data, sample_addr), read_word(data, coeff_addr))
            else {
                break;
            };
            let next_index = r[index].wrapping_sub(1);
            r[sample] = x;
            r[index] = next_index;
            r[pointer] = coeff_addr;
            r[4] = y;
            if WIDE {
                let accumulator = (u64::from(r[5]) << 32) | u64::from(r[6]);
                let product = i64::from(y as i32) * i64::from(x as i32);
                let sum = accumulator.wrapping_add(product as u64);
                r[6] = sum as u32;
                r[5] = (sum >> 32) as u32;
            } else {
                r[5] = r[5].wrapping_add(y.wrapping_mul(x));
            }
            let check_val = next_index.wrapping_add(1);
            r[check] = check_val;
            count += 6;
            if check_val == 0 {
                exited = true;
                break;
            }
        }
        if count != 0 {
            let last_index = self.registers[index];
            self.registers[check] = self.add(last_index, 1, false, true);
            self.back_edge = !exited;
            if exited {
                self.registers[PC] += 0x12;
            }
            self.cycles = 1;
        }
        count
    }

    fn cal_predict<const OUTLINED: bool>(
        &mut self,
        bus: &mut impl Bus,
        max_steps: u32,
        taps: u32,
    ) -> u32 {
        // Eight setup instructions and two for the terminal dot branch.
        // The outlined tail takes 22 instructions, including both calls.
        let steps = if OUTLINED {
            32 + taps * 9
        } else {
            20 + taps * 7
        };
        let (base, coeff) = if OUTLINED { (6, 5) } else { (5, 6) };
        if max_steps < steps || self.registers[10] <= taps {
            return 0;
        }
        let sp = self.reg(SP, 0);
        let Some(data) = bus.cal_data() else {
            return 0;
        };

        let r = &mut self.registers;
        let width = taps * 4;
        let mut count = 0;
        while max_steps - count >= steps && r[10] > taps {
            let address = r[base];
            let shift_address = sp.wrapping_add(4);
            let Some(shift) = read_word(data, shift_address) else {
                break;
            };
            let (Some(samples), Some(coefficients)) = (
                ram_window(data, address, width as usize + 4),
                ram_window(data, r[9], width as usize),
            ) else {
                break;
            };
            let mut sum = 0u32;
            let mut coefficient = 0;
            // LDR reads the history backwards, while LDM walks coefficients
            // forwards and advances r2 by four bytes each time.
            for (x, y) in samples[..width as usize]
                .rchunks_exact(4)
                .zip(coefficients.chunks_exact(4))
            {
                coefficient = word(y);
                sum = sum.wrapping_add(word(x).wrapping_mul(coefficient));
            }
            let residual = word(&samples[width as usize..]);
            let prediction = ((sum as i32) >> (shift & 0xff).min(31)) as u32;
            let value = prediction.wrapping_add(residual);
            let (bias, limit) = if OUTLINED {
                // The range-check helper reads these before the sample store.
                let (Some(bias), Some(limit)) = (
                    read_word(data, sp.wrapping_add(0x0c)),
                    read_word(data, sp.wrapping_add(0x10)),
                ) else {
                    break;
                };
                (bias, limit)
            } else {
                (r[11], r[12])
            };
            if value.wrapping_add(bias) >= limit || !writable_window(address.wrapping_add(width), 4)
            {
                break;
            }

            write_word(data, address.wrapping_add(width), value);
            r[base] = address.wrapping_add(4);
            r[coeff] = coefficient;
            if OUTLINED {
                r[0] = r[base];
                r[1] = r[10] - 1;
                r[2] = limit;
                r[LR] = (r[PC] + 0x4e) | 1;
            } else {
                r[0] = value;
                r[1] = value.wrapping_add(bias);
                r[2] = r[9].wrapping_add(width);
            }
            r[3] = 0;
            r[8] = residual;
            r[10] -= 1;
            count += steps;
        }
        if count != 0 {
            if OUTLINED {
                self.add(self.registers[10] + 1, !1, true, true);
            } else {
                self.add(self.registers[base].wrapping_sub(4), 4, false, true);
            }
            self.back_edge = true;
            self.cycles = 1;
        }
        count
    }

    fn cal_fast_samples<const SIZE_OPT: bool>(
        &mut self,
        bus: &mut impl Bus,
        max_steps: u32,
    ) -> u32 {
        let sp = self.reg(SP, 0);
        let Some(data) = bus.cal_data() else {
            return 0;
        };
        // Keep stack operations in guest order because the output may
        // overlap spills. Only ordinary writable RAM is eligible.
        let (end, valid_reg, input, bits_reg, zeros_reg, valid_copy) = if SIZE_OPT {
            (11, 6, 4, 10, 9, 1)
        } else {
            (1, 4, 6, 9, 10, 5)
        };
        let (stack_size, out_slot, shift_slot, mask_slot, index_slot, base_steps) = if SIZE_OPT {
            (0x28, 0x0c, 0x08, 0x04, 0x24, 33)
        } else {
            (0x30, 0x18, 0x10, 0x0c, 0x2c, 35)
        };
        if !ram_contains(data, sp, stack_size) || !writable_window(sp, stack_size as u32) {
            return 0;
        }

        let r = &mut self.registers;
        let mut count = 0;
        let mut last_index = 0;
        while r[0] != r[end] {
            let refill = r[valid_reg] < 16;
            // The size-optimized layout has a 13-instruction header and a
            // 20-instruction tail. A halfword refill adds ten in either layout.
            let steps = base_steps + if refill { 10 } else { 0 };
            if max_steps - count < steps
                || !ram_contains(data, r[0], 4)
                || !writable_window(r[0], 4)
            {
                break;
            }
            let (bits, valid) = if refill {
                if r[8] <= 1 {
                    break;
                }
                let Some([a, b]) = ram_window(data, r[input], 2) else {
                    break;
                };
                let next = u32::from(u16::from_be_bytes([*a, *b]));
                (
                    r[bits_reg] | (next << (16 - r[valid_reg])),
                    r[valid_reg] | 16,
                )
            } else {
                (r[bits_reg], r[valid_reg])
            };
            let zeros = bits.leading_zeros();
            let consumed = r[3].wrapping_add(zeros);
            // Leave the guest's byte refill and error paths to the decoder.
            if valid < consumed {
                break;
            }

            if refill {
                r[input] = r[input].wrapping_add(2);
                r[8] -= 2;
            }
            write_word(data, sp + out_slot, r[0].wrapping_add(4));
            r[valid_copy] = valid;
            if SIZE_OPT {
                r[5] = r[8];
            } else {
                write_word(data, sp + 0x14, r[8]);
            }

            let shift = read_word(data, sp + shift_slot).unwrap() & 0xff;
            let mask = read_word(data, sp + mask_slot).unwrap();
            let unary = zeros.checked_shl(shift).unwrap_or(0);
            let low = (bits >> (consumed.wrapping_neg() & 31)) & mask;
            let code = unary | low;
            r[valid_reg] = valid.wrapping_sub(consumed);
            r[12] = code;
            if !SIZE_OPT {
                r[1] = read_word(data, sp + 0x08).unwrap();
            }
            r[2] = (code & 1).wrapping_neg() ^ (code >> 1);
            write_word(data, r[0], r[2]);
            r[bits_reg] = bits << (consumed & 31);
            r[zeros_reg] = zeros;
            r[LR] = consumed;
            last_index = read_word(data, sp + index_slot).unwrap();
            write_word(data, sp + index_slot, last_index.wrapping_add(1));
            r[0] = read_word(data, sp + out_slot).unwrap();
            count += steps;
        }
        if count != 0 {
            self.add(last_index, 1, false, true);
            self.back_edge = true;
            self.cycles = 1;
        }
        count
    }

    fn cal_fast_samples_o3(&mut self, bus: &mut impl Bus, max_steps: u32) -> u32 {
        let sp = self.reg(SP, 0);
        let Some(data) = bus.cal_data() else {
            return 0;
        };
        if !ram_contains(data, sp, 0x24) || !writable_window(sp, 0x24) {
            return 0;
        }

        let r = &mut self.registers;
        let mut count = 0;
        let mut last_out = 0;
        let mut last_end = 0;
        let mut exited = false;
        while max_steps - count >= 29 {
            let refill = r[11] <= 15;
            let steps = if refill { 39 } else { 29 };
            if max_steps - count < steps
                || !ram_contains(data, r[5], 4)
                || !writable_window(r[5], 4)
            {
                break;
            }
            let (next_bits, next_valid, next_rem, next_lr) = if refill {
                if r[12] <= 1 {
                    break;
                }
                let Some([a, b]) = ram_window(data, r[LR], 2) else {
                    break;
                };
                let loaded = u32::from(u16::from_be_bytes([*a, *b]));
                (
                    r[4] | (loaded << (16 - r[11])),
                    r[11] | 16,
                    r[12].wrapping_sub(2),
                    r[LR].wrapping_add(2),
                )
            } else {
                (r[4], r[11], r[12], r[LR])
            };
            let quotient = next_bits.leading_zeros();
            let total = r[1].wrapping_add(quotient);
            if total > next_valid {
                break;
            }

            write_word(data, sp.wrapping_add(0x20), next_rem);
            let shift = read_word(data, sp.wrapping_add(0x1c)).unwrap();
            let next_out = r[5].wrapping_add(4);
            let mask = read_word(data, sp.wrapping_add(0x18)).unwrap();
            let valid_after = next_valid.wrapping_sub(total);
            let count_after = r[8].wrapping_add(1);
            let q_shifted = match shift & 0xff {
                n if n < 32 => quotient << n,
                _ => 0,
            };
            let rem = (next_bits >> (0u32.wrapping_sub(total) & 31)) & mask;
            let unsigned = q_shifted | rem;
            let sign = 0u32.wrapping_sub(unsigned & 1);
            let signed = sign ^ (unsigned >> 1);
            write_word(data, r[5], signed);
            let bits_after = next_bits << (total & 31);
            let end_out = read_word(data, sp.wrapping_add(0x14)).unwrap();
            let rem_reloaded = read_word(data, sp.wrapping_add(0x20)).unwrap();

            r[2] = end_out;
            r[3] = total;
            r[4] = bits_after;
            r[5] = next_out;
            r[6] = sign;
            r[8] = count_after;
            r[10] = mask;
            r[11] = valid_after;
            r[12] = rem_reloaded;
            r[LR] = next_lr;
            last_out = next_out;
            last_end = end_out;
            count += steps;
            if next_out == end_out {
                exited = true;
                break;
            }
        }
        if count != 0 {
            self.add(last_out, !last_end, true, true);
            self.back_edge = false;
            if exited {
                self.registers[PC] += 0x82;
            }
            self.cycles = 1;
        }
        count
    }
}

fn ram_contains(data: &[u8], address: u32, size: usize) -> bool {
    let offset = address.wrapping_sub(HIGH) as usize;
    offset <= data.len().saturating_sub(size) && data.len() >= size
}

fn read_word(data: &[u8], address: u32) -> Option<u32> {
    Some(word(ram_window(data, address, 4)?))
}

fn ram_window(data: &[u8], address: u32, size: usize) -> Option<&[u8]> {
    let offset = address.wrapping_sub(HIGH) as usize;
    data.get(offset..)?.get(..size)
}

#[inline]
fn word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes.try_into().unwrap())
}

fn write_word(data: &mut [u8], address: u32, value: u32) {
    let offset = (address - HIGH) as usize;
    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn writable_window(address: u32, size: u32) -> bool {
    address >= HIGH && address <= MIRROR.start - size
}

fn code_end(pc: u32) -> Option<u32> {
    if RX.contains(&pc) {
        Some(RX.end)
    } else if MIRROR.contains(&pc) {
        Some(MIRROR.end)
    } else {
        None
    }
}

fn matches_code(bus: &mut impl Bus, pc: u32, code: &[u16]) -> bool {
    code_end(pc).is_some_and(|end| pc + 2 * code.len() as u32 <= end)
        && code
            .iter()
            .enumerate()
            .all(|(i, &expected)| bus.fetch16(pc + i as u32 * 2).ok() == Some(expected))
}

fn predictor_size<const OUTLINED: bool>(bus: &mut impl Bus, pc: u32) -> Option<u32> {
    if code_end(pc).is_none_or(|end| pc + 2 >= end) {
        return None;
    }
    let taps = match bus.fetch16(pc + 2).ok()? {
        0x0f05 => 4,
        0x0f09 => 8,
        0x0f0d => 12,
        _ => return None,
    };
    let width = (taps * 4) as u16;
    if OUTLINED {
        return matches_outlined_predictor(bus, pc, width, taps).then_some(taps);
    }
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
    let setup = [0x2100 | (width - 4), 0x464a];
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
    (matches_code(bus, pc, &head)
        && matches_code(bus, pc + 0x28, &setup)
        && matches_code(bus, pc + 0x2c, &DOT32)
        && matches_code(bus, pc + 0x52, &tail))
    .then_some(taps)
}

// Check the complete Thumb BL or B.W encoding, then decode its signed
// displacement relative to the instruction's biased PC.
fn direct_branch_target(bus: &mut impl Bus, pc: u32, link: bool) -> Option<u32> {
    if code_end(pc).is_none_or(|end| pc + 4 > end) {
        return None;
    }
    let first = u32::from(bus.fetch16(pc).ok()?);
    let second = u32::from(bus.fetch16(pc + 2).ok()?);
    let branch = if link { 0xd000 } else { 0x9000 };
    if first & 0xf800 != 0xf000 || second & 0xd000 != branch {
        return None;
    }
    let s = (first >> 10) & 1;
    let i1 = 1 ^ ((second >> 13) & 1) ^ s;
    let i2 = 1 ^ ((second >> 11) & 1) ^ s;
    let offset =
        (s << 24) | (i1 << 23) | (i2 << 22) | ((first & 0x3ff) << 12) | ((second & 0x7ff) << 1);
    Some((pc + 4).wrapping_add(sign_extend(offset, 25)))
}

fn matches_call(bus: &mut impl Bus, pc: u32, body: &[u16]) -> bool {
    direct_branch_target(bus, pc, true).is_some_and(|target| matches_code(bus, target, body))
}

fn matches_outlined_dot<const WIDE: bool>(bus: &mut impl Bus, pc: u32) -> bool {
    let (entry, body) = if WIDE {
        ([0x1d15, 0xd009], &DOT64_OUTLINED)
    } else {
        ([0x1d0b, 0xd008], &DOT32_OUTLINED)
    };
    matches_code(bus, pc, &entry)
        && matches_code(bus, pc + 8, &[0xe7fa])
        && matches_call(bus, pc + 4, body)
}

fn matches_outlined_predictor(bus: &mut impl Bus, pc: u32, width: u16, taps: u32) -> bool {
    let head = [
        0xf1ba,
        0x0f00 | (taps + 1) as u16,
        0xd326,
        0xf8d6,
        0x8000 | width,
        0x2000,
        0xf1bb,
        0x0f00,
        0xd007,
    ];
    let setup = [0x2100 | (width - 4), 0x464a];
    let store = [0xd205, 0x6030 | (width << 4)];
    // r11 == 0 selects the narrow setup and dot helper. Verify all
    // instructions on that path, including the tail call's destination.
    matches_code(bus, pc, &head)
        && matches_code(bus, pc + 0x22, &setup)
        && matches_outlined_dot::<false>(bus, pc + 0x26)
        && matches_code(bus, pc + 0x3c, &[0x9901, 0x4108, 0x4440])
        && matches_call(bus, pc + 0x42, &PREDICT_RANGE)
        && matches_code(bus, pc + 0x46, &store)
        && matches_code(bus, pc + 0x4e, &[0x4606, 0x468a, 0xe7d5])
        && direct_branch_target(bus, pc + 0x4a, true).is_some_and(|target| {
            matches_code(bus, target, &[0x4630, 0x4651])
                && direct_branch_target(bus, target + 4, false)
                    .is_some_and(|advance| matches_code(bus, advance, &PREDICT_ADVANCE))
        })
}

const DOT32_OUTLINED: [u16; 6] = [0x5873, 0x3904, 0xca20, 0xfb05, 0x0003, 0x4770];
const DOT64_OUTLINED: [u16; 6] = [0x58b5, 0x3a04, 0xcb10, 0xfbc4, 0x0105, 0x4770];
const PREDICT_RANGE: [u16; 5] = [0x9903, 0x9a04, 0x4401, 0x4291, 0x4770];
const PREDICT_ADVANCE: [u16; 4] = [0xb111, 0x3004, 0x3901, 0x4770];

// ADDS, BEQ, LDR, SUBS, LDM, MLA/SMLAL, B back to ADDS.
const DOT32: [u16; 8] = [
    0x1d0b, 0xd010, 0x586b, 0x3904, 0xca40, 0xfb06, 0x0003, 0xe7f7,
];
const DOT64: [u16; 8] = [
    0x1d16, 0xd00f, 0x58ae, 0x3a04, 0xcb10, 0xfbc4, 0x0106, 0xe7f7,
];
// opt-level=3 LPC inner loops: LDR.W, SUBS, LDR [ptr, #4]!, SMLAL/MLA, ADDS, BNE.
const DOT64_O3: [u16; 9] = [
    0xf851, 0xb020, 0x3801, 0xf853, 0x4f04, 0xfbc4, 0x650b, 0x1c44, 0xd1f6,
];
const DOT32_O3: [u16; 9] = [
    0xf851, 0x3026, 0x3e01, 0xf850, 0x4f04, 0xfb04, 0x5503, 0x1c73, 0xd1f6,
];

// From the output limit comparison to the back edge, including the two
// refill paths. Their branch displacements are part of the signature.
const FAST: [u16; 84] = [
    0x4288, 0xf000, 0x808d, 0x2c10, 0xd210, 0xf1b8, 0x0f01, 0xd952, 0xf836, 0x2b02, 0xf1c4, 0x0110,
    0xf044, 0x0410, 0xf1a8, 0x0802, 0xba12, 0x0c12, 0xfa02, 0xf101, 0xea49, 0x0901, 0x1d01, 0xf1c4,
    0x0c18, 0x9106, 0x4625, 0x4621, 0xf8cd, 0x8014, 0xfab9, 0xfa89, 0xeb03, 0x0e0a, 0x4571, 0xd210,
    0x2917, 0xd82d, 0xf1b8, 0x0f00, 0xd02c, 0xf816, 0x2b01, 0x3108, 0xf1a8, 0x0801, 0xfa02, 0xf20c,
    0xea49, 0x0902, 0xf1ac, 0x0c08, 0xe7e8, 0x9a04, 0x9c03, 0xfa0a, 0xfc02, 0xf1ce, 0x0200, 0xf002,
    0x021f, 0xfa29, 0xf202, 0x4022, 0xeba1, 0x040e, 0xea4c, 0x0c02, 0x9902, 0xf00c, 0x0201, 0x4252,
    0xea82, 0x025c, 0x6002, 0xf00e, 0x001f, 0xfa09, 0xf900, 0x980b, 0x3001, 0x900b, 0x9806, 0xe7ab,
];
// Size-optimized Rice loop with the remaining-input count copied into r5.
const FAST_SIZE_OPT: [u16; 81] = [
    0x4558, 0xf000, 0x808b, 0x2e10, 0xd210, 0xf1b8, 0x0f01, 0xd94e, 0xf834, 0x2b02, 0xf1c6, 0x0110,
    0xf046, 0x0610, 0xf1a8, 0x0802, 0xba12, 0x0c12, 0xfa02, 0xf101, 0xea4a, 0x0a01, 0x1d01, 0xf1c6,
    0x0c18, 0x9103, 0x4645, 0x4631, 0xfaba, 0xf98a, 0xeb03, 0x0e09, 0x4571, 0xd210, 0x2917, 0xd82c,
    0xf1b8, 0x0f00, 0xd02b, 0xf814, 0x2b01, 0x3108, 0xf1a8, 0x0801, 0xfa02, 0xf20c, 0xea4a, 0x0a02,
    0xf1ac, 0x0c08, 0xe7e8, 0x9a02, 0x9e01, 0xfa09, 0xfc02, 0xf1ce, 0x0200, 0xf002, 0x021f, 0xfa2a,
    0xf202, 0x4032, 0xeba1, 0x060e, 0xea4c, 0x0c02, 0xf00c, 0x0201, 0x4252, 0xea82, 0x025c, 0x6002,
    0xf00e, 0x001f, 0xfa0a, 0xfa00, 0x9809, 0x3001, 0x9009, 0x9803, 0xe7ae,
];

// opt-level=3 fast_samples Rice loop (pc - 0x42..pc + 0x34, entry at pc = +0x42).
const FAST_O3_BODY: [u16; 59] = [
    0x9e07, 0xf105, 0x0c04, 0xf8dd, 0xa018, 0xebab, 0x0b03, 0xf108, 0x0801, 0x40b2, 0x425e, 0xf006,
    0x061f, 0xfa24, 0xf606, 0xea06, 0x060a, 0x4332, 0xf002, 0x0601, 0x4276, 0xea86, 0x0252, 0x602a,
    0xf003, 0x021f, 0x4665, 0x4094, 0x9a05, 0x4594, 0xf8dd, 0xc020, 0xd040, 0xf1bb, 0x0f0f, 0xd80f,
    0xf1bc, 0x0f01, 0xd93a, 0xf83e, 0x3b02, 0xf1cb, 0x0210, 0xf04b, 0x0b10, 0xf1ac, 0x0c02, 0xba1b,
    0x0c1b, 0xfa03, 0xf202, 0x4314, 0xfab4, 0xf284, 0xf8cd, 0xc020, 0x188b, 0x455b, 0xd9c4,
];

#[cfg(test)]
mod tests;
