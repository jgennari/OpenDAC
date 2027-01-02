#![no_std]
#![no_main]

#[path = "panic.rs"]
mod panic;

#[unsafe(no_mangle)]
pub extern "C" fn overlay_entry(left: i32, right: i32) -> u32 {
    // Compute floor((left + right) / 2) without overflowing i32.
    ((left & right) + ((left ^ right) >> 1)) as u32
}
