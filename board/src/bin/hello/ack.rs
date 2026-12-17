//! GPIO diagnostics for the DAC control bus.
use echolab::ui::Framebuffer;

#[cfg(all(feature = "wake", target_os = "none"))]
#[path = "ack/wake.rs"]
mod wake;

#[cfg(all(feature = "rxproof", target_os = "none"))]
#[path = "ack/route.rs"]
mod route;

#[cfg(all(feature = "dacid", target_os = "none"))]
#[path = "ack/id.rs"]
mod id;

#[cfg(all(target_os = "none", feature = "wake"))]
type Reading = [u8; if cfg!(feature = "dacstate") { 4 } else { 3 }];

#[cfg(all(target_os = "none", feature = "live-sustain"))]
#[cfg(not(feature = "live-buffer64"))]
type Poll<'a> = Option<&'a mut dyn FnMut(u32) -> bool>;

#[cfg(all(target_os = "none", feature = "rxproof"))]
fn rx_frame(result: Result<Reading, u8>) -> Framebuffer {
    match result {
        Ok(bytes) => Framebuffer::rx_status(bytes),
        Err(status) => Framebuffer::ack_status(status),
    }
}

#[cfg(all(target_os = "none", feature = "live-buffer64"))]
#[path = "ack/buffered.rs"]
pub mod buffered;
#[cfg(all(target_os = "none", feature = "live-buffer64"))]
type Poll<'a> = Option<&'a mut dyn buffered::Feed>;

// The unified menu renders Home, so retain the raw startup result instead
// of constructing two 512-byte diagnostic frames to compare on the stack.
#[cfg(all(target_os = "none", feature = "live-menu"))]
#[inline(never)]
pub fn menu_ready() -> (bool, Option<[u8; 3]>) {
    let mut dac_id = None;
    let result = wake::run_with_id(&mut dac_id, None);
    (dac_id.is_some() && result == Ok([0; 4]), dac_id)
}

#[cfg(all(target_os = "none", feature = "live-rx"))]
#[allow(dead_code)] // The live menu is the only caller.
pub fn rxproof() -> (Framebuffer, Option<[u8; 3]>) {
    let mut dac_id = None;
    let frame = rx_frame(wake::run_with_id(
        &mut dac_id,
        #[cfg(feature = "live-sustain")]
        None,
    ));
    (frame, dac_id)
}

/// Queue up to three seconds of muted PCM. Report queued audio frames, including
/// the fade, and treat a true reply as a request to fade early. The callback
/// must return promptly enough to keep the 16-frame transmitter FIFO fed.
#[cfg(all(
    target_os = "none",
    feature = "live-sustain",
    not(feature = "live-amp")
))]
#[allow(dead_code)] // The live menu is the only caller.
pub fn sustained(
    #[cfg(not(feature = "live-buffer64"))] poll: &mut dyn FnMut(u32) -> bool,
    #[cfg(feature = "live-buffer64")] poll: &mut buffered::Run<'_>,
    #[cfg(feature = "live-observe")] observation: &mut [u8; 6],
) -> Result<[u8; 4], u8> {
    wake::run_inner(
        &mut None,
        Some(poll),
        #[cfg(feature = "live-observe")]
        Some(observation),
    )
}

#[cfg(all(target_os = "none", feature = "live-rail", not(feature = "live-menu")))]
#[allow(dead_code)] // The live menu is the only caller.
pub fn rail(
    #[cfg(feature = "live-amp")] observed: &mut u8,
    #[cfg(feature = "live-amp")] recovery: &mut AmpRecovery,
) -> Result<(), u8> {
    wake::run_rail(
        #[cfg(feature = "live-amp")]
        observed,
        #[cfg(feature = "live-amp")]
        recovery,
    )
}

/// Play one local signal. The callback reports queued source frames and requests
/// Stop by returning true. It must return promptly to keep the I²S FIFO fed.
/// Returns the status code, source frames queued and whether codec shutdown
/// used the timed fallback.
#[cfg(all(target_os = "none", feature = "live-menu"))]
#[inline(never)]
pub fn play_tool(
    signal: echolab::signal::Signal,
    recovery: &mut AmpRecovery,
    mut poll: impl FnMut(u32) -> bool,
) -> (u8, u32, bool) {
    let Some(generator) = echolab::signal::Generator::new(signal) else {
        return (route::CONFIG, 0, false);
    };
    let mut playback = ToolPlayback {
        generator: Some(generator),
        frames: signal.frames(),
        sent: 0,
        timed: false,
        poll: &mut poll,
    };
    let mut observed = 0;
    let result = wake::run_rail(&mut playback, &mut observed, recovery);
    (result.err().unwrap_or(0), playback.sent, playback.timed)
}

#[cfg(all(target_os = "none", feature = "live-menu"))]
struct ToolPlayback<'a> {
    generator: Option<echolab::signal::Generator>,
    frames: u32,
    sent: u32,
    timed: bool,
    poll: &'a mut dyn FnMut(u32) -> bool,
}

/// Recovery extension at bytes 7 through 17 of a live AMP reply.
#[cfg(all(target_os = "none", feature = "live-amp"))]
pub type AmpRecovery = [u8; 11];

pub fn frame() -> Framebuffer {
    #[cfg(all(target_os = "none", not(feature = "wake")))]
    let frame = Framebuffer::ack_status(target::probe());
    #[cfg(all(target_os = "none", feature = "rxproof"))]
    let frame = rx_frame(wake::run());
    #[cfg(all(target_os = "none", feature = "wake", not(feature = "rxproof")))]
    let frame = match wake::run() {
        #[cfg(feature = "loadtone")]
        Ok(bytes) => Framebuffer::load_result(bytes),
        #[cfg(all(feature = "dacstate", not(feature = "loadtone")))]
        Ok(bytes) => Framebuffer::dac_state(bytes),
        #[cfg(all(feature = "dacid", not(feature = "dacstate")))]
        Ok(bytes) => Framebuffer::dac_id(bytes),
        #[cfg(not(feature = "dacid"))]
        Ok(_) => Framebuffer::ack_status(0),
        Err(status) => Framebuffer::ack_status(status),
    };
    #[cfg(not(target_os = "none"))]
    let frame = {
        let mut args = std::env::args().skip(1).map(|s| s.parse::<u8>().unwrap());
        let status = args.next().unwrap_or(0);
        if cfg!(feature = "rxproof") && status == 0 {
            Framebuffer::rx_status([0; 4].map(|_| args.next().unwrap_or(0)))
        } else if cfg!(feature = "loadtone") && status == 0 {
            Framebuffer::load_result([0; 4].map(|_| args.next().unwrap_or(0)))
        } else if cfg!(feature = "dacstate") && status == 0 {
            let mut bytes = args.skip(3);
            Framebuffer::dac_state([0xfe, 0, 0, 0].map(|default| bytes.next().unwrap_or(default)))
        } else if cfg!(feature = "dacid") && status == 0 {
            Framebuffer::dac_id([0x43, 0x13, 0x10].map(|default| args.next().unwrap_or(default)))
        } else {
            Framebuffer::ack_status(status)
        }
    };
    #[cfg(target_os = "none")]
    let frame = {
        let mut mounted = frame;
        mounted.rotate_180();
        mounted
    };
    frame
}

#[cfg(target_os = "none")]
mod target {
    use echolab_board::registers::{
        GPIO_EXT_PORT_OFFSET, GPIO_SWPORT_DDR_OFFSET, GPIO_SWPORT_DR_OFFSET, GPIO2_BASE,
    };

    const MUX: u32 = 0x5001_0044;
    pub(super) const LATCH: u32 = GPIO2_BASE + GPIO_SWPORT_DR_OFFSET;
    pub(super) const DIRECTION: u32 = GPIO2_BASE + GPIO_SWPORT_DDR_OFFSET;
    pub(super) const PADS: u32 = GPIO2_BASE + GPIO_EXT_PORT_OFFSET;
    pub(super) const SCL: u32 = 1 << 13;
    pub(super) const SDA: u32 = 1 << 12;
    pub(super) const LINES: u32 = SCL | SDA;
    pub(super) const WRITE_ADDRESS: u8 = 0x33 << 1;

    #[cfg(not(feature = "dacid"))]
    const ACK: u8 = 0;
    pub(super) const NACK: u8 = 1;
    const PRECONDITION: u8 = 2;
    const IDLE_LOW: u8 = 3;
    const CLOCK_TIMEOUT: u8 = 4;
    pub(super) const RELEASE_FAULT: u8 = 5;
    pub(super) const CONTENTION: u8 = 6;

    pub(super) fn read(address: u32) -> u32 {
        // SAFETY: callers pass aligned, readable RK NanoD GPIO or mux registers.
        unsafe { (address as *const u32).read_volatile() }
    }

    pub(super) fn drive_low(lines: u32) {
        let direction = (read(DIRECTION) & !LINES) | (lines & LINES);
        // SAFETY: DIRECTION is a mapped, writable word. The probe checked that
        // the two output latches are zero. The hello entry masks interrupts.
        unsafe { (DIRECTION as *mut u32).write_volatile(direction) };
    }

    #[cfg_attr(feature = "wake", inline(never))]
    pub(super) fn delay() {
        // SAFETY: fixed NOPs leave registers and memory unchanged. At the nominal
        // 48 MHz handoff this gives at least 5.33 us for standard-mode timing.
        unsafe {
            core::arch::asm!(
                ".rept 256",
                "nop",
                ".endr",
                options(nostack, preserves_flags)
            );
        }
    }

    pub(super) fn raise_clock(sda_low: u32) -> Result<(), u8> {
        drive_low(SCL | sda_low);
        delay();
        drive_low(sda_low);
        for _ in 0..1024 {
            if read(PADS) & SCL != 0 {
                delay();
                return Ok(());
            }
            delay();
        }
        Err(CLOCK_TIMEOUT)
    }

    #[cfg(not(feature = "dacid"))]
    fn transfer() -> Result<u8, u8> {
        // START, then hold SCL low before changing SDA for the first bit.
        drive_low(SDA);
        delay();
        drive_low(LINES);

        for bit in (0..8).rev() {
            let sda_low = if WRITE_ADDRESS & (1 << bit) == 0 {
                SDA
            } else {
                0
            };
            raise_clock(sda_low)?;
            if sda_low == 0 && read(PADS) & SDA == 0 {
                return Err(CONTENTION);
            }
            drive_low(SCL | sda_low);
        }

        // Release SDA for the ninth clock and sample the slave response.
        raise_clock(0)?;
        let status = if read(PADS) & SDA == 0 { ACK } else { NACK };
        drive_low(SCL);

        // STOP. Pull SDA low while SCL is low, then release SDA with SCL high.
        raise_clock(SDA)?;
        drive_low(0);
        delay();
        if read(PADS) & LINES != LINES || read(DIRECTION) & LINES != 0 {
            return Err(RELEASE_FAULT);
        }
        Ok(status)
    }

    pub(super) fn check_bus() -> Result<(), u8> {
        if read(MUX) & 0x0f00 != 0 || (read(DIRECTION) | read(LATCH)) & LINES != 0 {
            return Err(PRECONDITION);
        }
        if read(PADS) & LINES != LINES {
            return Err(IDLE_LOW);
        }
        delay();
        if read(PADS) & LINES != LINES {
            return Err(IDLE_LOW);
        }

        Ok(())
    }

    #[cfg(not(feature = "dacid"))]
    pub(super) fn probe() -> u8 {
        if let Err(status) = check_bus() {
            return status;
        }
        match transfer() {
            Ok(status) => status,
            Err(status) => {
                drive_low(0);
                status
            }
        }
    }
}

#[cfg(all(target_os = "none", feature = "live-menu"))]
pub use route::feed_music;

/// Same checked rail, DAC, mute and shutdown sequence as local generators.
/// The callback may feed PCM only inside the unmuted source interval.
#[cfg(all(target_os = "none", feature = "live-menu"))]
#[inline(never)]
pub fn play_music(
    recovery: &mut AmpRecovery,
    mut callback: impl FnMut(bool) -> bool,
) -> (u8, bool) {
    let mut playback = ToolPlayback {
        generator: None,
        frames: 0,
        sent: 0,
        timed: false,
        poll: &mut |active| callback(active != 0),
    };
    let result = wake::run_rail(&mut playback, &mut 0, recovery);
    (result.err().unwrap_or(0), playback.timed)
}
