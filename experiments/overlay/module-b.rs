#![no_std]
#![no_main]

#[path = "panic.rs"]
mod panic;

#[unsafe(no_mangle)]
pub extern "C" fn overlay_entry(left: i32, right: i32) -> u32 {
    left.unsigned_abs().max(right.unsigned_abs())
}
