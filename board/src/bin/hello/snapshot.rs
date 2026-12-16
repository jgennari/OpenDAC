//! Loader handoff snapshot. Only read CRU, GRF and the known-live GPIO2 bank.
pub fn frame() -> echolab::ui::Framebuffer {
    #[cfg(target_os = "none")]
    let words = {
        // SAFETY: aligned read-only accesses to documented configuration
        // and GPIO registers before OLED setup, with interrupts masked.
        let read = |addr: usize| unsafe { (addr as *const u32).read_volatile() };
        let cru = |off: usize| read(0x4018_0000 + off);
        let grf = |off: usize| read(0x5001_0000 + off);
        let gpio = |off: usize| read(0x5003_0000 + off);
        let a = cru(0);
        let b = cru(4);
        let c = cru(8);
        [
            a,
            b,
            c >> 16,
            c,
            cru(0x10),
            cru(0x14),
            cru(0x18),
            cru(0xa0),
            grf(0x20),
            grf(0x40),
            grf(0x44),
            grf(0xbc),
            gpio(0),
            gpio(4),
            gpio(0x50),
            cru(0xc4),
        ]
        .map(|v| v as u16)
    };
    #[cfg(not(target_os = "none"))]
    let words = [
        0x4064, 0x1442, 0x0123, 0x4567, 0x0011, 0x0331, 0x0100, 0x0010, 0xabc1, 0xabc2, 0xabc3,
        0xabc4, 0x0040, 0x0060, 0xff4b, 0x0800,
    ];
    let mut frame = echolab::ui::Framebuffer::register_snapshot(words);
    frame.rotate_180();
    frame
}
