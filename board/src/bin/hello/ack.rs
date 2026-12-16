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

pub fn frame() -> Framebuffer {
    #[cfg(all(target_os = "none", not(feature = "wake")))]
    let frame = Framebuffer::ack_status(target::probe());
    #[cfg(all(target_os = "none", feature = "wake"))]
    let frame = match wake::run() {
        #[cfg(feature = "rxproof")]
        Ok(bytes) => Framebuffer::rx_status(bytes),
        #[cfg(all(feature = "loadtone", not(feature = "rxproof")))]
        Ok(bytes) => Framebuffer::load_result(bytes),
        #[cfg(all(
            feature = "dacstate",
            not(any(feature = "loadtone", feature = "rxproof"))
        ))]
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
