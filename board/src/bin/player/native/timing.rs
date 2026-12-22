use super::{Arena, FAT_OFFSET, Scratch};
use opendac_board::registers::{
    CRU_BASE, DMA_BASE, GRF_GPIO1A_IOMUX, GRF_GPIO2A_IOMUX, I2S1_BASE, SYSTICK_CTRL,
};
use opendac_board::{clocks::playback::Rate, panel_bus::Registers};

const CTRL: u32 = SYSTICK_CTRL;
const LOAD: u32 = CTRL + 4;
const VAL: u32 = CTRL + 8;
const MASK: u32 = 0xff_ffff;
const CYCLES_PER_US: u32 = 48;

pub(super) struct Mmio;

impl Registers for Mmio {
    fn read(&mut self, addr: u32) -> u32 {
        read(addr)
    }

    fn write(&mut self, addr: u32, value: u32) {
        // SAFETY: route and DMA drivers provide aligned addresses; their ordering
        // barriers serialize SRAM publication and DMA completion.
        #[expect(unsafe_code)]
        unsafe {
            (addr as *mut u32).write_volatile(value)
        };
    }
}

fn read(addr: u32) -> u32 {
    // SAFETY: only aligned, accessible registers are read by this private adapter.
    #[expect(unsafe_code)]
    unsafe {
        (addr as *const u32).read_volatile()
    }
}

pub(super) fn tx_running() -> bool {
    read(I2S1_BASE + 0x1c) & 7 == 1
}

pub(super) fn ready() -> bool {
    // ENABLE + CPU clock, TICKINT clear, full 24-bit reload.
    read(CTRL) & 7 == 5 && read(LOAD) == MASK && read(VAL) != read(VAL)
}

pub(super) fn verify(rate: Option<Rate>) -> bool {
    rate.is_some() && ready()
}

#[repr(C)]
pub(super) struct Timer {
    last: u32,
    ticks: u32,
    us: u32,
}

pub(super) fn arena() -> *mut Arena {
    // SAFETY: the linker reserves the aligned codec arena through FAT_OFFSET.
    #[expect(unsafe_code)]
    unsafe extern "C" {
        static mut __flac_frame: [u32; FAT_OFFSET / size_of::<u32>()];
    }
    (&raw mut __flac_frame).cast()
}

fn scratch() -> *mut Scratch {
    // SAFETY: the scratch field lies inside the linker reservation.
    #[expect(unsafe_code)]
    unsafe {
        &raw mut (*arena()).scratch
    }
}

pub(super) fn rebase() {
    // SAFETY: only Core A foreground accesses this timer field.
    #[expect(unsafe_code)]
    unsafe {
        (*scratch()).timer.last = ticks()
    };
}

pub(super) fn ticks() -> u32 {
    read(VAL)
}

pub(super) fn elapsed_ticks(start: u32, now: u32) -> u32 {
    start.wrapping_sub(now) & MASK
}

pub(super) fn now_us() -> u32 {
    // SAFETY: exclusive Core A foreground use only, disjoint from DMA and staging.
    #[expect(unsafe_code)]
    let t = unsafe { &mut (*scratch()).timer };
    let next = ticks();
    let cycles = elapsed_ticks(t.last, next) + t.ticks;
    t.last = next;
    t.ticks = cycles % CYCLES_PER_US;
    t.us = t.us.wrapping_add(cycles / CYCLES_PER_US);
    t.us
}

pub(super) fn settle() {
    // SAFETY: the loop only uses its scratch register and flags.
    // 240 iterations at >=1 cycle each. Core A stays at 48 MHz.
    #[expect(unsafe_code)]
    unsafe {
        core::arch::asm!(
            "2:",
            "subs {count}, #1",
            "bne 2b",
            count = inout(reg) 240u32 => _,
            options(nomem, nostack),
        );
    }
}

pub(super) fn audio_idle() -> bool {
    use opendac_board::registers::{GPIO_EXT_PORT_OFFSET, GPIO1_BASE, GPIO2_BASE};

    // Same clock/reset guards as the DMA and codec backends, before touching
    // either peripheral. Handoff capture has already checked the GRF bus.
    read(CRU_BASE + 0x9c) & (1 << 13) == 0
        && read(CRU_BASE + 0xa0) & 4 == 0
        && read(CRU_BASE + 0xa4) & (1 << 5) == 0
        && read(CRU_BASE + 0xc0) & 16 == 0
        && read(CRU_BASE + 0xc4) & 1 == 0
        && read(DMA_BASE + 0x3a0) & 0x3f == 0
        && read(I2S1_BASE + 0x1c) & 7 == 0
        && read(I2S1_BASE + 0x20) & 3 == 0
        && read(I2S1_BASE + 0xc) & 0x3f00_003f == 0
        && read(I2S1_BASE + 0x10) & 0x0100_0100 == 0
        && read(GRF_GPIO1A_IOMUX) & 0x03ff == 0
        && read(GRF_GPIO2A_IOMUX) & 0x0030 == 0
        && read(GPIO1_BASE + 4) & 0x1e == 0
        && (read(GPIO1_BASE) | read(GPIO1_BASE + GPIO_EXT_PORT_OFFSET)) & (1 << 4) == 0
        && (read(GPIO2_BASE) | read(GPIO2_BASE + GPIO_EXT_PORT_OFFSET) | read(GPIO2_BASE + 4))
            & (1 << 2)
            == 0
}
