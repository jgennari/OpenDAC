//! Exact fusions of hot Thumb loops in the CAL firmware. Recognition depends
//! on instruction encodings, including relative branches, rather than symbols.

use crate::nano_layout::{CAL_RX_BASE, HIGHRAM0_START as HIGH, RX_BASE, SYSRAM1_END, Target};

use super::{Bus, Cpu, LR, PC, SP};

const RX: std::ops::Range<u32> = RX_BASE..SYSRAM1_END;
const MIRROR: std::ops::Range<u32> = CAL_RX_BASE..Target::Hardware.cal_rx_end();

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
            0x1d0b if matches_code(bus, pc, &DOT32) => self.cal_dot::<false>(bus, max_steps),
            0x1d16 if matches_code(bus, pc, &DOT64) => self.cal_dot::<true>(bus, max_steps),
            0xf1ba if max_steps >= 48 && self.registers[LR] == 0 => {
                let Some(taps) = predictor_size(bus, pc) else {
                    return 0;
                };
                self.cal_predict(bus, max_steps, taps)
            }
            0x4288 if max_steps >= 35 && matches_code(bus, pc, &FAST) => {
                self.cal_fast_samples(bus, max_steps)
            }
            _ => 0,
        }
    }

    fn cal_dot<const WIDE: bool>(&mut self, bus: &mut impl Bus, max_steps: u32) -> u32 {
        let Some(data) = bus.cal_data() else {
            return 0;
        };
        let r = &mut self.registers;
        let (index, pointer, sample, coefficient) = if WIDE { (2, 3, 6, 4) } else { (1, 2, 3, 6) };
        let mut count = 0;
        while max_steps - count >= 7 && r[index].wrapping_add(4) != 0 {
            let end = r[pointer].wrapping_add(4);
            let address = r[5].wrapping_add(r[index]);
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
            count += 7;
        }
        let index_value = r[index];
        if index_value.wrapping_add(4) == 0 && max_steps - count >= 2 {
            self.registers[sample] = self.add(index_value, 4, false, true);
            self.registers[PC] += if WIDE { 0x24 } else { 0x26 };
            self.cycles = 1;
            return count + 2;
        }
        if count != 0 {
            self.add(index_value.wrapping_add(4), !4, true, true);
            self.cycles = 1;
        }
        count
    }

    fn cal_predict(&mut self, bus: &mut impl Bus, max_steps: u32, taps: u32) -> u32 {
        // Eight setup instructions, two for the last (taken) dot-product
        // branch, and ten to shift, check, store and advance the window.
        let steps = 20 + taps * 7;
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
            let address = r[5];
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
            let biased = value.wrapping_add(r[11]);
            if biased >= r[12] || !writable_window(address.wrapping_add(width), 4) {
                break;
            }

            write_word(data, address.wrapping_add(width), value);
            r[0] = value;
            r[1] = biased;
            r[2] = r[9].wrapping_add(width);
            r[3] = 0;
            r[5] = address.wrapping_add(4);
            r[6] = coefficient;
            r[8] = residual;
            r[10] -= 1;
            count += steps;
        }
        if count != 0 {
            let previous = r[5].wrapping_sub(4);
            self.add(previous, 4, false, true);
            self.cycles = 1;
        }
        count
    }

    fn cal_fast_samples(&mut self, bus: &mut impl Bus, max_steps: u32) -> u32 {
        let sp = self.reg(SP, 0);
        let Some(data) = bus.cal_data() else {
            return 0;
        };
        // Validate the stack region once. Keep individual operations in the
        // guest's order because the output may alias other HIGHRAM addresses.
        if !ram_contains(data, sp, 0x30) || !writable_window(sp, 0x30) {
            return 0;
        }

        let r = &mut self.registers;
        let mut count = 0;
        let mut last_index = 0;
        while r[0] != r[1] {
            let refill = r[4] < 16;
            // Four loop header instructions, ten to prepare the
            // next codeword, and twenty-one to consume it and branch.
            // Loading another halfword adds ten instructions.
            let steps = if refill { 45 } else { 35 };
            if max_steps - count < steps
                || (!ram_contains(data, r[0], 4) || !writable_window(r[0], 4))
            {
                break;
            }
            let (bits, valid) = if refill {
                if r[8] <= 1 {
                    break;
                }
                let Some([a, b]) = ram_window(data, r[6], 2) else {
                    break;
                };
                let next = u32::from(u16::from_be_bytes([*a, *b]));
                (r[9] | (next << (16 - r[4])), r[4] | 16)
            } else {
                (r[9], r[4])
            };
            let zeros = bits.leading_zeros();
            let consumed = r[3].wrapping_add(zeros);
            // Leave the guest's byte refill and error paths to the decoder.
            if valid < consumed {
                break;
            }

            if refill {
                r[6] = r[6].wrapping_add(2);
                r[8] -= 2;
            }
            write_word(data, sp + 0x18, r[0].wrapping_add(4));
            r[5] = valid;
            write_word(data, sp + 0x14, r[8]);

            let shift = read_word(data, sp + 0x10).unwrap() & 0xff;
            let mask = read_word(data, sp + 0x0c).unwrap();
            let unary = zeros.checked_shl(shift).unwrap_or(0);
            let low = (bits >> (consumed.wrapping_neg() & 31)) & mask;
            let code = unary | low;
            r[4] = valid.wrapping_sub(consumed);
            r[12] = code;
            r[1] = read_word(data, sp + 0x08).unwrap();
            r[2] = (code & 1).wrapping_neg() ^ (code >> 1);
            write_word(data, r[0], r[2]);
            r[9] = bits << (consumed & 31);
            r[10] = zeros;
            r[LR] = consumed;
            last_index = read_word(data, sp + 0x2c).unwrap();
            write_word(data, sp + 0x2c, last_index.wrapping_add(1));
            r[0] = read_word(data, sp + 0x18).unwrap();
            count += steps;
        }
        if count != 0 {
            self.add(last_index, 1, false, true);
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

fn predictor_size(bus: &mut impl Bus, pc: u32) -> Option<u32> {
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

// ADDS, BEQ, LDR, SUBS, LDM, MLA/SMLAL, B back to ADDS.
const DOT32: [u16; 8] = [
    0x1d0b, 0xd010, 0x586b, 0x3904, 0xca40, 0xfb06, 0x0003, 0xe7f7,
];
const DOT64: [u16; 8] = [
    0x1d16, 0xd00f, 0x58ae, 0x3a04, 0xcb10, 0xfbc4, 0x0106, 0xe7f7,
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

#[cfg(test)]
mod tests;
