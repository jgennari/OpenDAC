#![no_std]
#![no_main]

#[path = "src/abi.rs"]
mod abi;
#[path = "panic.rs"]
mod panic;

use abi::*;

type Overlay = unsafe extern "C" fn(i32, i32) -> u32;

// These addresses are mapped by the proof bus. Flash and the execution window
// use volatile accesses so validation observes the bytes actually transferred.
fn word(address: u32) -> u32 {
    unsafe { (address as *const u32).read_volatile() }
}

fn byte(address: u32) -> u8 {
    unsafe { (address as *const u8).read_volatile() }
}

fn store(offset: u32, value: u8) {
    unsafe { ((WINDOW + offset) as *mut u8).write_volatile(value) }
}

fn report(offset: u32, value: u32) {
    unsafe { ((PORT + offset) as *mut u32).write_volatile(value) }
}

fn sync_instructions() {
    unsafe { core::arch::asm!("dsb sy", "isb sy", options(nostack, preserves_flags)) }
}

fn validate_and_copy(flash: u32, id: u32) -> Result<u32, Reject> {
    if word(flash) != MAGIC {
        return Err(Reject::Magic);
    }
    if word(flash + 4) != VERSION {
        return Err(Reject::Abi);
    }
    if word(flash + 8) != id {
        return Err(Reject::Identity);
    }
    let length = word(flash + 12);
    if !(2..=WINDOW_BYTES).contains(&length) || length % 2 != 0 {
        return Err(Reject::Length);
    }
    let entry = word(flash + 16);
    if entry != ENTRY {
        return Err(Reject::Entry);
    }
    let checksum = word(flash + 20);

    for offset in 0..length {
        store(offset, byte(flash + HEADER_BYTES + offset));
    }
    for offset in length..WINDOW_BYTES {
        store(offset, 0);
    }

    if crc32((0..length).map(|offset| byte(WINDOW + offset))) != checksum {
        return Err(Reject::Checksum);
    }
    Ok(entry)
}

#[inline(never)]
fn invoke(flash: u32, id: u32, left: i32, right: i32) -> Result<u32, Reject> {
    report(0, START + id);
    let entry = match validate_and_copy(flash, id) {
        Ok(entry) => entry,
        Err(error) => {
            for offset in 0..WINDOW_BYTES {
                store(offset, 0);
            }
            sync_instructions();
            return Err(error);
        }
    };

    sync_instructions();
    report(0, READY + id);
    // SAFETY: The validated image uses ABI 1, fits the execution window and
    // has its fixed Thumb entry at offset 1. The caller is single-threaded
    // and owns the window until the synchronous call returns.
    let function: Overlay = unsafe { core::mem::transmute((WINDOW + entry) as usize) };
    Ok(unsafe { function(left, right) })
}

#[unsafe(no_mangle)]
extern "C" fn _start() -> ! {
    let left = word(PORT + 8) as i32;
    let right = word(PORT + 12) as i32;
    for (flash, id) in [(FLASH_A, 1), (FLASH_B, 2), (FLASH_A, 1)] {
        match invoke(flash, id, left, right) {
            Ok(result) => report(4, result),
            Err(error) => {
                report(0, FAULT + error as u32);
                halt();
            }
        }
    }
    report(0, DONE);
    halt();
}

fn halt() -> ! {
    loop {
        unsafe { core::arch::asm!("wfi", options(nostack, preserves_flags)) };
    }
}
