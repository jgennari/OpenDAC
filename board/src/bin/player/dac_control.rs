//! GPIO diagnostics for the DAC control bus.

#[path = "dac_control/wake.rs"]
mod wake;

#[path = "dac_control/route.rs"]
mod route;

#[path = "dac_control/id.rs"]
mod id;

type Reading = [u8; 4];

// The player renders Home, so retain the raw startup result instead
// of constructing two 512-byte diagnostic frames to compare on the stack.
#[inline(never)]
pub fn probe_ready() -> (bool, Option<[u8; 3]>) {
    let mut dac_id = None;
    let result = wake::run_with_id(&mut dac_id);
    (dac_id.is_some() && result == Ok([0; 4]), dac_id)
}

/// Play one local signal. The callback reports queued source frames and requests
/// Stop by returning true. It must return promptly to keep the I²S FIFO fed.
/// Returns the status code, source frames queued and whether codec shutdown
/// used the timed fallback.
#[cfg(not(feature = "audio-engine-output-irq"))]
#[inline(never)]
pub fn play_tool(
    signal: opendac::signal::Signal,
    recovery: &mut AmpRecovery,
    mut poll: impl FnMut(u32) -> bool,
) -> (u8, u32, bool) {
    let Some(generator) = opendac::signal::Generator::new(signal) else {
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

struct ToolPlayback<'a> {
    #[cfg(not(feature = "audio-engine-output-irq"))]
    generator: Option<opendac::signal::Generator>,
    #[cfg(not(feature = "audio-engine-output-irq"))]
    frames: u32,
    #[cfg(not(feature = "audio-engine-output-irq"))]
    sent: u32,
    timed: bool,
    poll: &'a mut dyn FnMut(u32) -> bool,
}

impl ToolPlayback<'_> {
    fn poll_idle(&mut self) -> bool {
        #[cfg(feature = "audio-engine-output-irq")]
        let sent = 0;
        #[cfg(not(feature = "audio-engine-output-irq"))]
        let sent = self.sent;
        (self.poll)(sent)
    }
}

/// Recovery extension at bytes 7 through 17 of a live AMP reply.
pub type AmpRecovery = [u8; 11];

mod target {
    use opendac_board::registers::{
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
        // the two output latches are zero. The player entry masks interrupts.
        unsafe { (DIRECTION as *mut u32).write_volatile(direction) };
    }

    #[inline(never)]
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
}

pub use route::feed_music;

/// Same checked rail, DAC, mute and shutdown sequence as local generators.
/// The callback may feed PCM only inside the unmuted source interval.
#[inline(never)]
pub fn play_music(
    recovery: &mut AmpRecovery,
    mut callback: impl FnMut(bool) -> bool,
) -> (u8, bool) {
    let mut playback = ToolPlayback {
        #[cfg(not(feature = "audio-engine-output-irq"))]
        generator: None,
        #[cfg(not(feature = "audio-engine-output-irq"))]
        frames: 0,
        #[cfg(not(feature = "audio-engine-output-irq"))]
        sent: 0,
        timed: false,
        poll: &mut |active| callback(active != 0),
    };
    let result = wake::run_rail(&mut playback, &mut 0, recovery);
    (result.err().unwrap_or(0), playback.timed)
}
