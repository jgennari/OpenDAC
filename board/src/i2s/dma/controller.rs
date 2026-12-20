use super::{BLOCK_FRAMES, Error};
use crate::panel_bus::Registers;

const CRU: u32 = 0x4018_0000;
pub(super) const CLKGATE7: u32 = CRU + 0x9c;
pub(super) const CLKGATE8: u32 = CRU + 0xa0;
pub(super) const SOFTRST0: u32 = CRU + 0xc0;
pub(super) const SOFTRST1: u32 = CRU + 0xc4;

const I2S1: u32 = 0x4003_0000;
pub(super) const TXCR: u32 = I2S1;
pub(super) const CKR: u32 = I2S1 + 0x08;
pub(super) const FIFOLR: u32 = I2S1 + 0x0c;
pub(super) const DMACR: u32 = I2S1 + 0x10;
pub(super) const INTCR: u32 = I2S1 + 0x14;
pub(super) const INTSR: u32 = I2S1 + 0x18;
pub(super) const XFER: u32 = I2S1 + 0x1c;
pub(super) const CLR: u32 = I2S1 + 0x20;
pub(super) const TXDR: u32 = I2S1 + 0x24;
pub(super) const REQUEST: u32 = 1 << 8;
const TX_UNDERRUN: u32 = 1 << 1;
const TX_UNDERRUN_CLEAR: u32 = 1 << 2;
const FIFO_WORDS: usize = 32;

const DMAC1: u32 = 0x6000_0000;
const CHANNEL: u32 = 5;
pub(super) const BIT: u32 = 1 << CHANNEL;
pub(super) const WE: u32 = BIT << 8;
const BANK: u32 = DMAC1 + CHANNEL * 0x58;
pub(super) const SAR: u32 = BANK;
pub(super) const DAR: u32 = BANK + 0x08;
pub(super) const LLP: u32 = BANK + 0x10;
pub(super) const CTL: u32 = BANK + 0x18;
pub(super) const CTL_H: u32 = BANK + 0x1c;
pub(super) const CFG: u32 = BANK + 0x40;
pub(super) const CFG_H: u32 = BANK + 0x44;
pub(super) const RAW_TFR: u32 = DMAC1 + 0x2c0;
pub(super) const RAW_ERR: u32 = DMAC1 + 0x2e0;
pub(super) const MASK_TFR: u32 = DMAC1 + 0x310;
pub(super) const CLEAR_TFR: u32 = DMAC1 + 0x338;
pub(super) const DMA_CFG: u32 = DMAC1 + 0x398;
pub(super) const CH_EN: u32 = DMAC1 + 0x3a0;
pub(super) const SUSPEND: u32 = 1 << 8;
pub(super) const FIFO_EMPTY: u32 = 1 << 9;

// Stock M0 +0x9b62 direct path and the configuration at 0x03005b2c.
// CTL.INT_EN generates raw completion. All five channel IRQ outputs are masked.
const CONTROL: u32 = 0x0090_9125;
const CONFIG: u32 = 0x0000_0840;
const DEST_CONFIG: u32 = 0x0000_1007;
const WORDS: u32 = (BLOCK_FRAMES * 2) as u32;
const _: () = assert!(WORDS > FIFO_WORDS as u32 && WORDS <= 0xff8);

pub(super) struct Controller<'a, R> {
    io: &'a mut R,
    saved_dma_cfg: u32,
    saved_dmacr: u32,
    saved_intcr: u32,
    owned: bool,
    pending: bool,
    clearing: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Halt {
    Passive,
    MutedDrain,
}

impl<'a, R: Registers> Controller<'a, R> {
    pub(super) fn attach(io: &'a mut R) -> Result<Self, Error> {
        if io.read(CLKGATE7) & (1 << 13) != 0
            || io.read(CLKGATE8) & 4 != 0
            || io.read(SOFTRST0) & 16 != 0
            || io.read(SOFTRST1) & 1 != 0
        {
            return Err(Error::Configuration);
        }
        // Normal master I²S, 64 BCLK per frame. The caller verifies MCLK and rate.
        if io.read(TXCR) != 0x401f || io.read(CKR) & 0x0d00_00ff != 0x3f {
            return Err(Error::Configuration);
        }
        let saved_dma_cfg = io.read(DMA_CFG) & 1;
        let saved_dmacr = io.read(DMACR);
        let saved_intcr = io.read(INTCR);
        if io.read(CH_EN) & 0x3f != 0
            || io.read(XFER) & 7 != 0
            || io.read(CLR) & 3 != 0
            || io.read(FIFOLR) & 0x3f00_003f != 0
            || saved_dmacr & (REQUEST | (1 << 24)) != 0
            || saved_intcr & ((3 << 16) | 3) != 0
            || io.read(INTSR) & TX_UNDERRUN != 0
        {
            return Err(Error::Busy);
        }
        Ok(Self {
            io,
            saved_dma_cfg,
            saved_dmacr,
            saved_intcr,
            owned: false,
            pending: false,
            clearing: false,
        })
    }

    pub(super) fn submit(&mut self, address: u32) -> Result<(), Error> {
        if self.io.read(CH_EN) & 0x3f != 0 || self.pending {
            return Err(Error::Busy);
        }
        if !self.owned {
            self.owned = true;
            for event in 0..5 {
                self.io.write(MASK_TFR + event * 8, WE);
            }
            self.io.write(DMA_CFG, 1);
            if self.io.read(DMA_CFG) & 1 == 0 {
                return Err(Error::Start);
            }
        }
        self.clear_events();
        self.check_dma()?;
        if self.io.read(RAW_TFR) & BIT != 0 {
            return Err(Error::Dma);
        }

        self.io.write(SAR, address);
        self.io.write(DAR, TXDR);
        self.io.write(LLP, 0);
        self.io.write(CTL, CONTROL);
        self.io.write(CTL_H, WORDS);
        self.io.write(CFG, CONFIG);
        self.io.write(CFG_H, DEST_CONFIG);
        // Publish all source stores before handing the block to the bus master.
        dma_barrier();
        self.pending = true;
        self.io.write(CH_EN, WE | BIT);
        if self.io.read(CH_EN) & BIT == 0 {
            return Err(Error::Start);
        }
        self.io
            .write(DMACR, (self.saved_dmacr & !0x1f) | REQUEST | 16);
        if self.io.read(DMACR) & REQUEST == 0 {
            return Err(Error::Start);
        }
        Ok(())
    }

    pub(super) fn start_tx(&mut self) -> Result<(), Error> {
        self.io.write(XFER, 1);
        if self.io.read(XFER) & 7 != 1 {
            return Err(Error::Start);
        }
        Ok(())
    }

    pub(super) fn words(&mut self) -> Result<usize, Error> {
        let words = (self.io.read(FIFOLR) & 0x3f) as usize;
        if words > FIFO_WORDS {
            return Err(Error::FifoLevel);
        }
        Ok(words)
    }

    pub(super) fn underrun(&mut self) -> bool {
        self.io.read(INTSR) & TX_UNDERRUN != 0
    }

    pub(super) fn check_dma(&mut self) -> Result<(), Error> {
        if self.io.read(RAW_ERR) & BIT != 0 {
            return Err(Error::Dma);
        }
        Ok(())
    }

    pub(super) fn complete(&mut self) -> Result<bool, Error> {
        let enabled = self.io.read(CH_EN) & BIT != 0;
        self.check_dma()?;
        if enabled || self.io.read(RAW_TFR) & BIT == 0 {
            return Ok(false);
        }
        self.release();
        Ok(true)
    }

    /// Keep request 2 and the serializer available while the DMAC FIFO empties.
    /// A peer that stops accepting writes can leave the source quarantined.
    pub(super) fn halt(&mut self, halt: Halt) -> bool {
        if !self.owned {
            return true;
        }
        if self.pending {
            let enabled = self.io.read(CH_EN) & BIT != 0;
            let finished =
                !enabled && self.io.read(RAW_TFR) & BIT != 0 && self.io.read(RAW_ERR) & BIT == 0;
            if !finished {
                if enabled {
                    self.io.write(CFG, CONFIG | SUSPEND);
                }
                let config = self.io.read(CFG);
                if enabled && config & SUSPEND == 0 {
                    return false;
                }
                if config & FIFO_EMPTY == 0 {
                    // During prefill the sink can stop requesting data before
                    // TX starts. Let the serializer consume what is already
                    // queued, with the DMA source suspended and no new rearm.
                    if enabled
                        && matches!(halt, Halt::MutedDrain)
                        && self.io.read(XFER) & 7 == 0
                        && self.io.read(DMACR) & REQUEST != 0
                    {
                        // Wait for hardware progress on a later poll. If the
                        // write failed, retry within the same abort deadline.
                        let _ = self.start_tx();
                    }
                    return false;
                }
                if enabled {
                    self.io.write(CH_EN, WE);
                }
                if self.io.read(CH_EN) & BIT != 0 {
                    return false;
                }
            }
            self.release();
        }

        if !self.clearing {
            self.io.write(DMACR, self.saved_dmacr);
            self.io.write(XFER, 0);
            if self.io.read(DMACR) & REQUEST != 0 || self.io.read(XFER) & 7 != 0 {
                return false;
            }
            if self.io.read(CLR) & 1 == 0 {
                self.io.write(CLR, 1);
            }
            self.clearing = true;
        }
        if self.io.read(CLR) & 3 != 0 || self.io.read(FIFOLR) & 0x3f != 0 {
            return false;
        }
        self.io.write(INTCR, self.saved_intcr | TX_UNDERRUN_CLEAR);
        if self.underrun() {
            return false;
        }
        self.clear_events();
        self.io.write(DMA_CFG, self.saved_dma_cfg);
        if self.io.read(DMA_CFG) & 1 != self.saved_dma_cfg {
            return false;
        }
        self.clearing = false;
        self.owned = false;
        true
    }

    fn release(&mut self) {
        dma_barrier();
        self.pending = false;
        self.clear_events();
    }

    fn clear_events(&mut self) {
        for event in 0..5 {
            self.io.write(CLEAR_TFR + event * 8, BIT);
        }
    }
}

#[inline]
#[allow(unsafe_code)]
fn dma_barrier() {
    #[cfg(all(target_arch = "arm", target_os = "none"))]
    // SAFETY: orders explicit SRAM and MMIO accesses against the DMA handoff.
    unsafe {
        core::arch::asm!("dmb sy", options(nostack, preserves_flags));
    }
    #[cfg(not(all(target_arch = "arm", target_os = "none")))]
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}
