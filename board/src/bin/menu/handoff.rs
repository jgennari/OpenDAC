//! One immutable observation after core takeover, before menu peripherals.
//! Never enable a clock, clear an interrupt or claim a channel here.
use echolab::live::Report;

pub struct Handoff([[u32; 13]; 3]);

impl Handoff {
    pub fn capture() -> Self {
        const CRU: usize = 0x4018_0000;
        const DMA: usize = 0x6000_0000;
        const I2S: usize = 0x4003_0000;
        // SAFETY: aligned word reads from a fixed list of configuration and
        // status registers only. No FIFO ports, clear registers or host offsets.
        let read = |addr: usize| unsafe { (addr as *const u32).read_volatile() };
        let mut pages = [[u32::MAX; 13], [u32::MAX; 13], [0; 13]];
        let [core, dma, irq] = &mut pages;
        core[..5].copy_from_slice(&[0x84, 0x9c, 0xa0, 0xc0, 0xc4].map(|off| read(CRU + off)));
        core[5..9].copy_from_slice(&[0xe000_e100, 0xe000_e200, 0xe000_e300, 0xe000_ed04].map(read));
        // I²S1 is IRQ 32, just beyond the bank containing DMAC1 IRQ 6.
        irq[..3].copy_from_slice(&[0xe000_e104, 0xe000_e204, 0xe000_e304].map(read));
        // CRU_CLKGATE7.HCLK_DMA and SOFTRST1.SYSDMA are active high.
        if core[1] & (1 << 13) == 0 && core[4] & 1 == 0 {
            *dma = [
                0x398, 0x3a0, 0x2c0, 0x2c8, 0x2d0, 0x2d8, 0x2e0, 0x310, 0x318, 0x320, 0x328, 0x330,
                0x360,
            ]
            .map(|off| read(DMA + off));
        }
        // CLKGATE8.PCLK_I2S1 controls register access, distinct from MCLK.
        if core[2] & 4 == 0 && core[3] & 16 == 0 {
            core[9..].copy_from_slice(&[0x10, 0x14, 0x18, 0x1c].map(|off| read(I2S + off)));
        }
        Self(pages)
    }

    pub fn reply(&self, request: &Report) -> Option<Report> {
        if request[..2] != [1, 16] || request[5..].iter().any(|&b| b != 0) {
            return None;
        }
        let page = self.0.get(usize::from(request[4]))?;
        let mut out = *request;
        out[1] = 0x90;
        out[4..8].copy_from_slice(b"DMA1");
        out[8] = request[4];
        for (dst, word) in out[12..].chunks_exact_mut(4).zip(page) {
            dst.copy_from_slice(&word.to_le_bytes());
        }
        Some(out)
    }
}
