use super::{Access, Bus, Cpu, LR, Multiple, PC, SP, sign_extend};

impl Cpu {
    pub(super) fn narrow(
        &mut self,
        bus: &mut impl Bus,
        address: u32,
        op: u16,
        in_it: bool,
    ) -> Result<(), String> {
        let low = usize::from(op & 7);
        let middle = usize::from((op >> 3) & 7);
        let high = usize::from((op >> 6) & 7);
        let rd8 = usize::from((op >> 8) & 7);
        let imm8 = u32::from(op & 0xff);
        let a = self.registers[low];
        let b = self.registers[middle];
        let flags = !in_it;
        match op >> 11 {
            0..=2 => {
                let (value, carry) = self.shift(b, op >> 11, u32::from((op >> 6) & 31), true);
                self.registers[low] = value;
                if flags {
                    self.logic_flags(value, carry);
                }
            }
            3 => {
                let operand = if op & 0x400 != 0 {
                    high as u32
                } else {
                    self.registers[high]
                };
                let subtract = op & 0x200 != 0;
                let value = self.add(
                    b,
                    if subtract { !operand } else { operand },
                    subtract,
                    flags,
                );
                self.registers[low] = value;
            }
            4 => {
                if flags {
                    self.nz(imm8);
                }
                self.registers[rd8] = imm8;
            }
            5 => {
                self.add(self.registers[rd8], !imm8, true, true);
            }
            6 => self.registers[rd8] = self.add(self.registers[rd8], imm8, false, flags),
            7 => self.registers[rd8] = self.add(self.registers[rd8], !imm8, true, flags),
            8 if op & 0x400 == 0 => {
                let operation = (op >> 6) & 15;
                let value = match operation {
                    0 => a & b,
                    1 => a ^ b,
                    2 | 3 | 4 | 7 => {
                        let kind = if operation == 7 { 3 } else { operation - 2 };
                        let (value, carry) = self.shift(a, kind, b & 0xff, false);
                        if flags {
                            self.logic_flags(value, carry);
                        }
                        self.registers[low] = value;
                        return Ok(());
                    }
                    5 => self.add(a, b, self.c, flags),
                    6 => self.add(a, !b, self.c, flags),
                    8 => {
                        self.nz(a & b);
                        return Ok(());
                    }
                    9 => self.add(0, !b, true, flags),
                    10 | 11 => {
                        let subtract = operation == 10;
                        self.add(a, if subtract { !b } else { b }, subtract, true);
                        return Ok(());
                    }
                    12 => a | b,
                    13 => a.wrapping_mul(b),
                    14 => a & !b,
                    _ => !b,
                };
                if flags {
                    self.nz(value);
                }
                self.registers[low] = value;
            }
            8 => {
                let rd = usize::from((op & 7) | ((op >> 4) & 8));
                let rm = usize::from((op >> 3) & 15);
                let lhs = self.reg(rd, address);
                let rhs = self.reg(rm, address);
                match (op >> 8) & 3 {
                    0 => self.set(rd, lhs.wrapping_add(rhs)),
                    1 => {
                        self.add(lhs, !rhs, true, true);
                    }
                    2 => self.set(rd, rhs),
                    _ => {
                        if op & 0x80 != 0 {
                            self.set(LR, address.wrapping_add(2) | 1);
                        }
                        self.exchange(bus, rhs)?;
                    }
                }
            }
            9 => {
                let location = (self.reg(PC, address) & !3).wrapping_add(imm8 * 4);
                self.low_transfer(bus, Access::new(true, 4), rd8, location)?;
            }
            10 | 11 => {
                let location = b.wrapping_add(self.registers[high]);
                let access = match (op >> 9) & 7 {
                    0 => Access::new(false, 4),
                    1 => Access::new(false, 2),
                    2 => Access::new(false, 1),
                    3 => Access::signed(1),
                    4 => Access::new(true, 4),
                    5 => Access::new(true, 2),
                    6 => Access::new(true, 1),
                    _ => Access::signed(2),
                };
                self.low_transfer(bus, access, low, location)?;
            }
            12 | 13 => self.narrow_immediate_transfer::<4>(bus, op, low, b)?,
            14 | 15 => self.narrow_immediate_transfer::<1>(bus, op, low, b)?,
            16 | 17 => self.narrow_immediate_transfer::<2>(bus, op, low, b)?,
            18 | 19 => {
                let location = self.reg(SP, address).wrapping_add(imm8 * 4);
                self.low_transfer(bus, Access::new(op & 0x800 != 0, 4), rd8, location)?;
            }
            20 | 21 => {
                let base = if op & 0x800 != 0 {
                    self.reg(SP, address)
                } else {
                    self.reg(PC, address) & !3
                };
                self.registers[rd8] = base.wrapping_add(imm8 * 4);
            }
            22 | 23 => self.misc_narrow(bus, address, op, low, middle)?,
            24 | 25 => {
                let load = op & 0x800 != 0;
                self.multiple(
                    bus,
                    address,
                    rd8,
                    imm8 as u16,
                    Multiple {
                        load,
                        descending: false,
                        writeback: !load || imm8 & (1 << rd8) == 0,
                    },
                )?;
            }
            26 | 27 => {
                let condition = ((op >> 8) & 15) as u8;
                match condition {
                    14 => return Err("undefined instruction".into()),
                    15 => self.exception_entry(bus, 11)?,
                    _ if self.condition(condition) => {
                        self.set(
                            PC,
                            self.reg(PC, address)
                                .wrapping_add(sign_extend(imm8 << 1, 9)),
                        );
                    }
                    _ => {}
                }
            }
            28 => self.set(
                PC,
                self.reg(PC, address)
                    .wrapping_add(sign_extend(u32::from(op & 0x7ff) << 1, 12)),
            ),
            _ => return Err("unsupported 16-bit instruction".into()),
        }
        Ok(())
    }

    #[inline(always)]
    fn narrow_immediate_transfer<const SIZE: u32>(
        &mut self,
        bus: &mut impl Bus,
        op: u16,
        register: usize,
        base: u32,
    ) -> Result<(), String> {
        let location = base.wrapping_add(u32::from((op >> 6) & 31) * SIZE);
        self.low_transfer(bus, Access::new(op & 0x800 != 0, SIZE), register, location)
    }

    #[inline(always)]
    fn low_transfer(
        &mut self,
        bus: &mut impl Bus,
        access: Access,
        register: usize,
        location: u32,
    ) -> Result<(), String> {
        if access.load {
            self.registers[register] = access.read(bus, location)?;
            Ok(())
        } else {
            self.store(bus, location, access.size, self.registers[register])
        }
    }

    fn misc_narrow(
        &mut self,
        bus: &mut impl Bus,
        address: u32,
        op: u16,
        low: usize,
        middle: usize,
    ) -> Result<(), String> {
        let value = self.registers[middle];
        match op {
            0xb000..=0xb0ff => {
                let offset = u32::from(op & 0x7f) * 4;
                let sp = self.reg(SP, address);
                self.set(
                    SP,
                    if op & 0x80 == 0 {
                        sp.wrapping_add(offset)
                    } else {
                        sp.wrapping_sub(offset)
                    },
                );
            }
            _ if op & 0xf500 == 0xb100 => {
                if (self.registers[low] != 0) == (op & 0x800 != 0) {
                    let offset = u32::from(((op >> 3) & 0x1f) | ((op >> 4) & 0x20)) * 2;
                    self.set(PC, self.reg(PC, address).wrapping_add(offset));
                }
            }
            0xb200..=0xb2ff => self.set(
                low,
                match (op >> 6) & 3 {
                    0 => sign_extend(value & 0xffff, 16),
                    1 => sign_extend(value & 0xff, 8),
                    2 => value & 0xffff,
                    _ => value & 0xff,
                },
            ),
            0xb400..=0xb5ff | 0xbc00..=0xbdff => {
                let load = op & 0x800 != 0;
                let extra = if load { PC } else { LR };
                let list = (op & 0xff) | (((op >> 8) & 1) << extra);
                self.multiple(
                    bus,
                    address,
                    SP,
                    list,
                    Multiple {
                        load,
                        descending: !load,
                        writeback: true,
                    },
                )?;
            }
            _ if op & 0xffe8 == 0xb660 => {
                if self.exception != 0 || self.control & 1 == 0 {
                    let disable = u32::from(op & 0x10 != 0);
                    if op & 2 != 0 {
                        self.primask = disable;
                    }
                    if op & 1 != 0 {
                        self.faultmask = disable;
                    }
                }
            }
            0xba00..=0xbaff => self.set(
                low,
                match (op >> 6) & 3 {
                    0 => value.swap_bytes(),
                    1 => value.rotate_right(16).swap_bytes(),
                    3 => sign_extend(u32::from((value as u16).swap_bytes()), 16),
                    _ => return Err("reserved byte-reversal instruction".into()),
                },
            ),
            0xbe00..=0xbeff => return Err(format!("breakpoint {}", op & 0xff)),
            0xbf30 => {
                self.wfi = true;
                bus.wait_for_interrupt();
            }
            0xbf00..=0xbfff if op & 15 != 0 => self.it = op as u8,
            0xbf00..=0xbfff => {}
            _ => return Err("unsupported miscellaneous instruction".into()),
        }
        Ok(())
    }
}
