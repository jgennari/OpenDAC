//! Synchronous LiveTools only. Never swap with an active producer.
#![allow(unsafe_code)]
use super::media::Bus;
use core::{arch::asm, mem::MaybeUninit, ptr};
use opendac::{
    signal::Signal,
    signal_store::{EXTENT, OFFSET, crc32},
};
use opendac_board::emmc::{Emmc, app_slot::PrimarySlot};
#[allow(dead_code)]
#[path = "../../../../experiments/signal-overlay/src/abi.rs"]
mod abi;
use abi::{BASE, Block, Image, Request};

// The host packer reads these sections. Neither occupies target RAM.
#[used]
#[unsafe(link_section = ".sig_store")]
static STORE: [u8; 32768] = *include_bytes!("../../../../target/signal-overlay/store");
#[used]
#[unsafe(link_section = ".sig_header")]
static HOST_HEADER: [u8; 512] = *include_bytes!("../../../../target/signal-overlay/header");
pub(crate) static HEADER: &[u8; 512] = include_bytes!("../../../../target/signal-overlay/header");
static CATALOG: [u8; 24] = *include_bytes!("../../../../target/signal-overlay/catalog");

const STATE: usize = 0x0301f400;
const SIZE: usize = 144;
#[repr(C, align(8))]
pub(super) struct Live {
    state: MaybeUninit<[u8; SIZE]>,
    render: u32,
    kind: u32,
}

fn request(signal: Signal) -> (u32, u32) {
    use Signal::*;
    match signal {
        Sine(h) => (1, h),
        Square(h) => (2, h),
        Triangle(h) => (3, h),
        Saw(h) => (4, h),
        Left => (5, 0),
        Right => (6, 0),
        InPhase => (7, 0),
        AntiPhase => (8, 0),
        White => (9, 0),
        Pink => (10, 0),
        Brown => (11, 0),
        Linear => (12, 0),
        Log => (13, 0),
        BenchTest => (14, 0),
    }
}

// Keep storage scratch off the module call stack. The input arena is
// exclusively held by LiveTools and has 8192 bytes before FAT.
#[inline(never)]
fn load(kind: u32) -> Result<(Image, [u32; 3]), u8> {
    let mut dev =
        Emmc::open_tools(Bus::new()).map_err(|retired| if retired { 0xe1u8 } else { 0xe7 })?;
    let result = (|| {
        let scratch = unsafe { &mut *((STATE + 512) as *mut [u8; 512]) };
        let mut slot = PrimarySlot::verify(&mut dev, HEADER, scratch).map_err(|_| 0xe2u8)?;
        let index = kind as usize - 1;
        let word = |p| u32::from_le_bytes(CATALOG[p..p + 4].try_into().unwrap());
        let len = word(8 + index * 8) as usize;
        if !(34..=EXTENT).contains(&len) {
            return Err(0xe3);
        }
        let dst = unsafe { core::slice::from_raw_parts_mut(BASE as *mut u8, len) };
        let start = (OFFSET + index * EXTENT) / 512;
        for (i, part) in dst.chunks_mut(512).enumerate() {
            slot.read_sector((start + i) as u32, scratch)
                .map_err(|_| 0xe4u8)?;
            part.copy_from_slice(&scratch[..part.len()]);
        }
        unsafe {
            asm!("dsb sy", options(nostack));
        }
        if crc32(dst) != word(12 + index * 8) {
            return Err(0xe5);
        }
        Image::parse(kind, dst)
            .filter(|v| v.state_bytes == SIZE as u32 && v.state_align == 8)
            .map(|v| (v, [kind, len as u32, word(12 + index * 8)]))
            .ok_or(0xe6)
    })();
    if !dev.release() {
        return Err(0xe7);
    }
    result
}

extern "C" fn service(context: u32) {
    // A stack-local reference passed synchronously, never retained by SIG1.
    unsafe {
        (&mut *(context as *mut &mut dyn FnMut()))();
    }
}

impl Live {
    // Caller owns the proved native arena and excludes music, USB and DMA.
    pub(super) unsafe fn clear() {
        unsafe {
            ptr::write_bytes(BASE as *mut u8, 0, EXTENT);
            ptr::write_bytes(STATE as *mut u8, 0, 1024);
            asm!("dsb sy", "isb sy", options(nostack));
        }
    }
    pub(super) unsafe fn init(signal: Signal, state: *mut Live) -> Result<[u32; 3], u8> {
        if state as usize != STATE {
            return Err(0xe0);
        }
        let (id, hz) = request(signal);
        let kind = if id <= 8 { 1 } else { 2 };
        unsafe {
            Self::clear();
        }
        let result = load(kind).and_then(|(image, report)| {
            // Build-pinned, copy-checked, in-range Thumb offsets. The controller
            // has retired before the first instruction from the window.
            unsafe {
                asm!("dsb sy", "isb sy", options(nostack));
                let init: unsafe extern "C" fn(*mut Live, u32, u32, u32) -> u32 =
                    core::mem::transmute(BASE + image.init);
                if init(state, SIZE as u32, id, hz) != 0 {
                    return Err(0xe8);
                }
                ptr::addr_of_mut!((*state).render).write(BASE + image.render);
                ptr::addr_of_mut!((*state).kind).write(kind);
            }
            Ok(report)
        });
        if result.is_err() {
            unsafe {
                Self::clear();
            }
        }
        result
    }
    pub(super) fn render_serviced(
        &mut self,
        desired: Signal,
        paused: bool,
        stop: bool,
        out: &mut Block,
        mut capture: &mut dyn FnMut(),
    ) -> (usize, bool) {
        let (id, hz) = request(desired);
        let req = Request {
            id,
            hz,
            flags: paused as u32 | ((stop as u32) << 1),
            service_context: (&raw mut capture) as u32,
        };
        type Render = unsafe extern "C" fn(
            *mut Live,
            *const Request,
            *mut Block,
            Option<extern "C" fn(u32)>,
        ) -> u32;
        // Only a successful init publishes this session. Retirement erases it.
        let answer = unsafe {
            let call: Render = core::mem::transmute(self.render);
            call(self, &req, out, Some(service))
        };
        let count = (answer & !abi::DRAIN) as usize;
        if count > abi::FRAMES {
            return (0, true);
        }
        (count, answer & abi::DRAIN != 0)
    }
}
