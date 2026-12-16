//! Silent 48 kHz refill benchmark. Only the SysTick timer measures the CPU.
use echolab::{signal::Signal, ui::Framebuffer};
use echolab_board::audio::{BUFFER_FRAMES, Pipeline};

#[cfg(target_os = "none")]
fn start() {
    // SAFETY: privileged, interrupts masked. Clear VAL and COUNTFLAG before enabling.
    unsafe {
        CTRL.write_volatile(0);
        LOAD.write_volatile(0xff_ffff);
        VAL.write_volatile(0);
        CTRL.write_volatile(5);
    }
}

#[cfg(target_os = "none")]
const CTRL: *mut u32 = 0xe000_e010usize as _;
#[cfg(target_os = "none")]
const LOAD: *mut u32 = 0xe000_e014usize as _;
#[cfg(target_os = "none")]
const VAL: *mut u32 = 0xe000_e018usize as _;

#[cfg(target_os = "none")]
fn finish() -> Option<u32> {
    // SAFETY: stop the same core timer before sampling COUNTFLAG and VAL.
    unsafe {
        CTRL.write_volatile(0);
        let flags = CTRL.read_volatile();
        let left = VAL.read_volatile();
        (flags & (1 << 16) == 0 && left != 0).then_some(0x100_0000 - left)
    }
}

pub fn frame() -> Framebuffer {
    let mut pipe = Pipeline::new();
    assert!(pipe.start(Signal::Sine(core::hint::black_box(1000))));
    let mut pcm = [[0; 2]; BUFFER_FRAMES];
    let mut worst = Some(0);
    let mut hash = 0x811c9dc5_u32;
    for block in 0..4 {
        if block == 3 {
            pipe.stop();
        }
        #[cfg(target_os = "none")]
        start();
        let count = pipe.fill(core::hint::black_box(&mut pcm));
        core::hint::black_box(&pcm);
        #[cfg(target_os = "none")]
        let ticks = finish();
        #[cfg(not(target_os = "none"))]
        let ticks = Some([100_000, 321_000, 95_000, 200_000][block]);
        worst = worst.zip(ticks).map(|(a, b)| a.max(b));
        assert_eq!(count, BUFFER_FRAMES);
        for pair in &pcm {
            for sample in pair {
                hash = (hash ^ u32::from(*sample as u16)).wrapping_mul(16777619);
            }
        }
    }
    assert!(!pipe.is_active() && pcm.last() == Some(&[0, 0]));
    #[cfg(not(target_os = "none"))]
    assert_eq!(hash, 0xd37c3869, "PCM benchmark checksum changed");
    let mut frame = Framebuffer::pcm_bench(worst, hash);
    frame.rotate_180();
    frame
}
