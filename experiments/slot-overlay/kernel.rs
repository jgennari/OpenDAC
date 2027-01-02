//! Virtual Nano only. No interrupts or other storage owners in this proof.
#![no_std]
#![no_main]
#[cfg(not(any(storage_probe, signal_storage)))]
use core::arch::asm;
use core::arch::global_asm;
#[cfg(storage_probe)]
mod probe;
use opendac_board::{
    emmc::{Emmc, app_slot::PrimarySlot},
    sd::Registers,
};
global_asm!(
    r#"
.section .vectors,"a"
.word 0x03004000
.word Reset
.rept 5
.word Fault
.endr
.space 16
.word Fault, Fault, 0
.rept 242
.word Fault
.endr
"#
);

#[unsafe(no_mangle)]
pub extern "C" fn Fault() -> ! {
    finish(98)
}

struct Bus {
    last: u32,
    ticks: u32,
    micros: u32,
}
impl Registers for Bus {
    fn read32(&mut self, a: u32) -> u32 {
        // Fixed MMIO addresses from the SDMMC1 driver and SysTick below.
        unsafe { (a as *const u32).read_volatile() }
    }
    fn write32(&mut self, a: u32, v: u32) {
        unsafe { (a as *mut u32).write_volatile(v) }
    }
    fn now_us(&mut self) -> u32 {
        let current = self.read32(0xe000e018);
        self.ticks += self.last.wrapping_sub(current) & 0xffffff;
        self.last = current;
        self.micros = self.micros.wrapping_add(self.ticks / 48);
        self.ticks %= 48;
        self.micros
    }
}
fn publish(index: usize, value: u32) {
    // Private test mailbox in unused SYSRAM0, above the initial stack.
    unsafe { (0x03004000 as *mut u32).add(index).write_volatile(value) }
}
fn finish(code: u32) -> ! {
    publish(0, code);
    loop {
        core::hint::spin_loop()
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    finish(99)
}

const HEADER: &[u8; 512] = include_bytes!(concat!(env!("OVERLAY_DIR"), "/header"));
#[cfg(not(any(storage_probe, signal_storage)))]
include!(concat!(env!("OVERLAY_DIR"), "/records.rs"));

#[cfg(not(storage_probe))]
#[allow(dead_code)]
#[path = "../overlay/src/abi.rs"]
mod abi;

// Only the resident caller can request an image. Never branch to a value from media.
#[cfg(not(any(storage_probe, signal_storage)))]
fn invoke(slot: &mut PrimarySlot<Bus>, id: usize, sector: &mut [u8; 512]) -> Result<u32, u32> {
    let start = 2048 + ((id - 1) * 9) as u32;
    slot.read_sector(start, sector).map_err(|_| 3u32)?;
    let descriptor = &RECORDS[id - 1];
    if &sector[..24] != descriptor {
        return Err(4);
    }
    let length = u32::from_le_bytes(descriptor[12..16].try_into().unwrap()) as usize;
    if !(2..=4096).contains(&length) || length % 2 != 0 {
        return Err(5);
    }
    // Exclusive for this synchronous call. The modules neither retain nor return pointers.
    let dst = unsafe {
        core::slice::from_raw_parts_mut(abi::WINDOW as *mut u8, abi::WINDOW_BYTES as usize)
    };
    let mut offset = 24;
    let mut loaded = 0;
    let mut lba = start;
    while loaded < length {
        let size = (512 - offset).min(length - loaded);
        dst[loaded..loaded + size].copy_from_slice(&sector[offset..offset + size]);
        loaded += size;
        if loaded < length {
            lba += 1;
            slot.read_sector(lba, sector).map_err(|_| 3u32)?;
            offset = 0;
        }
    }
    if abi::crc32(
        dst[..length]
            .iter()
            .map(|b| unsafe { core::ptr::read_volatile(b) }),
    )
    .to_le_bytes()
        != descriptor[20..24]
    {
        return Err(6);
    }
    // Firmware and modules are paired at build time. CRC covers accidental corruption only.
    unsafe {
        asm!("dsb sy", "isb sy", options(nostack));
        let call: unsafe extern "C" fn(i32, i32) -> u32 =
            core::mem::transmute((abi::WINDOW + abi::ENTRY) as usize);
        Ok(call(if id == 3 { 1000 } else { 12 }, -5))
    }
}
#[cfg(not(any(storage_probe, signal_storage)))]
fn clear() {
    // Erase on exit, including partial loads, before publishing any result.
    unsafe {
        core::ptr::write_bytes(abi::WINDOW as *mut u8, 0, abi::WINDOW_BYTES as usize);
        asm!("dsb sy", "isb sy", options(nostack));
    }
}
#[cfg(signal_storage)]
#[allow(dead_code)]
#[path = "../signal-overlay/src/abi.rs"]
mod signal_abi;
#[cfg(signal_storage)]
mod signals;

fn bus() -> Bus {
    let mut bus = Bus {
        last: 0,
        ticks: 0,
        micros: 0,
    };
    bus.write32(0xe000e014, 0xffffff);
    bus.write32(0xe000e018, 0);
    bus.write32(0xe000e010, 5);
    bus
}

#[cfg(signal_storage)]
use signals::run;

#[cfg(not(signal_storage))]
fn run() -> Result<(), u32> {
    let mut dev = Emmc::open(bus()).ok_or(1u32)?;
    let result = (|| {
        let mut scratch = [0; 512];
        let mut slot = PrimarySlot::verify(&mut dev, HEADER, &mut scratch).map_err(|_| 2u32)?;
        #[cfg(storage_probe)]
        {
            probe::check(&mut slot, &mut scratch)
        }
        #[cfg(not(any(storage_probe, signal_storage)))]
        {
            clear();
            for (n, id) in [1, 2, 3, 1].into_iter().enumerate() {
                let answer = invoke(&mut slot, id, &mut scratch);
                clear();
                publish(1 + n, answer?);
            }
            Ok(())
        }
    })();
    #[cfg(storage_probe)]
    publish(3, result.as_ref().err().copied().unwrap_or(0));
    if !dev.release() {
        return Err(7);
    }
    result
}
#[unsafe(no_mangle)]
pub extern "C" fn Reset() -> ! {
    finish(run().err().unwrap_or(42))
}
