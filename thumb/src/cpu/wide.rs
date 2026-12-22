use super::{Bus, Cpu, LR, PC, SP, sign_extend};

mod memory;

impl Cpu {
    pub(super) fn wide(
        &mut self,
        bus: &mut impl Bus,
        address: u32,
        first: u16,
        second: u16,
    ) -> Result<(), String> {
        let rn = usize::from(first & 15);
        let rd = usize::from((second >> 8) & 15);
        let rm = usize::from(second & 15);
        if first & 0xf800 == 0xe800 {
            if first & 0xfe00 == 0xea00 {
                let kind = (second >> 4) & 3;
                let amount = shift_amount(second);
                let (operand, carry) = self.shift(self.reg(rm, address), kind, amount, true);
                return self.data_wide(address, first, rd, operand, carry);
            }
            return self.memory_wide(bus, address, first, second);
        }
        if first & 0xf800 == 0xf000 {
            if second & 0x8000 != 0 {
                return self.branch_or_system(address, first, second);
            }
            if first & 0x0200 == 0 {
                let (operand, carry) = self.expanded_immediate(first, second);
                return self.data_wide(address, first, rd, operand, carry);
            }
            return self.plain_immediate(address, first, second);
        }
        if first & 0xfe00 == 0xf800 {
            return self.single_wide(bus, address, first, second);
        }
        if first & 0xff00 == 0xfa00 {
            let lhs = self.reg(rn, address);
            let rhs = self.reg(rm, address);
            let operation = (first >> 4) & 15;
            let mode = (second >> 4) & 15;
            let result = match (operation, mode) {
                (0..=7, 0) => {
                    let (value, carry) = self.shift(lhs, operation >> 1, rhs & 0xff, false);
                    if operation & 1 != 0 {
                        self.logic_flags(value, carry);
                    }
                    value
                }
                (0 | 1 | 4 | 5, 8..=11) if rn == PC => {
                    let value = rhs.rotate_right(u32::from(mode & 3) * 8);
                    match operation {
                        0 => sign_extend(value & 0xffff, 16),
                        1 => value & 0xffff,
                        4 => sign_extend(value & 0xff, 8),
                        _ => value & 0xff,
                    }
                }
                (9, 8) => rhs.swap_bytes(),
                (9, 9) => rhs.rotate_right(16).swap_bytes(),
                (9, 10) => rhs.reverse_bits(),
                (9, 11) => sign_extend(u32::from((rhs as u16).swap_bytes()), 16),
                (11, 8) => rhs.leading_zeros(),
                _ => return Err("unsupported register data operation".into()),
            };
            self.set(rd, result);
            return Ok(());
        }
        if first & 0xff00 == 0xfb00 {
            return self.multiply_divide(address, first, second);
        }
        Err("unsupported 32-bit instruction".into())
    }

    fn expanded_immediate(&self, first: u16, second: u16) -> (u32, bool) {
        let immediate =
            u32::from(((first & 0x400) << 1) | ((second & 0x7000) >> 4) | (second & 0xff));
        let byte = immediate & 0xff;
        if immediate & 0xc00 == 0 {
            let value = match immediate >> 8 {
                0 => byte,
                1 => byte * 0x0001_0001,
                2 => byte * 0x0100_0100,
                _ => byte * 0x0101_0101,
            };
            (value, self.c)
        } else {
            let value = (0x80 | (immediate & 0x7f)).rotate_right(immediate >> 7);
            (value, value >> 31 != 0)
        }
    }

    fn data_wide(
        &mut self,
        address: u32,
        first: u16,
        rd: usize,
        rhs: u32,
        carry: bool,
    ) -> Result<(), String> {
        let operation = (first >> 5) & 15;
        let rn = usize::from(first & 15);
        let lhs = self.reg(rn, address);
        let flags = first & 16 != 0;
        let result = match operation {
            0 => lhs & rhs,
            1 => lhs & !rhs,
            2 if rn == PC => rhs,
            2 => lhs | rhs,
            3 if rn == PC => !rhs,
            3 => lhs | !rhs,
            4 => lhs ^ rhs,
            8 => self.add(lhs, rhs, false, flags),
            10 => self.add(lhs, rhs, self.c, flags),
            11 => self.add(lhs, !rhs, self.c, flags),
            13 => self.add(lhs, !rhs, true, flags),
            14 => self.add(rhs, !lhs, true, flags),
            _ => return Err("unsupported shifted or modified-immediate data operation".into()),
        };
        if flags && operation <= 4 {
            self.logic_flags(result, carry);
        }
        if rd != PC || !flags {
            self.set(rd, result);
        }
        Ok(())
    }

    fn plain_immediate(&mut self, address: u32, first: u16, second: u16) -> Result<(), String> {
        let rd = usize::from((second >> 8) & 15);
        let rn = usize::from(first & 15);
        let immediate =
            u32::from(((first & 0x400) << 1) | ((second & 0x7000) >> 4) | (second & 0xff));
        let lhs = self.reg(rn, address);
        let result = match first & 0xfbf0 {
            0xf200 | 0xf2a0 => {
                let base = if rn == PC { lhs & !3 } else { lhs };
                if first & 0x80 == 0 {
                    base.wrapping_add(immediate)
                } else {
                    base.wrapping_sub(immediate)
                }
            }
            0xf240 => (u32::from(first & 15) << 12) | immediate,
            0xf2c0 => {
                let upper = (u32::from(first & 15) << 12) | immediate;
                (self.reg(rd, address) & 0xffff) | (upper << 16)
            }
            0xf340 | 0xf3c0 => {
                let lsb = shift_amount(second);
                let width = u32::from(second & 31) + 1;
                if lsb + width > 32 {
                    return Err("invalid bitfield extract".into());
                }
                let field = (lhs >> lsb) & low_mask(width);
                if first & 0x80 == 0 {
                    sign_extend(field, width)
                } else {
                    field
                }
            }
            0xf360 => {
                let lsb = shift_amount(second);
                let msb = u32::from(second & 31);
                if msb < lsb {
                    return Err("invalid bitfield insert".into());
                }
                let mask = low_mask(msb - lsb + 1) << lsb;
                let source = if rn == PC { 0 } else { lhs };
                (self.reg(rd, address) & !mask) | ((source << lsb) & mask)
            }
            0xf300 | 0xf320 | 0xf380 | 0xf3a0 => {
                let unsigned = first & 0x80 != 0;
                let bits = u32::from(second & 31) + u32::from(!unsigned);
                let kind = if first & 0x20 == 0 { 0 } else { 2 };
                let amount = shift_amount(second);
                let (shifted, _) = self.shift(lhs, kind, amount, true);
                let value = i64::from(shifted as i32);
                let (minimum, maximum) = if unsigned {
                    (0, (1i64 << bits) - 1)
                } else {
                    (-(1i64 << (bits - 1)), (1i64 << (bits - 1)) - 1)
                };
                let saturated = value.clamp(minimum, maximum);
                self.q |= saturated != value;
                saturated as u32
            }
            _ => return Err("unsupported plain-immediate data operation".into()),
        };
        self.set(rd, result);
        Ok(())
    }

    fn branch_or_system(&mut self, address: u32, first: u16, second: u16) -> Result<(), String> {
        if first == 0xf3bf && second & 0xff00 == 0x8f00 {
            return match (second >> 4) & 15 {
                2 => {
                    self.exclusive = None;
                    Ok(())
                }
                4..=6 => Ok(()), // The interpreted bus is synchronous.
                _ => Err("unsupported barrier instruction".into()),
            };
        }
        if first == 0xf3af && second & 0xfff0 == 0x8000 {
            return Ok(()); // Architectural hints.
        }
        if first == 0xf3ef && second & 0xf000 == 0x8000 {
            let rd = usize::from((second >> 8) & 15);
            let value = self.system_read(second as u8)?;
            self.set(rd, value);
            return Ok(());
        }
        if first & 0xfff0 == 0xf380 && second & 0xf000 == 0x8000 {
            return self.system_write(second as u8, self.reg(usize::from(first & 15), address));
        }
        let pc = self.reg(PC, address);
        let s = u32::from((first >> 10) & 1);
        let j1 = u32::from((second >> 13) & 1);
        let j2 = u32::from((second >> 11) & 1);
        let low = u32::from(second & 0x7ff) << 1;
        match second & 0xd000 {
            0x8000 => {
                let condition = ((first >> 6) & 15) as u8;
                if condition >= 14 {
                    return Err("unsupported system or conditional branch instruction".into());
                }
                if self.condition(condition) {
                    let offset =
                        (s << 20) | (j2 << 19) | (j1 << 18) | (u32::from(first & 0x3f) << 12) | low;
                    self.set(PC, pc.wrapping_add(sign_extend(offset, 21)));
                }
            }
            0x9000 | 0xd000 => {
                let i1 = 1 ^ j1 ^ s;
                let i2 = 1 ^ j2 ^ s;
                let offset =
                    (s << 24) | (i1 << 23) | (i2 << 22) | (u32::from(first & 0x3ff) << 12) | low;
                if second & 0x4000 != 0 {
                    self.set(LR, pc | 1);
                }
                self.set(PC, pc.wrapping_add(sign_extend(offset, 25)));
            }
            _ => return Err("unsupported branch encoding".into()),
        }
        Ok(())
    }

    fn system_read(&self, register: u8) -> Result<u32, String> {
        let privileged = self.exception != 0 || self.control & 1 == 0;
        Ok(match register {
            0 => self.apsr(),
            1 => self.apsr() | self.exception,
            2 => self.apsr(),
            3 => self.apsr() | self.exception,
            5 => self.exception,
            6 => 0,
            7 => self.exception,
            8 if privileged => self.registers[SP],
            9 if privileged => self.psp,
            16 if privileged => self.primask,
            17 | 18 if privileged => self.basepri,
            19 if privileged => self.faultmask,
            20 => self.control,
            8 | 9 | 16..=19 => 0,
            _ => return Err(format!("unsupported special register {register}")),
        })
    }

    fn system_write(&mut self, register: u8, value: u32) -> Result<(), String> {
        if register <= 3 {
            self.set_apsr(value);
            return Ok(());
        }
        if self.exception == 0 && self.control & 1 != 0 {
            return Ok(());
        }
        match register {
            5..=7 => {}
            8 => self.registers[SP] = value & !3,
            9 => self.psp = value & !3,
            16 => self.primask = value & 1,
            17 => self.basepri = value & 0xff,
            18 => {
                let value = value & 0xff;
                if value != 0 && (self.basepri == 0 || self.basepri > value) {
                    self.basepri = value;
                }
            }
            19 => self.faultmask = value & 1,
            20 => {
                let mask = if self.exception == 0 { 3 } else { 1 };
                self.control = (self.control & !mask) | (value & mask);
            }
            _ => return Err(format!("unsupported special register {register}")),
        }
        Ok(())
    }

    fn multiply_divide(&mut self, address: u32, first: u16, second: u16) -> Result<(), String> {
        let rn = usize::from(first & 15);
        let rd = usize::from((second >> 8) & 15);
        let rm = usize::from(second & 15);
        let ra = usize::from(second >> 12);
        let lhs = self.reg(rn, address);
        let rhs = self.reg(rm, address);
        let accumulator = if ra == PC { 0 } else { self.reg(ra, address) };
        let operation = (first >> 4) & 15;
        let result = match (operation, (second >> 4) & 15) {
            (0, 0) => lhs.wrapping_mul(rhs).wrapping_add(accumulator),
            (0, 1) => accumulator.wrapping_sub(lhs.wrapping_mul(rhs)),
            (9, 15) => {
                (lhs as i32)
                    .checked_div(rhs as i32)
                    .unwrap_or(if rhs == 0 { 0 } else { i32::MIN }) as u32
            }
            (11, 15) => {
                if rhs == 48 {
                    self.div48 = true;
                }
                lhs.checked_div(rhs).unwrap_or(0)
            }
            (8 | 10 | 12 | 14, 0) => {
                let product = if operation & 2 == 0 {
                    (i64::from(lhs as i32) * i64::from(rhs as i32)) as u64
                } else {
                    u64::from(lhs) * u64::from(rhs)
                };
                let result = if operation & 4 == 0 {
                    product
                } else {
                    let old =
                        (u64::from(self.reg(rd, address)) << 32) | u64::from(self.reg(ra, address));
                    product.wrapping_add(old)
                };
                self.set(ra, result as u32);
                (result >> 32) as u32
            }
            _ => return Err("unsupported multiply or divide operation".into()),
        };
        self.set(rd, result);
        Ok(())
    }
}

fn shift_amount(second: u16) -> u32 {
    u32::from(((second >> 10) & 0x1c) | ((second >> 6) & 3))
}

fn low_mask(width: u32) -> u32 {
    u32::MAX >> (32 - width)
}
