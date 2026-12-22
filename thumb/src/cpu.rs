//! The integer Thumb execution core. The bus owns the memory map and peripherals.

use super::Bus;

mod cal;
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
    exception_priority: u8,
    exclusive: Option<(u32, u32)>,
    cycles: u32,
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
            exception_priority: 0,
            exclusive: None,
            cycles: 1,
        }
    }

    pub fn pc(&self) -> u32 {
        self.registers[PC]
    }

    /// Core clock cycles consumed by the last `step` call.
    pub fn cycles(&self) -> u32 {
        self.cycles
    }

    /// Inspect an architectural register without the instruction's PC bias.
    pub fn register(&self, index: usize) -> u32 {
        if index == PC {
            self.pc()
        } else {
            self.reg(index, self.pc())
        }
    }

    /// Set an architectural register while preserving SP and PC alignment.
    pub fn write_register(&mut self, index: usize, value: u32) {
        self.set(index, value);
    }

    pub fn set_pc(&mut self, pc: u32) {
        self.registers[PC] = pc & !1;
    }

    pub fn step(&mut self, bus: &mut impl Bus) -> Result<(), String> {
        if let Some((number, priority)) = bus.pending_exception()
            && self.can_take_exception(number, priority)
        {
            // Keep the historical two-cycle fetch charge alongside the
            // twelve cycles advanced by exception entry.
            self.cycles = 2;
            return self.exception_entry(bus, number);
        }
        let address = self.pc();
        let first = bus.fetch16(address)?;
        if first < 0xe800 {
            self.cycles = u32::from(NARROW_CYCLES[usize::from(first >> 9)]);
            self.registers[PC] = address.wrapping_add(2);
            let in_it = self.it != 0;
            if in_it && !self.advance_it() {
                return Ok(());
            }
            self.narrow(bus, address, first, in_it)
                .map_err(|error| instruction_error(address, first, None, &error))
        } else {
            let second = bus.fetch16(address.wrapping_add(2))?;
            self.cycles = 2;
            self.registers[PC] = address.wrapping_add(4);
            if self.it != 0 && !self.advance_it() {
                return Ok(());
            }
            self.wide(bus, address, first, second)
                .map_err(|error| instruction_error(address, first, Some(second), &error))
        }
    }

    fn advance_it(&mut self) -> bool {
        let execute = self.condition(self.it >> 4);
        self.it = if self.it & 7 == 0 {
            0
        } else {
            (self.it & 0xe0) | ((self.it << 1) & 0x1f)
        };
        execute
    }

    fn reg(&self, register: usize, address: u32) -> u32 {
        match register {
            PC => address.wrapping_add(4),
            SP if self.uses_psp() => self.psp,
            _ => self.registers[register],
        }
    }

    pub fn interrupts_masked(&self) -> bool {
        self.primask & 1 != 0
    }

    /// Read both architectural stack banks, including the inactive bank.
    pub fn stack_pointers(&self) -> (u32, u32) {
        (self.registers[SP], self.psp)
    }

    pub fn uses_psp(&self) -> bool {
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

    fn can_take_exception(&self, number: u32, priority: u8) -> bool {
        if number < 16 {
            return true;
        }
        if self.faultmask & 1 != 0 {
            return false;
        }
        if self.exception == 0 {
            if self.primask & 1 != 0 {
                return false;
            }
        } else if priority >= self.exception_priority {
            return false;
        }
        if self.basepri != 0 && u32::from(priority) >= self.basepri {
            return false;
        }
        true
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
            let value = access.read(bus, location)?;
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
        let mut remaining = list;
        while remaining != 0 {
            let register = remaining.trailing_zeros() as usize;
            remaining &= remaining - 1;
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

    #[cold]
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
        self.exception_priority = bus.exception_priority(number);
        self.it = 0;
        if target & 1 == 0 {
            return Err(format!("invalid exception vector {target:#010x}"));
        }
        self.set(PC, target);
        bus.exception_enter(number);
        Ok(())
    }

    #[cold]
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
        let previous = self.exception;
        self.exception = xpsr & 0x1ff;
        self.exception_priority = bus.exception_priority(self.exception);
        let sp = frame.wrapping_add(32 + ((xpsr >> 9) & 1) * 4);
        if psp {
            self.psp = sp;
        } else {
            self.registers[SP] = sp;
        }
        if self.exception == 0 {
            self.control = (self.control & !2) | (u32::from(psp) << 1);
        }
        self.faultmask = 0;
        self.exclusive = None;
        bus.exception_return(previous, self.exception);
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
    #[inline]
    fn read(self, bus: &mut impl Bus, location: u32) -> Result<u32, String> {
        let value = bus.read(location, self.size)?;
        Ok(match (self.signed, self.size) {
            (true, 1) => (value as i8 as i32) as u32,
            (true, 2) => (value as i16 as i32) as u32,
            _ => value,
        })
    }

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

/// Approximate Cortex-M3 core cycles per 512 encodings. Narrow memory
/// instructions have a two-cycle charge. Other narrow instructions take one.
const NARROW_CYCLES: [u8; 128] = {
    let mut cycles = [1; 128];
    let mut group = 0;
    while group < cycles.len() {
        cycles[group] = match group << 9 {
            0x4800..=0x9fff | 0xb400 | 0xbc00 | 0xc000..=0xcfff => 2,
            _ => 1,
        };
        group += 1;
    }
    cycles
};

#[cold]
fn instruction_error(address: u32, first: u16, second: Option<u16>, error: &str) -> String {
    match second {
        Some(second) => {
            format!("Thumb instruction at {address:#010x} ({first:04x} {second:04x}): {error}")
        }
        None => format!("Thumb instruction at {address:#010x} ({first:04x}): {error}"),
    }
}

fn sign_extend(value: u32, bits: u32) -> u32 {
    let shift = 32 - bits;
    (((value << shift) as i32) >> shift) as u32
}

#[cfg(test)]
mod tests {
    use super::super::Bus;
    use super::*;

    const BASE: u32 = 0x0300_0000;
    const VECTORS: u32 = BASE;
    const HANDLER: u32 = BASE + 0x100;
    const CODE: u32 = BASE + 0x200;
    const RAM_SIZE: usize = 0x1_0000;

    struct TestBus {
        ram: Vec<u8>,
        ccr: u32,
        vtor: u32,
        pending: Option<(u32, u8)>,
        priority: u8,
        entered: Vec<u32>,
        returned: Vec<(u32, u32)>,
    }

    impl TestBus {
        fn new() -> Self {
            Self {
                ram: vec![0; RAM_SIZE],
                ccr: 1 << 9,
                vtor: VECTORS,
                pending: None,
                priority: 0,
                entered: Vec::new(),
                returned: Vec::new(),
            }
        }

        fn offset(&self, address: u32) -> usize {
            (address - BASE) as usize
        }

        fn put16(&mut self, address: u32, value: u16) {
            let offset = self.offset(address);
            self.ram[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        }

        fn put32(&mut self, address: u32, value: u32) {
            let offset = self.offset(address);
            self.ram[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }

        fn get32(&self, address: u32) -> u32 {
            let offset = self.offset(address);
            u32::from_le_bytes(self.ram[offset..offset + 4].try_into().unwrap())
        }

        fn vector(&mut self, number: u32, target: u32) {
            self.put32(self.vtor + number * 4, target);
        }
    }

    impl Bus for TestBus {
        fn read(&mut self, address: u32, size: u32) -> Result<u32, String> {
            if address == 0xe000_ed14 {
                return Ok(self.ccr);
            }
            if address == 0xe000_ed08 {
                return Ok(self.vtor);
            }
            let offset = self.offset(address);
            let bytes = self
                .ram
                .get(offset..offset + size as usize)
                .ok_or_else(|| format!("read outside test RAM {address:#x}"))?;
            let mut word = [0; 4];
            word[..bytes.len()].copy_from_slice(bytes);
            Ok(u32::from_le_bytes(word))
        }

        fn write(&mut self, address: u32, size: u32, value: u32) -> Result<(), String> {
            if address == 0xe000_ed14 {
                self.ccr = value;
                return Ok(());
            }
            if address == 0xe000_ed08 {
                self.vtor = value;
                return Ok(());
            }
            let offset = self.offset(address);
            let bytes = value.to_le_bytes();
            let dest = self
                .ram
                .get_mut(offset..offset + size as usize)
                .ok_or_else(|| format!("write outside test RAM {address:#x}"))?;
            dest.copy_from_slice(&bytes[..size as usize]);
            Ok(())
        }

        fn pending_exception(&mut self) -> Option<(u32, u8)> {
            self.pending
        }

        fn exception_priority(&self, _exception: u32) -> u8 {
            self.priority
        }

        fn exception_enter(&mut self, exception: u32) {
            self.entered.push(exception);
            self.pending = None;
        }

        fn exception_return(&mut self, previous: u32, next: u32) {
            self.returned.push((previous, next));
        }
    }

    fn frame_word(bus: &TestBus, frame: u32, index: u32) -> u32 {
        bus.get32(frame + index * 4)
    }

    #[test]
    fn thumb_fetch_width_it_cycles_and_low_register_transfers() {
        let mut bus = TestBus::new();
        let data = CODE + 0x100;
        let mut cpu = Cpu::new(BASE + 0x8000, CODE);
        cpu.registers[1] = data;
        bus.put16(CODE, 0x20ff); // movs r0, #255
        bus.put16(CODE + 2, 0xbf08); // it eq
        bus.put16(CODE + 4, 0xffff); // unsupported wide instruction, skipped
        bus.put16(CODE + 6, 0xffff);
        bus.put16(CODE + 8, 0x7048); // strb r0, [r1, #1]
        bus.put16(CODE + 10, 0x784a); // ldrb r2, [r1, #1]

        cpu.step(&mut bus).unwrap();
        assert_eq!(
            (cpu.pc(), cpu.cycles(), cpu.registers[0]),
            (CODE + 2, 1, 255)
        );
        cpu.step(&mut bus).unwrap();
        assert_eq!((cpu.pc(), cpu.cycles(), cpu.it), (CODE + 4, 1, 8));
        cpu.step(&mut bus).unwrap();
        assert_eq!((cpu.pc(), cpu.cycles(), cpu.it), (CODE + 8, 2, 0));
        cpu.exclusive = Some((data, 4));
        cpu.step(&mut bus).unwrap();
        assert_eq!(
            (cpu.pc(), cpu.cycles(), cpu.exclusive),
            (CODE + 10, 2, None)
        );
        assert_eq!(bus.get32(data), 0xff00);
        cpu.step(&mut bus).unwrap();
        assert_eq!(
            (cpu.pc(), cpu.cycles(), cpu.registers[2]),
            (CODE + 12, 2, 255)
        );

        // A halfword fetch failure does not commit the PC or cycle charge.
        let final_halfword = BASE + RAM_SIZE as u32 - 2;
        bus.put16(final_halfword, 0xf000);
        cpu.set_pc(final_halfword);
        cpu.cycles = 1;
        assert!(
            cpu.step(&mut bus)
                .unwrap_err()
                .contains("read outside test RAM")
        );
        assert_eq!((cpu.pc(), cpu.cycles()), (final_halfword, 1));
        bus.put16(final_halfword, 0x2012); // Replace with movs r0, #18.
        cpu.step(&mut bus).unwrap();
        assert_eq!(
            (cpu.pc(), cpu.cycles(), cpu.registers[0]),
            (final_halfword + 2, 1, 18)
        );
    }

    #[test]
    fn psp_exception_frame_stkalign_handler_and_return() {
        let mut bus = TestBus::new();
        bus.vector(22, HANDLER | 1);
        // push {r4, lr}; movs r0, #0x55; pop {r4, pc}
        bus.put16(HANDLER, 0xb510);
        bus.put16(HANDLER + 2, 0x2055);
        bus.put16(HANDLER + 4, 0xbd10);
        bus.pending = Some((22, 0));
        // Canary words outside the used alignment-padded frame.
        bus.put32(0x0300_7fdc, 0xa5a5_a5a5);
        bus.put32(0x0300_8004, 0x5a5a_5a5a);

        let mut cpu = Cpu::new(0x0300_9000, CODE);
        cpu.psp = 0x0300_8004; // Misaligned by four bytes.
        cpu.control = 2;
        cpu.registers[0] = 0x1111_1111;
        cpu.registers[1] = 0x2222_2222;
        cpu.registers[2] = 0x3333_3333;
        cpu.registers[3] = 0x4444_4444;
        cpu.registers[12] = 0xcccc_cccc;
        cpu.registers[LR] = 0xdead_beef;
        cpu.n = true;
        cpu.c = true;
        cpu.q = true;
        cpu.it = 0x0c;
        let saved_psp = cpu.psp;
        let saved_it = cpu.it;

        cpu.step(&mut bus).unwrap(); // Exception entry, before fetching thread code.
        assert_eq!(bus.entered, [22]);
        assert_eq!(cpu.exception, 22);
        assert_eq!(cpu.pc(), HANDLER);
        assert_eq!(cpu.registers[LR], 0xffff_fffd);
        assert_eq!(cpu.registers[SP], 0x0300_9000);
        let frame = (saved_psp & !7) - 32;
        assert_eq!(cpu.stack_pointers(), (0x0300_9000, frame));
        assert_eq!(frame_word(&bus, frame, 0), 0x1111_1111);
        assert_eq!(frame_word(&bus, frame, 1), 0x2222_2222);
        assert_eq!(frame_word(&bus, frame, 2), 0x3333_3333);
        assert_eq!(frame_word(&bus, frame, 3), 0x4444_4444);
        assert_eq!(frame_word(&bus, frame, 4), 0xcccc_cccc);
        assert_eq!(frame_word(&bus, frame, 5), 0xdead_beef);
        assert_eq!(frame_word(&bus, frame, 6), CODE);
        let xpsr = frame_word(&bus, frame, 7);
        assert_eq!(xpsr & (1 << 9), 1 << 9);
        assert_eq!(xpsr & (1 << 24), 1 << 24);
        assert_eq!(xpsr & 0x0600_fc00, 0x0000_0c00);
        assert_eq!(xpsr & 0xf800_0000, 0xa800_0000);

        // Handler runs on MSP with the frame left on PSP.
        cpu.step(&mut bus).unwrap();
        assert_eq!(cpu.stack_pointers(), (0x0300_8ff8, frame));
        assert_eq!(cpu.exception, 22);
        cpu.step(&mut bus).unwrap();
        assert_eq!(cpu.registers[0], 0x55);
        cpu.step(&mut bus).unwrap();

        assert!(bus.returned.contains(&(22, 0)));
        assert_eq!(cpu.exception, 0);
        assert_eq!(cpu.pc(), CODE);
        assert_eq!(cpu.registers[SP], 0x0300_9000);
        assert_eq!(cpu.psp, saved_psp);
        assert_eq!(cpu.control, 2);
        assert_eq!(cpu.registers[0], 0x1111_1111);
        assert_eq!(cpu.registers[LR], 0xdead_beef);
        assert_eq!(cpu.it, saved_it);
        assert!(cpu.n && cpu.c && cpu.q);
        assert_eq!(bus.get32(0x0300_7fdc), 0xa5a5_a5a5);
        assert_eq!(bus.get32(0x0300_8004), 0x5a5a_5a5a);

        // The restored ITSTATE continues the interrupted ITE EQ block.
        bus.put16(CODE, 0x2001); // movs r0, #1 (skipped: Z is clear)
        bus.put16(CODE + 2, 0x2102); // movs r1, #2 (executed: NE)
        cpu.step(&mut bus).unwrap();
        assert_eq!(cpu.registers[0], 0x1111_1111);
        assert_eq!(cpu.registers[1], 0x2222_2222);
        assert_eq!(cpu.it, 0x18);
        cpu.step(&mut bus).unwrap();
        assert_eq!(cpu.registers[1], 2);
        assert_eq!(cpu.registers[0], 0x1111_1111);
        assert_eq!(cpu.it, 0);
    }

    #[test]
    fn msp_thread_entry_and_mask_rules() {
        let mut bus = TestBus::new();
        bus.vector(22, HANDLER | 1);
        bus.put16(HANDLER, 0x4770); // bx lr
        bus.put16(CODE, 0xbf00); // nop
        bus.put16(CODE + 2, 0xbf00);
        bus.pending = Some((22, 0));

        let mut cpu = Cpu::new(0x0300_9020, CODE);
        cpu.registers[LR] = 0x1234_5679;
        cpu.primask = 1;
        cpu.step(&mut bus).unwrap();
        assert_eq!(cpu.pc(), CODE + 2);
        assert_eq!(cpu.exception, 0);
        assert!(bus.entered.is_empty());

        cpu.primask = 0;
        cpu.faultmask = 1;
        cpu.step(&mut bus).unwrap();
        assert_eq!(cpu.pc(), CODE + 4);
        assert!(bus.entered.is_empty());
        cpu.faultmask = 0;

        bus.priority = 0x40;
        bus.pending = Some((22, 0x40));
        cpu.basepri = 0x40;
        cpu.step(&mut bus).unwrap();
        assert_eq!(cpu.pc(), CODE + 6);
        assert!(bus.entered.is_empty());

        cpu.basepri = 0x80;
        cpu.step(&mut bus).unwrap();
        assert_eq!(bus.entered, [22]);
        assert_eq!(cpu.pc(), HANDLER);
        assert_eq!(cpu.registers[LR], 0xffff_fff9);
        assert_eq!(cpu.registers[SP], 0x0300_9000);
        assert_eq!(frame_word(&bus, 0x0300_9000, 6), CODE + 6);
        let xpsr = frame_word(&bus, 0x0300_9000, 7);
        assert_eq!(xpsr & (1 << 9), 0); // MSP was already aligned.

        cpu.step(&mut bus).unwrap(); // bx lr returns.
        assert_eq!(cpu.exception, 0);
        assert_eq!(cpu.pc(), CODE + 6);
        assert_eq!(cpu.registers[SP], 0x0300_9020);
        assert_eq!(cpu.registers[LR], 0x1234_5679);
    }

    #[test]
    fn aligned_psp_and_non_stkalign_paths_restore_exact_sp() {
        let mut bus = TestBus::new();
        bus.vector(22, HANDLER | 1);
        bus.put16(HANDLER, 0x4770);

        // STKALIGN enabled and an aligned PSP: no padding word.
        bus.pending = Some((22, 0));
        let mut cpu = Cpu::new(0x0300_9000, CODE);
        cpu.psp = 0x0300_8000;
        cpu.control = 2;
        cpu.step(&mut bus).unwrap();
        assert_eq!(cpu.psp, 0x0300_7fe0);
        assert_eq!(frame_word(&bus, 0x0300_7fe0, 7) & (1 << 9), 0);
        cpu.step(&mut bus).unwrap();
        assert_eq!(cpu.psp, 0x0300_8000);
        assert_eq!(cpu.pc(), CODE);

        // STKALIGN disabled and a misaligned PSP: frame starts at SP - 32.
        bus.ccr = 0;
        bus.pending = Some((22, 0));
        cpu.psp = 0x0300_8004;
        cpu.control = 2;
        cpu.step(&mut bus).unwrap();
        assert_eq!(cpu.psp, 0x0300_7fe4);
        assert_eq!(frame_word(&bus, 0x0300_7fe4, 7) & (1 << 9), 0);
        cpu.step(&mut bus).unwrap();
        assert_eq!(cpu.psp, 0x0300_8004);
        assert_eq!(cpu.control, 2);
    }
}
