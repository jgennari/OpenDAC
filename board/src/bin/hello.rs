#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

#[cfg(all(feature = "ack", not(feature = "txproof")))]
#[path = "hello/ack.rs"]
mod ack;

#[cfg(all(feature = "snapshot", not(any(feature = "ack", feature = "txproof"))))]
#[path = "hello/snapshot.rs"]
mod snapshot;

#[cfg(all(
    feature = "pcm",
    not(any(feature = "snapshot", feature = "ack", feature = "txproof"))
))]
#[path = "hello/pcm.rs"]
mod pcm;

#[cfg(all(feature = "txproof", target_os = "none"))]
#[path = "hello/txproof.rs"]
mod txproof;

#[cfg(feature = "txproof")]
fn screen() -> echolab::ui::Framebuffer {
    #[cfg(target_os = "none")]
    let (status, ticks) = txproof::run();
    #[cfg(not(target_os = "none"))]
    let (status, ticks) = {
        let mut args = std::env::args().skip(1);
        let status = args.next().map(|s| s.parse().unwrap()).unwrap_or(0);
        let ticks = args.next().map(|s| s.parse().unwrap()).unwrap_or(512_000);
        (status, ticks)
    };
    let frame = echolab::ui::Framebuffer::tx_proof(status, ticks);
    #[cfg(target_os = "none")]
    let frame = {
        let mut mounted = frame;
        mounted.rotate_180();
        mounted
    };
    frame
}

#[cfg(not(feature = "txproof"))]
fn screen() -> echolab::ui::Framebuffer {
    #[cfg(feature = "ack")]
    return ack::frame();
    #[cfg(all(feature = "snapshot", not(feature = "ack")))]
    return snapshot::frame();
    #[cfg(all(feature = "pcm", not(any(feature = "snapshot", feature = "ack"))))]
    return pcm::frame();
    #[cfg(not(any(feature = "pcm", feature = "snapshot", feature = "ack")))]
    echolab::ui::Framebuffer::hello()
}

// Host reference, packed in OLED page order independently of the transport.
#[cfg(not(target_os = "none"))]
fn main() {
    let frame = screen();
    for page in 0..4 {
        for x in 0..128 {
            let byte = (0..8).fold(0u8, |value, bit| {
                value | (u8::from(frame.pixel(x, page * 8 + bit)) << bit)
            });
            print!("{byte:02x}");
        }
    }
    println!();
}

#[cfg(target_os = "none")]
mod target {
    use echolab_board::panel_bus::{Registers, show_with};

    // hello.ld emits SP and Reset. Cover the architectural maximum of 240 IRQs.
    // Privileged Thread entry. No Rust prologue until MSP and VTOR are in place.
    core::arch::global_asm!(
        r#"
        .section .exceptions, "a"
        .rept 5
        .word fault
        .endr
        .zero 16
        .word fault, fault, 0, fault, fault
        .rept 240
        .word fault
        .endr

        .section .text.startup, "ax"
        .thumb
        .global Reset
        .thumb_func
    Reset:
        cpsid i
        ldr r0, =__vectors
        ldr r1, [r0]
        msr msp, r1
        movs r1, #0
        msr control, r1
        isb
        ldr r1, =0xe000ed08
        str r0, [r1]
        dsb
        isb
        bl {run}
        cbz r0, 1f

        .global idle
        .thumb_func
    idle:
    0:  b 0b

        .global fault
        .thumb_func
    fault:
    1:  cpsid i
    2:  b 2b
        "#,
        run = sym run,
    );

    struct Mmio;

    impl Registers for Mmio {
        fn read(&mut self, address: u32) -> u32 {
            match address {
                // SAFETY: aligned GPIO words mapped for reads in the model.
                0x4016_0000 | 0x4016_0004 | 0x4016_0050 => unsafe {
                    (address as *const u32).read_volatile()
                },
                _ => panic!(),
            }
        }

        fn write(&mut self, address: u32, value: u32) {
            match address {
                // SAFETY: aligned GPIO and mux words mapped for writes in the model.
                0x4016_0000 | 0x4016_0004 | 0x5001_000c => unsafe {
                    (address as *mut u32).write_volatile(value)
                },
                _ => panic!(),
            }
        }
    }

    extern "C" fn run() -> bool {
        show_with(&mut Mmio, &super::screen())
    }

    #[panic_handler]
    fn panic(_: &core::panic::PanicInfo) -> ! {
        // SAFETY: the local assembly handler never returns or uses the stack.
        unsafe { core::arch::asm!("b fault", options(noreturn, nostack)) }
    }
}
