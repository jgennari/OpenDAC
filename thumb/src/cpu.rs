//! The integer Thumb execution core. The bus owns the memory map and peripherals.

use super::Bus;

mod cal;
mod narrow;
mod wide;

const SP: usize = 13;
const LR: usize = 14;
const PC: usize = 15;

#[derive(Clone)]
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
    wfi: bool,
    back_edge: bool,
    div48: bool,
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
            wfi: false,
            back_edge: false,
            div48: false,
            cycles: 1,
        }
    }

    /// Consume whether the last instruction executed an unsigned divide by 48
    /// (the 48 MHz-to-microsecond conversion in `advance_clock` / `now_us`).
    #[inline(always)]
    pub fn take_div48(&mut self) -> bool {
        core::mem::take(&mut self.div48)
    }

    /// Whether the core is currently halted at a `WFI` instruction awaiting wake.
    pub fn waiting(&self) -> bool {
        self.wfi
    }

    /// Compare architectural execution state, ignoring the last step's cycle count.
    pub fn same_arch_state(&self, other: &Self) -> bool {
        self.registers == other.registers
            && self.psp == other.psp
            && self.n == other.n
            && self.z == other.z
            && self.c == other.c
            && self.v == other.v
            && self.q == other.q
            && self.it == other.it
            && self.primask == other.primask
            && self.basepri == other.basepri
            && self.faultmask == other.faultmask
            && self.control == other.control
            && self.exception == other.exception
            && self.exception_priority == other.exception_priority
            && self.exclusive == other.exclusive
            && self.wfi == other.wfi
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
        self.back_edge = false;
        self.wfi = false;
    }

    pub fn step(&mut self, bus: &mut impl Bus) -> Result<(), String> {
        if self.wfi {
            if let Some((number, priority)) = bus.pending_exception() {
                self.wfi = false;
                if self.can_take_exception(number, priority) {
                    self.cycles = 2;
                    self.back_edge = false;
                    return self.exception_entry(bus, number);
                }
            } else {
                self.cycles = 1;
                return Ok(());
            }
        } else if let Some((number, priority)) = bus.pending_exception()
            && self.can_take_exception(number, priority)
        {
            // Keep the historical two-cycle fetch charge alongside the
            // twelve cycles advanced by exception entry.
            self.cycles = 2;
            self.back_edge = false;
            return self.exception_entry(bus, number);
        }
        let address = self.pc();
        let first = bus.fetch16(address)?;
        if first < 0xe800 {
            if (first == 0xbf00
                || (self.back_edge
                    && (first == 0x4290 || first == 0x5d0b || (0x2800..=0x2fff).contains(&first))))
                && let Some(result) = self.try_fast_forward(bus, address, first)
            {
                self.back_edge = self.registers[PC] <= address;
                return result.map_err(|error| instruction_error(address, first, None, &error));
            }
            self.cycles = u32::from(NARROW_CYCLES[usize::from(first >> 9)]);
            self.registers[PC] = address.wrapping_add(2);
            let in_it = self.it != 0;
            if in_it && !self.advance_it() {
                self.back_edge = false;
                return Ok(());
            }
            let result = self
                .narrow(bus, address, first, in_it)
                .map_err(|error| instruction_error(address, first, None, &error));
            self.back_edge = self.registers[PC] <= address;
            result
        } else {
            let second = bus.fetch16(address.wrapping_add(2))?;
            self.cycles = 2;
            self.registers[PC] = address.wrapping_add(4);
            if self.it != 0 && !self.advance_it() {
                self.back_edge = false;
                return Ok(());
            }
            let result = self
                .wide(bus, address, first, second)
                .map_err(|error| instruction_error(address, first, Some(second), &error));
            self.back_edge = self.registers[PC] <= address;
            result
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

    /// Exact cycle-accurate fast-forwarding for pure delay and SysTick poll loops.
    /// Never crosses `bus.fast_forward_budget()` or a pending exception.
    fn try_fast_forward(
        &mut self,
        bus: &mut impl Bus,
        address: u32,
        first: u16,
    ) -> Option<Result<(), String>> {
        let limit = bus.fast_forward_budget();
        if limit < 6 || self.it != 0 || self.exclusive.is_some() {
            return None;
        }
        if first == 0xbf00 {
            return self.fuse_nops(bus, address, limit);
        }
        if first == 0x5d0b {
            return self.fuse_memcmp(bus, address, limit);
        }
        if first == 0x4290 {
            return self.fuse_wait_ticks(bus, address, limit);
        }
        self.fuse_counted_delay(bus, address, first, limit)
    }

    /// Fast-forward the 4-byte-unrolled `memcmp` loop body while bytes match
    /// and cycles stay within `limit`. Always leaves the final chunk (or first
    /// mismatching chunk) for the regular interpreter so exit registers, flags,
    /// and cycle count remain bit-for-bit exact.
    fn fuse_memcmp(
        &mut self,
        bus: &mut impl Bus,
        address: u32,
        limit: u32,
    ) -> Option<Result<(), String>> {
        const ITER_CYCLES: u32 = 39;
        const LOOP: [u16; 36] = [
            0x5d0b, 0x5d05, 0x429d, 0xd124, 0x45a4, 0xd01e, 0xeb01, 0x0804, 0xeb00, 0x0904, 0xf898,
            0x3001, 0xf899, 0x5001, 0x429d, 0xd118, 0xeb0e, 0x0604, 0x1cb3, 0xd010, 0xf898, 0x3002,
            0xf899, 0x5002, 0x429d, 0xd10e, 0x1cf3, 0xd008, 0xf898, 0x3003, 0xf899, 0x5003, 0x429d,
            0xd106, 0x3404, 0x42a2,
        ];
        if limit < ITER_CYCLES {
            return None;
        }
        let p0 = self.registers[0];
        let p1 = self.registers[1];
        let len = self.registers[2];
        let mut off = self.registers[4];
        if off >= len || len - off <= 4 {
            return None;
        }
        if self.registers[12] != len.wrapping_sub(1) || self.registers[LR] != len.wrapping_neg() {
            return None;
        }
        // Only accelerate normal RAM/RX ranges (no MMIO side effects).
        let is_mem = |addr: u32, n: u32| {
            let end = addr.checked_add(n)?;
            let in_sysram0 = addr >= 0x0300_0000 && end <= 0x0305_0000;
            let in_rx = addr >= crate::nano_layout::RX_BASE && end <= crate::nano_layout::RX_END;
            let in_high = addr >= 0x0100_0000 && end <= 0x0105_5000;
            (in_sysram0 || in_rx || in_high).then_some(())
        };
        let max_chunks = (limit / ITER_CYCLES).min((len - off - 1) / 4);
        if max_chunks == 0 {
            return None;
        }
        is_mem(p0.checked_add(off)?, max_chunks * 4)?;
        is_mem(p1.checked_add(off)?, max_chunks * 4)?;
        for (i, &expected) in LOOP.iter().enumerate() {
            if bus.fetch16(address.wrapping_add(i as u32 * 2)).ok()? != expected {
                return None;
            }
        }
        if bus.fetch16(address.wrapping_add(72)).ok()? != 0xd1da {
            return None;
        }
        let mut matched = 0u32;
        while matched < max_chunks {
            let a = bus.read(p0.wrapping_add(off), 4).ok()?;
            let b = bus.read(p1.wrapping_add(off), 4).ok()?;
            if a != b {
                break;
            }
            off += 4;
            matched += 1;
        }
        if matched == 0 {
            return None;
        }
        self.registers[4] = off;
        self.registers[PC] = address;
        self.cycles = matched * ITER_CYCLES;
        Some(Ok(()))
    }

    /// Collapse consecutive `NOP` (`0xbf00`) instructions into one step with
    /// exact cycle accounting (e.g. `dac_control::target::delay`).
    fn fuse_nops(
        &mut self,
        bus: &mut impl Bus,
        address: u32,
        limit: u32,
    ) -> Option<Result<(), String>> {
        let mut count = 1u32;
        let max = limit.min(256);
        while count < max {
            if bus.fetch16(address.wrapping_add(count * 2)).ok() != Some(0xbf00) {
                break;
            }
            count += 1;
        }
        if count < 4 {
            return None;
        }
        self.registers[PC] = address.wrapping_add(count * 2);
        self.cycles = count;
        Some(Ok(()))
    }

    /// Fuse `cmp rd, #imm8; beq +4; str rd, [sp, #off]; adds rd, #1; b -12`
    /// (the counted `core::hint::black_box` loop in `panel_bus::delay`).
    fn fuse_counted_delay(
        &mut self,
        bus: &mut impl Bus,
        address: u32,
        first: u16,
        limit: u32,
    ) -> Option<Result<(), String>> {
        let op1 = bus.fetch16(address.wrapping_add(2)).ok()?;
        if op1 != 0xd002 {
            return None;
        }
        let rd = (first >> 8) & 7;
        let imm = u32::from(first & 0xff);
        let op2 = bus.fetch16(address.wrapping_add(4)).ok()?;
        let op3 = bus.fetch16(address.wrapping_add(6)).ok()?;
        let op4 = bus.fetch16(address.wrapping_add(8)).ok()?;
        if op2 & 0xff00 != (0x9000 | (rd << 8)) || op3 != (0x3001 | (rd << 8)) || op4 != 0xe7fa {
            return None;
        }
        let rd = usize::from(rd);
        let val = self.registers[rd];
        if imm == 0 || val >= imm {
            return None;
        }
        let rem = imm - val;
        let slot = self
            .reg(SP, address)
            .wrapping_add(u32::from(op2 & 0xff) * 4);
        let full_cycles = rem.saturating_mul(6).saturating_add(2);
        if full_cycles <= limit {
            if let Err(err) = bus.write(slot, 4, imm - 1) {
                return Some(Err(err));
            }
            self.registers[rd] = imm;
            self.n = false;
            self.z = true;
            self.c = true;
            self.v = false;
            self.registers[PC] = address.wrapping_add(10);
            self.cycles = full_cycles;
            return Some(Ok(()));
        }
        let k = limit / 6;
        if k == 0 {
            return None;
        }
        let next = val + k;
        if let Err(err) = bus.write(slot, 4, next - 1) {
            return Some(Err(err));
        }
        self.registers[rd] = next;
        self.n = false;
        self.z = false;
        self.c = false;
        self.v = false;
        self.registers[PC] = address;
        self.cycles = k * 6;
        Some(Ok(()))
    }

    /// Fuse the `SYST_CVR` spin loop emitted for `native_output::io::wait_ticks`.
    /// Always leaves at least one iteration for the regular interpreter so exit
    /// registers, flags, and wraparound behavior remain bit-for-bit exact.
    fn fuse_wait_ticks(
        &mut self,
        bus: &mut impl Bus,
        address: u32,
        limit: u32,
    ) -> Option<Result<(), String>> {
        if limit < 20 || self.registers[1] != 0xe000_e018 {
            return None;
        }
        let (current, reload) = bus.systick_state()?;
        if reload == 0 || current == 0 {
            return None;
        }
        let target = self.registers[0];
        let count = self.registers[2];
        let start = self.registers[3];
        if count >= target || target > 0x00ff_ffff {
            return None;
        }
        let spent = start.wrapping_sub(current) & 0x00ff_ffff;
        if spent >= target {
            return None;
        }
        let rem_ticks = target - spent;
        let rem_iters = target - count;
        let k = (limit / 10)
            .min(rem_ticks.saturating_sub(11) / 10)
            .min(rem_iters.saturating_sub(1))
            .min(current.saturating_sub(1) / 10);
        if k == 0 {
            return None;
        }
        let expected = [
            0xd008u16, 0x680c, 0x3201, 0x1b1c, 0xf024, 0x447f, 0x4284, 0xd3f6,
        ];
        for (i, word) in expected.into_iter().enumerate() {
            if bus.fetch16(address.wrapping_add(2 + i as u32 * 2)).ok()? != word {
                return None;
            }
        }
        self.registers[2] = count + k;
        self.registers[PC] = address;
        self.cycles = k * 10;
        Some(Ok(()))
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
        wfi_calls: u32,
        systick: Option<(u32, u32)>,
        ff_budget: u32,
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
                wfi_calls: 0,
                systick: None,
                ff_budget: 0,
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
            if address == 0xe000_e018 {
                return Ok(self.systick.map_or(0, |(current, _)| current));
            }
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

        fn wait_for_interrupt(&mut self) {
            self.wfi_calls += 1;
        }

        fn systick_state(&self) -> Option<(u32, u32)> {
            self.systick
        }

        fn fast_forward_budget(&self) -> u32 {
            self.ff_budget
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

    #[test]
    fn wfi_waits_for_pending_exception_and_wakes_masked_or_unmasked() {
        let mut bus = TestBus::new();
        bus.vector(22, HANDLER | 1);
        bus.put16(HANDLER, 0x4770); // bx lr
        bus.put16(CODE, 0xbf00); // nop
        bus.put16(CODE + 2, 0xbf30); // wfi
        bus.put16(CODE + 4, 0x2042); // movs r0, #0x42
        bus.put16(CODE + 6, 0xbf30); // wfi
        bus.put16(CODE + 8, 0x2199); // movs r1, #0x99

        let mut cpu = Cpu::new(0x0300_9000, CODE);
        // NOP does not sleep or invoke wait_for_interrupt.
        cpu.step(&mut bus).unwrap();
        assert!(!cpu.waiting());
        assert_eq!(bus.wfi_calls, 0);
        assert_eq!(cpu.pc(), CODE + 2);

        // WFI enters waiting state and invokes the bus hook.
        cpu.step(&mut bus).unwrap();
        assert!(cpu.waiting());
        assert_eq!(bus.wfi_calls, 1);
        assert_eq!(cpu.pc(), CODE + 4);

        // With no pending exception, stepping stays asleep at CODE + 4.
        cpu.step(&mut bus).unwrap();
        assert!(cpu.waiting());
        assert_eq!(cpu.pc(), CODE + 4);
        assert_eq!(cpu.cycles(), 1);

        // A pending exception wakes WFI even when PRIMASK=1, resuming at CODE + 4.
        cpu.primask = 1;
        bus.pending = Some((22, 0));
        cpu.step(&mut bus).unwrap();
        assert!(!cpu.waiting());
        assert!(bus.entered.is_empty());
        assert_eq!(cpu.registers[0], 0x42);
        assert_eq!(cpu.pc(), CODE + 6);

        // Second WFI with PRIMASK=0 wakes into the exception handler.
        bus.pending = None;
        cpu.primask = 0;
        cpu.step(&mut bus).unwrap();
        assert!(cpu.waiting());
        assert_eq!(bus.wfi_calls, 2);
        bus.pending = Some((22, 0));
        cpu.step(&mut bus).unwrap();
        assert!(!cpu.waiting());
        assert_eq!(bus.entered, [22]);
        assert_eq!(cpu.pc(), HANDLER);
        cpu.step(&mut bus).unwrap(); // bx lr
        assert_eq!(cpu.pc(), CODE + 8);
        cpu.step(&mut bus).unwrap();
        assert_eq!(cpu.registers[1], 0x99);

        // WFI skipped by IT condition does not sleep.
        bus.put16(CODE + 10, 0x2201); // movs r2, #1 (Z=0)
        bus.put16(CODE + 12, 0xbf08); // it eq
        bus.put16(CODE + 14, 0xbf30); // wfieq (skipped)
        cpu.step(&mut bus).unwrap();
        cpu.step(&mut bus).unwrap();
        cpu.step(&mut bus).unwrap();
        assert!(!cpu.waiting());
        assert_eq!(bus.wfi_calls, 2);
    }

    #[test]
    fn counted_delay_loop_fusion_matches_interpreter_exactly() {
        let code = [
            0x2816u16, // cmp r0, #22
            0xd002,    // beq +4
            0x9001,    // str r0, [sp, #4]
            0x3001,    // adds r0, #1
            0xe7fa,    // b -12
            0xbf00,    // nop
        ];
        let run = |budget: u32| {
            let mut bus = TestBus::new();
            bus.ff_budget = budget;
            for (i, op) in code.into_iter().enumerate() {
                bus.put16(CODE + i as u32 * 2, op);
            }
            let sp = BASE + 0x8000;
            let mut cpu = Cpu::new(sp, CODE);
            let mut total_cycles = 0u32;
            let mut steps = 0u32;
            while cpu.pc() != CODE + 10 {
                cpu.step(&mut bus).unwrap();
                total_cycles += cpu.cycles();
                steps += 1;
            }
            (
                total_cycles,
                steps,
                cpu.registers[0],
                bus.get32(sp + 4),
                (cpu.n, cpu.z, cpu.c, cpu.v),
            )
        };
        let reference = run(0);
        let chunked = run(50);
        let full = run(500);
        assert_eq!(reference.0, 22 * 6 + 2);
        assert_eq!(chunked.0, reference.0);
        assert_eq!(chunked.2, reference.2);
        assert_eq!(chunked.3, reference.3);
        assert_eq!(chunked.4, reference.4);
        assert_eq!(full.0, reference.0);
        assert_eq!(full.2, reference.2);
        assert_eq!(full.3, reference.3);
        assert_eq!(full.4, reference.4);
        assert!(full.1 < reference.1 / 10);
    }

    #[test]
    fn wait_ticks_loop_fusion_matches_interpreter_exactly() {
        let code = [
            0x4290u16, // cmp r0, r2
            0xd008,    // beq +16
            0x680c,    // ldr r4, [r1]
            0x3201,    // adds r2, #1
            0x1b1c,    // subs r4, r3, r4
            0xf024,    // bic.w r4, r4, #0xff000000
            0x447f, 0x4284, // cmp r4, r0
            0xd3f6, // blo -20
            0xbf00, // nop (CODE + 18)
        ];
        let run = |budget: u32| {
            let mut bus = TestBus::new();
            bus.ff_budget = budget;
            bus.systick = Some((100_000, 200_000));
            for (i, op) in code.into_iter().enumerate() {
                bus.put16(CODE + i as u32 * 2, op);
            }
            let mut cpu = Cpu::new(BASE + 0x8000, CODE);
            cpu.registers[0] = 240;
            cpu.registers[1] = 0xe000_e018;
            cpu.registers[2] = 0;
            cpu.registers[3] = 100_000;
            let mut total_cycles = 0u32;
            let mut steps = 0u32;
            while cpu.pc() != CODE + 18 {
                cpu.step(&mut bus).unwrap();
                let cyc = cpu.cycles();
                total_cycles += cyc;
                steps += 1;
                if let Some((cur, reload)) = bus.systick.as_mut() {
                    *cur = (*cur).wrapping_sub(cyc).min(*reload);
                }
            }
            (
                total_cycles,
                steps,
                cpu.registers[2],
                cpu.registers[4],
                bus.systick.unwrap().0,
            )
        };
        let reference = run(0);
        let fused = run(1000);
        assert_eq!(fused.0, reference.0);
        assert_eq!(fused.2, reference.2);
        assert_eq!(fused.3, reference.3);
        assert_eq!(fused.4, reference.4);
        assert!(fused.1 < reference.1 / 4);
    }
}
