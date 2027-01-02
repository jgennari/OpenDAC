#![no_std]
#![no_main]

#[path = "../overlay/panic.rs"]
mod panic;

// Execute production oscillator code including the sine table, with no DAC access.
// Return a digest of 48 samples so the host can compare independently.
#[unsafe(no_mangle)]
pub extern "C" fn overlay_entry(hz: i32, seed: i32) -> u32 {
    let Some(mut tone) = opendac::Tone::new(hz as u32) else {
        return 0;
    };
    let mut block = [0i16; 48];
    tone.render(&mut block);
    block
        .into_iter()
        .fold(seed as u32, |v, s| v.rotate_left(5) ^ s as u32)
}
