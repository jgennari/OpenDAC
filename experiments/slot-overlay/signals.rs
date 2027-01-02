//! Private Virtual Nano layout. No player, IRQs, DMA or competing storage owner.
use super::{Emmc, HEADER, PrimarySlot, abi::crc32, bus, publish, signal_abi::*};
use core::arch::asm;

include!(concat!(env!("OVERLAY_DIR"), "/signals.rs"));
const STATE: *mut u8 = 0x03020000 as _;
const STATE_BYTES: u32 = 512;
const OUTPUT: *mut Block = 0x03010000 as _;
const SERVICES: *mut u32 = 0x03004020 as _;

fn clear() {
    // No module is live. Revoke partial copies and opaque state together.
    unsafe {
        core::ptr::write_bytes(BASE as *mut u8, 0, CAPACITY as usize);
        core::ptr::write_bytes(STATE, 0, STATE_BYTES as usize);
        asm!("dsb sy", "isb sy", options(nostack));
    }
}

fn load(kind: u32) -> Result<Image, u32> {
    let [len, checksum] = EXPECTED[(kind - 1) as usize];
    let mut dev = Emmc::open(bus()).ok_or(1u32)?;
    let result = (|| {
        let mut scratch = [0; 512];
        let mut slot = PrimarySlot::verify(&mut dev, HEADER, &mut scratch).map_err(|_| 2u32)?;
        if len > CAPACITY {
            return Err(5);
        }
        // Exclusive until this closure returns. No reference survives dispatch.
        let dst = unsafe { core::slice::from_raw_parts_mut(BASE as *mut u8, len as usize) };
        let start = 2048 + (kind - 1) * (CAPACITY / 512);
        for (i, part) in dst.chunks_mut(512).enumerate() {
            slot.read_sector(start + i as u32, &mut scratch)
                .map_err(|_| 3u32)?;
            part.copy_from_slice(&scratch[..part.len()]);
        }
        if crc32(dst.iter().map(|b| unsafe { core::ptr::read_volatile(b) })) != checksum {
            return Err(6);
        }
        Image::parse(kind, dst)
            .filter(|image| {
                image.state_bytes <= STATE_BYTES && (STATE as u32).is_multiple_of(image.state_align)
            })
            .ok_or(5)
    })();
    publish(4, result.as_ref().err().copied().unwrap_or(0));
    if !dev.release() {
        return Err(7);
    }
    result
}

extern "C" fn service(_: u32) {
    // Single foreground caller. Only the host observes this mailbox.
    unsafe {
        SERVICES.write_volatile(SERVICES.read_volatile() + 1);
    }
}

fn exercise(n: usize, kind: u32, id: u32, hz: u32) -> Result<u32, u32> {
    let image = load(kind)?;
    let request = Request {
        id,
        hz,
        flags: 0,
        service_context: 0,
    };
    type Init = unsafe extern "C" fn(*mut u8, u32, u32, u32) -> u32;
    type Render = unsafe extern "C" fn(
        *mut u8,
        *const Request,
        *mut Block,
        Option<extern "C" fn(u32)>,
    ) -> u32;
    // Only paired, locally built SIG1 images. The validated odd offsets
    // point into the copy, and the three output blocks precede BASE.
    unsafe {
        asm!("dsb sy", "isb sy", options(nostack));
        let init: Init = core::mem::transmute(BASE + image.init);
        let render: Render = core::mem::transmute(BASE + image.render);
        if init(STATE, STATE_BYTES, id, hz) != 0 {
            return Err(8);
        }
        let frames = render(STATE, &request, OUTPUT.add(n), Some(service));
        if frames != FRAMES as u32 {
            return Err(9);
        }
        Ok(frames)
    }
}

pub fn run() -> Result<(), u32> {
    clear();
    for (n, (kind, id, hz)) in [(SUSTAINED, 1, 440), (FINITE, 12, 0), (SUSTAINED, 1, 440)]
        .into_iter()
        .enumerate()
    {
        let result = exercise(n, kind, id, hz);
        clear();
        publish(n + 1, result?);
    }
    Ok(())
}
