//! The integer Thumb execution core. The bus owns the memory map and peripherals.

use super::Bus;

mod narrow;
mod wide;

const SP: usize = 13;
const LR: usize = 14;
const PC: usize = 15;

pub struct Cpu {
    registers: [u32; 16],
    psp: u32,
    n: bool,
    z: bool,
    c: bool,
    v: bool,
    q: bool,
    it: u8,
    primask: u32,
    basepri: u32,
    faultmask: u32,
    control: u32,
    exception: u32,
    exclusive: Option<(u32, u32)>,
}

impl Cpu {
    pub fn new(sp: u32, pc: u32) -> Self {
        let mut registers = [0; 16];
        registers[SP] = sp & !3;
        registers[PC] = pc & !1;
        Self {
            registers,
            psp: 0,
            n: false,
            z: false,
            c: false,
            v: false,
            q: false,
            it: 0,
            primask: 0,
            basepri: 0,
            faultmask: 0,
            control: 0,
            exception: 0,
            exclusive: None,
        }
    }

    pub fn pc(&self) -> u32 {
        self.registers[PC]
    }

    pub fn step(&mut self, bus: &mut impl Bus) -> Result<(), String> {
        let address = self.pc();
        let first = bus.read(address, 2)? as u16;
        let second = if first >= 0xe800 {
            Some(bus.read(address.wrapping_add(2), 2)? as u16)
        } else {
            None
        };
        self.registers[PC] = address.wrapping_add(if second.is_some() { 4 } else { 2 });

        let in_it = self.it != 0;
        if in_it {
            let execute = self.condition(self.it >> 4);
            self.it = if self.it & 7 == 0 {
                0
            } else {
                (self.it & 0xe0) | ((self.it << 1) & 0x1f)
            };
            if !execute {
                return Ok(());
            }
        }

        match second {
            Some(second) => self.wide(bus, address, first, second).map_err(|error| {
                format!("Thumb instruction at {address:#010x} ({first:04x} {second:04x}): {error}")
            }),
            None => self.narrow(bus, address, first, in_it).map_err(|error| {
                format!("Thumb instruction at {address:#010x} ({first:04x}): {error}")
            }),
        }
    }

    fn reg(&self, register: usize, address: u32) -> u32 {
        match register {
            PC => address.wrapping_add(4),
            SP if self.uses_psp() => self.psp,
            _ => self.registers[register],
        }
    }

    fn uses_psp(&self) -> bool {
        self.exception == 0 && self.control & 2 != 0
    }

    fn set(&mut self, register: usize, value: u32) {
        match register {
            PC => self.registers[PC] = value & !1,
            SP if self.uses_psp() => self.psp = value & !3,
            SP => self.registers[SP] = value & !3,
            _ => self.registers[register] = value,
        }
    }

    fn exchange(&mut self, bus: &mut impl Bus, target: u32) -> Result<(), String> {
        if self.exception != 0 && matches!(target, 0xffff_fff1 | 0xffff_fff9 | 0xffff_fffd) {
            return self.exception_return(bus, target);
        }
        if target & 1 == 0 {
            return Err(format!("invalid Thumb branch target {target:#010x}"));
        }
        self.set(PC, target);
        Ok(())
    }

    fn condition(&self, condition: u8) -> bool {
        let result = match condition >> 1 {
            0 => self.z,
            1 => self.c,
            2 => self.n,
            3 => self.v,
            4 => self.c && !self.z,
            5 => self.n == self.v,
            6 => self.n == self.v && !self.z,
            _ => return true,
        };
        result ^ (condition & 1 != 0)
    }

    fn nz(&mut self, value: u32) {
        self.n = (value as i32) < 0;
        self.z = value == 0;
    }

    fn logic_flags(&mut self, value: u32, carry: bool) {
        self.nz(value);
        self.c = carry;
    }

    fn add(&mut self, lhs: u32, rhs: u32, carry: bool, flags: bool) -> u32 {
        let sum = u64::from(lhs) + u64::from(rhs) + u64::from(carry);
        let result = sum as u32;
        if flags {
            self.nz(result);
            self.c = sum >> 32 != 0;
            self.v = ((lhs ^ result) & (rhs ^ result)) >> 31 != 0;
        }
        result
    }

    fn shift(&self, value: u32, kind: u16, mut count: u32, immediate: bool) -> (u32, bool) {
        if immediate && count == 0 {
            match kind {
                1 | 2 => count = 32,
                3 => return ((u32::from(self.c) << 31) | (value >> 1), value & 1 != 0),
                _ => {}
            }
        }
        if count == 0 {
            return (value, self.c);
        }
        match kind {
            0 => (
                value.checked_shl(count).unwrap_or(0),
                count <= 32 && (value >> (32 - count)) & 1 != 0,
            ),
            1 => (
                value.checked_shr(count).unwrap_or(0),
                count <= 32 && (value >> (count - 1)) & 1 != 0,
            ),
            2 => {
                let result = ((value as i32) >> count.min(31)) as u32;
                (result, (value >> (count - 1).min(31)) & 1 != 0)
            }
            _ => {
                let result = value.rotate_right(count);
                (result, result >> 31 != 0)
            }
        }
    }

    fn transfer(
        &mut self,
        bus: &mut impl Bus,
        access: Access,
        register: usize,
        location: u32,
        address: u32,
    ) -> Result<(), String> {
        if access.load {
            let value = bus.read(location, access.size)?;
            let value = match (access.signed, access.size) {
                (true, 1) => sign_extend(value & 0xff, 8),
                (true, 2) => sign_extend(value & 0xffff, 16),
                _ => value,
            };
            if register == PC {
                return self.exchange(bus, value);
            }
            self.set(register, value);
        } else {
            self.store(bus, location, access.size, self.reg(register, address))?;
        }
        Ok(())
    }

    fn store(
        &mut self,
        bus: &mut impl Bus,
        address: u32,
        size: u32,
        value: u32,
    ) -> Result<(), String> {
        self.exclusive = None;
        let value = match size {
            1 => value & 0xff,
            2 => value & 0xffff,
            _ => value,
        };
        bus.write(address, size, value)
    }

    fn multiple(
        &mut self,
        bus: &mut impl Bus,
        address: u32,
        base: usize,
        list: u16,
        mode: Multiple,
    ) -> Result<(), String> {
        let start = self.reg(base, address);
        let length = list.count_ones() * 4;
        let mut location = if mode.descending {
            start.wrapping_sub(length)
        } else {
            start
        };
        let mut target = None;
        for register in 0..16 {
            if list & (1 << register) == 0 {
                continue;
            }
            if mode.load {
                let value = bus.read(location, 4)?;
                if register == PC {
                    target = Some(value);
                } else {
                    self.set(register, value);
                }
            } else {
                self.store(bus, location, 4, self.reg(register, address))?;
            }
            location = location.wrapping_add(4);
        }
        if mode.writeback {
            self.set(
                base,
                if mode.descending {
                    start.wrapping_sub(length)
                } else {
                    location
                },
            );
        }
        if let Some(target) = target {
            self.exchange(bus, target)?;
        }
        Ok(())
    }

    fn apsr(&self) -> u32 {
        (u32::from(self.n) << 31)
            | (u32::from(self.z) << 30)
            | (u32::from(self.c) << 29)
            | (u32::from(self.v) << 28)
            | (u32::from(self.q) << 27)
    }

    fn set_apsr(&mut self, value: u32) {
        self.n = value & (1 << 31) != 0;
        self.z = value & (1 << 30) != 0;
        self.c = value & (1 << 29) != 0;
        self.v = value & (1 << 28) != 0;
        self.q = value & (1 << 27) != 0;
    }

    fn epsr(&self) -> u32 {
        (1 << 24) | (u32::from(self.it & 3) << 25) | (u32::from(self.it & 0xfc) << 8)
    }

    fn exception_entry(&mut self, bus: &mut impl Bus, number: u32) -> Result<(), String> {
        let psp = self.uses_psp();
        let sp = self.reg(SP, 0);
        let align = bus.read(0xe000_ed14, 4)? & (1 << 9) != 0 && sp & 4 != 0;
        let frame = sp.wrapping_sub(if align { 36 } else { 32 });
        let saved = [
            self.registers[0],
            self.registers[1],
            self.registers[2],
            self.registers[3],
            self.registers[12],
            self.registers[LR],
            self.pc(),
            self.apsr() | self.epsr() | self.exception | (u32::from(align) << 9),
        ];
        for (index, value) in saved.into_iter().enumerate() {
            self.store(bus, frame.wrapping_add(index as u32 * 4), 4, value)?;
        }
        let vtor = bus.read(0xe000_ed08, 4)?;
        let target = bus.read(vtor.wrapping_add(number * 4), 4)?;
        self.set(SP, frame);
        self.registers[LR] = if psp {
            0xffff_fffd
        } else if self.exception == 0 {
            0xffff_fff9
        } else {
            0xffff_fff1
        };
        self.exception = number;
        self.it = 0;
        if target & 1 == 0 {
            return Err(format!("invalid exception vector {target:#010x}"));
        }
        self.set(PC, target);
        Ok(())
    }

    fn exception_return(&mut self, bus: &mut impl Bus, target: u32) -> Result<(), String> {
        let psp = target & 4 != 0;
        let frame = if psp { self.psp } else { self.registers[SP] };
        let mut saved = [0; 8];
        for (index, value) in saved.iter_mut().enumerate() {
            *value = bus.read(frame.wrapping_add(index as u32 * 4), 4)?;
        }
        let xpsr = saved[7];
        if xpsr & (1 << 24) == 0 {
            return Err("exception frame has invalid Thumb state".into());
        }
        self.registers[..4].copy_from_slice(&saved[..4]);
        self.registers[12] = saved[4];
        self.registers[LR] = saved[5];
        self.set(PC, saved[6]);
        self.set_apsr(xpsr);
        self.it = ((xpsr >> 25) & 3) as u8 | ((xpsr >> 8) & 0xfc) as u8;
        self.exception = xpsr & 0x1ff;
        let sp = frame.wrapping_add(32 + ((xpsr >> 9) & 1) * 4);
        if psp {
            self.psp = sp;
        } else {
            self.registers[SP] = sp;
        }
        if self.exception == 0 {
            self.control = (self.control & !2) | (u32::from(psp) << 1);
        }
        self.exclusive = None;
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Access {
    load: bool,
    size: u32,
    signed: bool,
}

impl Access {
    fn new(load: bool, size: u32) -> Self {
        Self {
            load,
            size,
            signed: false,
        }
    }

    fn signed(size: u32) -> Self {
        Self {
            load: true,
            size,
            signed: true,
        }
    }
}

struct Multiple {
    load: bool,
    descending: bool,
    writeback: bool,
}

fn sign_extend(value: u32, bits: u32) -> u32 {
    let shift = 32 - bits;
    (((value << shift) as i32) >> shift) as u32
}
