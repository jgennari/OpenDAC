//! Offline worker benchmark. See docs/worker-bench.md for the linker and host ABI.
#![cfg_attr(all(target_arch = "arm", target_os = "none"), no_std)]
#![cfg_attr(all(target_arch = "arm", target_os = "none"), no_main)]

#[cfg(not(all(target_arch = "arm", target_os = "none")))]
fn main() {
    println!("Run scripts/bench_native_worker.py for the Cortex-M3 benchmark.");
}

#[cfg(all(target_arch = "arm", target_os = "none"))]
mod arm {
    use core::{arch::global_asm, panic::PanicInfo};
    use echolab_board::{
        decode_core::{Mailbox, Status, Worker, flac::NativeFlac},
        flac::{StreamInfo, Workspace},
    };

    // Record the linker script in Cargo’s dependency info for relinks.
    const _: &[u8] = include_bytes!("../../scripts/native_worker.ld");

    #[unsafe(no_mangle)]
    static mut BENCH_MAILBOX: Mailbox = Mailbox::new();
    #[unsafe(no_mangle)]
    static mut BENCH_WORKSPACE: Workspace = Workspace::ZERO;
    #[unsafe(no_mangle)]
    static mut BENCH_CONFIG: Config = Config {
        size: 0,
        prefix: [0; 42],
    };

    #[repr(C)]
    struct Config {
        size: u32,
        prefix: [u8; 42],
    }

    // Host hooks implement these calls in Unicorn. An unhooked run traps.
    global_asm!(
        ".section .text.bench_hooks, \"ax\"",
        ".thumb",
        ".global bench_read",
        ".thumb_func",
        "bench_read: bkpt #0",
        "bx lr",
        ".global bench_pcm",
        ".thumb_func",
        "bench_pcm: bkpt #0",
        "bx lr",
        ".global bench_end",
        ".thumb_func",
        "bench_end: bkpt #0",
        "b bench_end",
    );

    unsafe extern "C" {
        fn bench_read(offset: u32, dst: *mut u8, len: usize) -> usize;
        fn bench_pcm(src: *const [i32; 2], frames: usize);
        fn bench_end(status: u32) -> !;
    }

    #[inline(never)]
    #[unsafe(no_mangle)]
    fn bench_worker_poll(worker: &mut Worker<'_>, decoder: &mut NativeFlac<'_>) -> Status {
        worker.poll(decoder)
    }

    #[unsafe(no_mangle)]
    unsafe extern "C" fn bench_entry(context: *const Config) -> ! {
        // The emulated reset trampoline passes initialized host config in R0.
        // This entry runs once per fresh VM and owns both guest endpoints.
        let config = unsafe { &*context };
        let Some(info) = StreamInfo::parse(&config.prefix) else {
            unsafe { bench_end(254) };
        };
        let mailbox = unsafe { &mut *(&raw mut BENCH_MAILBOX) };
        let workspace = unsafe { &mut *(&raw mut BENCH_WORKSPACE) };
        let (mut client, mut worker) = mailbox.split(config.size);
        let mut decoder = NativeFlac::new(info, config.size, workspace);
        loop {
            let status = bench_worker_poll(&mut worker, &mut decoder);
            client.poll_input(|offset, dst| {
                let len = unsafe { bench_read(offset, dst.as_mut_ptr(), dst.len()) };
                if len <= dst.len() { Ok(len) } else { Err(()) }
            });
            while client.poll_pcm(|pcm| {
                unsafe { bench_pcm(pcm.as_ptr(), pcm.len()) };
                true
            }) {}
            if status.is_terminal() {
                unsafe { bench_end(u32::from(status as u8)) };
            }
        }
    }

    #[panic_handler]
    fn panic(_: &PanicInfo<'_>) -> ! {
        unsafe { bench_end(255) }
    }
}
