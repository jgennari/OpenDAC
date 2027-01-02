pub const WINDOW: u32 = 0x0302_2000;
pub const WINDOW_BYTES: u32 = 4096;
#[cfg(test)]
pub const RESIDENT: u32 = 0x0305_0000;
#[cfg(test)]
pub const STACK_TOP: u32 = 0x2000_1000;
pub const FLASH_A: u32 = 0x1000_0000;
pub const FLASH_B: u32 = 0x1000_2000;
pub const PORT: u32 = 0x4000_0000;

pub const MAGIC: u32 = 0x3152_564f;
pub const VERSION: u32 = 1;
pub const ENTRY: u32 = 1;
pub const HEADER_BYTES: u32 = 24;

pub const START: u32 = 0x10;
pub const READY: u32 = 0x20;
pub const FAULT: u32 = 0x30;
pub const DONE: u32 = 0x40;

#[repr(u32)]
#[derive(Clone, Copy, Debug)]
pub enum Reject {
    Magic = 1,
    Abi,
    Identity,
    Length,
    Entry,
    Checksum,
}

pub fn crc32(bytes: impl Iterator<Item = u8>) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}
