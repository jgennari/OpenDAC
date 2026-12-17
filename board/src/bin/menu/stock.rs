//! Local Live startup check. Stock services have no hardware access.
//! Only the existing muted receiver may program the validated format.
use core::ptr;
use echolab_board::codec::{ADDRESS, FORMAT};

const STACK_START: usize = 0x0300_3300;
const STACK_END: usize = 0x0300_4000;
const STATE_SIZE: usize = 0x300;
const MAX_REGISTER: u32 = (1 << 21) - 1;
const WRITE: u32 = 1 << 29;
const READ: u32 = 2 << 29;
const GPIO: u32 = 3 << 29;
const DELAY: u32 = 4 << 29;

unsafe extern "C" {
    static mut __stock_state: [u8; STATE_SIZE];
    fn stock_start();
    fn stock_stop();
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Bus {
    Closed,
    Open,
    Selected(u32),
    Transferred,
}

#[repr(C)]
struct Recorder {
    count: u32,
    events: [u32; 122],
    bus: Bus,
    transfers: u32,
    fail_at: u32,
    failed: bool,
}

const _: () = assert!(core::mem::size_of::<Recorder>() <= 0x200);

impl Recorder {
    fn record(&mut self, event: u32) -> Result<(), ()> {
        *self.events.get_mut(self.count as usize).ok_or(())? = event;
        self.count += 1;
        Ok(())
    }

    fn readback(&self, register: u32) -> Result<u8, ()> {
        if matches!(register, 0xf0000 | 0xf0001) {
            return Ok(0);
        }
        let key = WRITE | (register << 8);
        self.events[..self.count as usize]
            .iter()
            .rev()
            .find(|&&event| event & !0xff == key)
            .map(|&event| event as u8)
            .ok_or(())
    }

    fn transfer(&mut self, index: u32, args: *const u32) -> Result<(), ()> {
        // The six saved words precede the caller's mode argument.
        let (controller, reserved, address, len, mode) = unsafe {
            (
                *args,
                *args.add(1),
                *args.add(2),
                *args.add(3),
                *args.add(6),
            )
        };
        if (controller, reserved, mode) != (1, 0, 3) || !on_stack(address as usize, len as usize) {
            return Err(());
        }
        let buffer = address as *mut u8;
        self.transfers += 1;
        let inject = self.transfers == self.fail_at;

        match (index, self.bus, len) {
            (6, Bus::Open, 4 | 5) => {
                let (hi, mid, lo, size) =
                    unsafe { (*buffer, *buffer.add(1), *buffer.add(2), *buffer.add(3)) };
                let register = u32::from_be_bytes([0, hi, mid, lo]);
                if register > MAX_REGISTER || size != 1 {
                    return Err(());
                }
                if len == 4 {
                    // The stock read helper still calls RECEIVE if its selector fails.
                    self.bus = Bus::Selected(register);
                } else {
                    self.bus = Bus::Transferred;
                    if !inject {
                        self.record(
                            WRITE | (register << 8) | u32::from(unsafe { *buffer.add(4) }),
                        )?;
                    }
                }
            }
            (7, Bus::Selected(register), 1) => {
                self.bus = Bus::Transferred;
                if !inject {
                    let value = self.readback(register)?;
                    self.record(READ | (register << 8) | u32::from(value))?;
                    unsafe { *buffer = value };
                }
            }
            _ => return Err(()),
        }
        if inject { Err(()) } else { Ok(()) }
    }
}

fn on_stack(address: usize, size: usize) -> bool {
    (STACK_START..STACK_END).contains(&address) && size <= STACK_END - address
}

/// # Safety
/// Called serially by the stock shims during a test, with their saved argument
/// frame on the reserved menu stack.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn stock_service(index: u32, args: *const u32) -> u32 {
    // The linker provides aligned scratch RAM, cleared by stock_test.
    let state = unsafe { &mut *(&raw mut __stock_state).cast::<Recorder>() };
    let size = if matches!(index, 6 | 7) { 28 } else { 24 };
    let result = if !args.is_aligned() || !on_stack(args as usize, size) {
        Err(())
    } else if matches!(index, 6 | 7) {
        state.transfer(index, args)
    } else {
        let (a, b, c) = unsafe { (*args, *args.add(1), *args.add(2)) };
        match index {
            0..=2 if state.bus == Bus::Closed && a <= 2 && b < 32 && c <= 1 => {
                state.record(GPIO | (index << 16) | (a << 12) | (b << 4) | c)
            }
            3..=4 if state.bus == Bus::Closed && a <= 0xffff => {
                state.record(DELAY | (index << 16) | a)
            }
            5 if state.bus == Bus::Closed && (a, b, c) == (5, u32::from(ADDRESS) << 1, 400) => {
                state.bus = Bus::Open;
                Ok(())
            }
            8 if state.bus == Bus::Transferred && a == 5 => {
                state.bus = Bus::Closed;
                Ok(())
            }
            9 => Ok(()),
            _ => Err(()),
        }
    };
    if result.is_err() {
        state.failed = true;
        u32::MAX
    } else {
        0
    }
}

#[inline(never)]
#[unsafe(no_mangle)]
pub extern "C" fn stock_test(filter: u32, gain: u32, balance: u32, fail_at: u32) -> u32 {
    let scratch = (&raw mut __stock_state).cast::<u8>();
    let state = scratch.cast::<Recorder>();
    unsafe { ptr::write_bytes(scratch, 0, STATE_SIZE) };
    if (filter | gain | balance) > u32::from(u8::MAX) {
        return 0;
    }
    unsafe {
        *scratch.add(0x244) = filter as u8;
        *scratch.add(0x245) = gain as u8;
        *scratch.add(0x24d) = balance as u8;
        (*state).fail_at = fail_at;

        stock_start();
        (*state).failed |= (*state).bus != Bus::Closed;
        stock_stop();
        u32::from(!(*state).failed && (*state).bus == Bus::Closed)
    }
}

pub fn run() -> bool {
    if stock_test(0, 0, 12, 0) != 1 {
        return false;
    }
    // Interrupts are masked and all assembly calls have returned. Compare
    // the default 65 events to the pinned successful transcript. The word
    // checksum detects drift, it is not an authentication mechanism.
    let state = unsafe { &*(&raw const __stock_state).cast::<Recorder>() };
    let events = &state.events[..65];
    if state.count != 65 || FORMAT.len() != 15 {
        return false;
    }
    // The stock format block must agree exactly with the board driver's
    // allowlist. Never forward the stock power, GPIO or volume operations.
    for (&(reg, value), &word) in FORMAT.iter().zip(&events[10..25]) {
        if word != WRITE | (reg << 8) | u32::from(value) {
            return false;
        }
    }
    events
        .iter()
        .fold(0x811c9dc5_u32, |h, &word| (h ^ word).wrapping_mul(16777619))
        == 0x3b6cfc0d
}
