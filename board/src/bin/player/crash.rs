//! Terminal panic dispatch and Core A exception capture before audio cleanup.
#![deny(unsafe_code)]

use core::arch::asm;
use opendac::{
    device_protocol::{Report, crash as wire},
    nano_layout as layout,
};
use opendac_board::panel_bus::Registers;

// The entry reads SP registers before switching to the linker-reserved stack.
#[expect(unsafe_code)]
mod entry {
    core::arch::global_asm!(
    r#"
    .section .text.player_crash, "ax"
    .thumb
    .global fault
    .type fault,%function
    .thumb_func
fault:
    mov r2, lr
    mrs r3, ipsr
    b player_crash_entry
    .size fault, . - fault

    .global player_crash_entry
    .type player_crash_entry,%function
    .thumb_func
player_crash_entry:
    cpsid i
    cpsid f
    // The CAL mirror keeps the PC-relative branch to its own fault vector.
    // Identify the core before loading or switching to Core A's stack.
    ldr r12, ={cpu_id}
    ldr.w r12, [r12]
    cmp.w r12, #0
    bne.w opendac_decode_core_fault
    mrs r0, msp
    mrs r1, psp
    // An NMI interrupting the emergency stack must not overwrite the record.
    ldr r12, =__crash_stack_top
    cmp r0, r12
    bhi 1f
    ldr r12, =__crash_base
    cmp r0, r12
    bhs player_crash_park
1:
    ldr r12, =__crash_stack_top
    msr msp, r12
    mov.w r12, #0
    msr control, r12
    isb
    b {capture}
    .size player_crash_entry, . - player_crash_entry

    .global player_crash_park
    .type player_crash_park,%function
    .thumb_func
player_crash_park:
    b player_crash_park
    .size player_crash_park, . - player_crash_park
    "#,
        capture = sym super::capture,
        cpu_id = const opendac_board::registers::GRF_BASE + 0xfc,
    );
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    // SAFETY: the assembly records the current link and SPs, switches stacks, and never returns.
    #[expect(unsafe_code)]
    unsafe {
        asm!(
            "mov r2, lr",
            "mrs r3, ipsr",
            "orr r3, r3, #{panic}",
            "b player_crash_entry",
            panic = const wire::PANIC,
            options(noreturn, nostack),
        )
    }
}

const MAGIC: u32 = u32::from_le_bytes(*b"ODC1");
const RECORD: u32 = layout::CRASH_BASE;
const CHECKSUM: u32 = RECORD + 4;
const AUDIO: u32 = RECORD + 8;
const WORDS: u32 = RECORD + 12;
const SESSION: u32 = RECORD + layout::CRASH_SESSION_OFFSET;
const _: () = assert!(WORDS + wire::WORDS as u32 * 4 == SESSION);

#[repr(u32)]
pub(super) enum SessionMode {
    Control = 1,
    LocalPlayback = 2,
    UsbDac = 3,
    UsbFile = 4,
}

/// Foreground session transitions publish one aligned word for the crash path.
pub(super) fn set_session_mode(mode: SessionMode) {
    write(SESSION, mode as u32);
}

pub(super) struct LocalSession;

pub(super) fn local_session() -> LocalSession {
    set_session_mode(SessionMode::LocalPlayback);
    LocalSession
}

impl Drop for LocalSession {
    fn drop(&mut self) {
        set_session_mode(SessionMode::Control);
    }
}

const SCB: u32 = opendac_board::registers::SCB_BASE;
const STACK_ERRORS: u32 = (3 << 3) | (3 << 11);
const GPIO_CLOCK: u32 = opendac_board::registers::CRU_BASE + 0xa4;
const MUTE_ATTEMPTED: u16 = 1 << 5;
const MUTE_VERIFIED: u16 = 1 << 6;
const AUDIO_STARTED: u16 = 1 << 7;

fn read(address: u32) -> u32 {
    // SAFETY: all callers select aligned mapped MMIO, the reserved SRAM, or an in-range frame.
    #[expect(unsafe_code)]
    unsafe {
        (address as *const u32).read_volatile()
    }
}

fn write(address: u32, value: u32) {
    // SAFETY: all callers select aligned writable words in reserved SRAM or documented MMIO.
    #[expect(unsafe_code)]
    unsafe {
        (address as *mut u32).write_volatile(value)
    }
}

fn barrier() {
    // SAFETY: complete memory transfers before publishing the record or parking.
    #[expect(unsafe_code)]
    unsafe {
        asm!("dsb sy", options(nostack, preserves_flags))
    }
}

fn checksum() -> u32 {
    (WORDS..WORDS + wire::WORDS as u32 * 4)
        .step_by(4)
        .fold(MAGIC, |sum, address| {
            (sum ^ read(address)).wrapping_mul(0x0100_0193)
        })
}

fn store_audio(flags: u16) {
    write(AUDIO, u32::from(flags) | (u32::from(!flags) << 16));
    barrier();
}

fn frame_address(msp: u32, psp: u32, exc_return: u32, cfsr: u32) -> Option<u32> {
    let (address, floor, top) = match exc_return {
        0xffff_fff1 | 0xffff_fff9 => (msp, layout::STACK_FLOOR, layout::STACK_TOP),
        0xffff_fffd => (psp, layout::PROCESS_STACK_FLOOR, layout::PROCESS_STACK_TOP),
        _ => return None,
    };
    (cfsr & STACK_ERRORS == 0 && address & 3 == 0 && (floor..=top - 32).contains(&address))
        .then_some(address)
}

extern "C" fn capture(msp: u32, psp: u32, link: u32, source: u32) -> ! {
    write(RECORD, 0);
    barrier();
    let cfsr = read(SCB + 0x28);
    let mut metadata = wire::FORMAT | source | (read(SESSION) & 0xf) << 12;
    write(WORDS + 4, cfsr);
    write(WORDS + 8, read(SCB + 0x2c));
    write(WORDS + 12, read(SCB + 0x34));
    write(WORDS + 16, read(SCB + 0x38));
    write(WORDS + 20, msp);
    write(WORDS + 24, psp);

    let panic = source & wire::PANIC != 0;
    let frame = if panic {
        None
    } else {
        frame_address(msp, psp, link, cfsr)
    };
    if frame.is_some() {
        metadata |= wire::FRAME_VALID;
        if link == 0xffff_fffd {
            metadata |= wire::FRAME_PSP;
        }
    }
    for offset in (0..32).step_by(4) {
        let word = match frame {
            Some(frame) => read(frame + offset),
            None if panic && offset == 24 => link,
            None => 0,
        };
        write(WORDS + 28 + offset, word);
    }
    write(WORDS, metadata);
    write(CHECKSUM, checksum());
    store_audio(0);
    write(RECORD, MAGIC);
    barrier();

    store_audio(AUDIO_STARTED);
    let mut audio = AUDIO_STARTED | opendac_board::i2s::dma::fault_halt(&mut Mmio);
    store_audio(audio);
    if read(GPIO_CLOCK) & (1 << 5) == 0 && super::dac_control::fault_codec_awake() {
        audio |= MUTE_ATTEMPTED;
        store_audio(audio);
        if super::native_output::exception_mute() {
            store_audio(audio | MUTE_VERIFIED);
        }
    }

    // SAFETY: terminal assembly loop on the reserved stack with interrupts masked.
    #[expect(unsafe_code)]
    unsafe {
        asm!("b player_crash_park", options(noreturn, nostack))
    }
}

struct Mmio;

impl Registers for Mmio {
    fn read(&mut self, address: u32) -> u32 {
        read(address)
    }

    fn write(&mut self, address: u32, value: u32) {
        write(address, value);
    }
}

#[inline(never)]
pub(super) fn response(request: &Report) -> Option<Report> {
    let operation = wire::operation(request)?;
    let mut reply = wire::response(request, None);
    match operation {
        wire::Operation::Read => {
            if read(RECORD) == MAGIC
                && read(WORDS) >> 24 == wire::FORMAT >> 24
                && read(CHECKSUM) == checksum()
            {
                for (address, bytes) in (WORDS..).step_by(4).zip(reply[4..].chunks_exact_mut(4)) {
                    bytes.copy_from_slice(&read(address).to_le_bytes());
                }
                let audio = read(AUDIO);
                let flags = audio as u16;
                if (audio >> 16) as u16 == !flags {
                    reply[6] = flags as u8;
                }
            }
        }
        wire::Operation::Clear => {
            write(RECORD, 0);
            barrier();
        }
    }
    Some(reply)
}
