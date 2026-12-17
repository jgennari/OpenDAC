//! Read-only SD handoff state for Live. Available even if the mount fails.
use echolab::live::Report;
use echolab_board::registers::{GPIO_EXT_PORT_OFFSET, GPIO0_BASE};

pub fn status(request: &Report) -> Report {
    const CRU: u32 = 0x4018_0000;
    const GRF: u32 = 0x5001_0000;
    let mut reply = *request;
    reply[1] = 0x91;
    reply[4..8].copy_from_slice(b"SD01");
    // SAFETY: fixed aligned GPIO input/direction, pin mux and clock registers.
    // Never touch the SD peripheral when its bus clock might be gated.
    for (out, address) in reply[8..].chunks_exact_mut(4).zip([
        GPIO0_BASE + GPIO_EXT_PORT_OFFSET,
        GPIO0_BASE + 4,
        GRF + 4,
        GRF + 0x20,
        GRF + 0x24,
        CRU + 0x30,
        CRU + 0x84,
        CRU + 0x98,
        CRU + 0xc4,
    ]) {
        let value = unsafe { (address as *const u32).read_volatile() };
        out.copy_from_slice(&value.to_le_bytes());
    }
    reply
}
