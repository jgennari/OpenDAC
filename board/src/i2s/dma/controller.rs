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
pub(super) const RAW_BLOCK: u32 = RAW_TFR + 8;
pub(super) const RAW_ERR: u32 = DMAC1 + 0x2e0;
pub(super) const MASK_TFR: u32 = DMAC1 + 0x310;
pub(super) const CLEAR_TFR: u32 = DMAC1 + 0x338;
pub(super) const DMA_CFG: u32 = DMAC1 + 0x398;
pub(super) const CH_EN: u32 = DMAC1 + 0x3a0;
pub(super) const SUSPEND: u32 = 1 << 8;
pub(super) const FIFO_EMPTY: u32 = 1 << 9;

// Stock M0 +0x9b62 direct path and the configuration at 0x03005b2c.
// CTL.INT_EN generates raw completion. All five channel IRQ outputs are masked.
pub(super) const CONTROL: u32 = 0x0090_9125;
pub(super) const LINK: u32 = (1 << 28) | (1 << 27);
const CONFIG: u32 = 0x0000_0840;
const DEST_CONFIG: u32 = 0x0000_1007;
const BLOCK_COUNT_MASK: u32 = 0xfff;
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
    linked_tail_end: u32,
    linked_tail_words: u32,
    #[cfg(feature = "audio-engine-output-irq")]
    rolling_suspended: bool,
    fault_zeros: bool,
    halt_detail: HaltDetail,
}

#[repr(u8)]
#[derive(Clone, Copy)]
enum HaltDetail {
    None = 0,
    NaturalDrain = 1,
    Suspend = 2,
    DmaFifo = 3,
    Channel = 4,
    Request = 5,
    Serializer = 6,
    Clear = 7,
    I2sFifo = 8,
    Underrun = 9,
    Events = 10,
    DmaConfig = 11,
    #[cfg(feature = "audio-engine-output-irq")]
    Terminal = 12,
}

/// Terminal Core A crash path. Quiesce the player TX and its channel in a
/// fixed number of MMIO accesses. The caller parks and never reuses DMA RAM.
/// Flags report pre-fault TX, TX requests, and DMA, then observed TX and DMA stop.
#[cfg(feature = "audio-engine-output-irq")]
pub fn fault_halt(io: &mut impl Registers) -> u16 {
    let gate7 = io.read(CLKGATE7);
    let gate8 = io.read(CLKGATE8);
    let reset0 = io.read(SOFTRST0);
    let reset1 = io.read(SOFTRST1);
    let mut state = 0;
    if gate8 & 4 == 0 && reset0 & 16 == 0 {
        let requests = io.read(DMACR);
        let xfer = io.read(XFER);
        state |= (xfer & 1) as u16;
        state |= u16::from(requests & REQUEST != 0) << 1;
        if requests & REQUEST != 0 {
            io.write(DMACR, requests & !REQUEST);
        }
        if xfer & 1 != 0 {
            io.write(XFER, xfer & !1);
        }
        if state & 3 != 0 && io.read(XFER) & 1 == 0 && io.read(DMACR) & REQUEST == 0 {
            state |= 1 << 3;
        }
    }
    if gate7 & (1 << 13) == 0
        && reset1 & 1 == 0
        && io.read(CH_EN) & BIT != 0
        && io.read(DAR) == TXDR
    {
        state |= 1 << 2;
        let config = io.read(CFG) & !FIFO_EMPTY;
        io.write(CFG, config | SUSPEND);
        io.write(CH_EN, WE);
        if io.read(CH_EN) & BIT == 0 {
            state |= 1 << 4;
        }
    }
    state
}

#[derive(Clone, Copy)]
pub(super) enum Halt {
    Passive,
    MutedDrain,
    LinkedMutedDrain,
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
            linked_tail_end: 0,
            linked_tail_words: 0,
            #[cfg(feature = "audio-engine-output-irq")]
            rolling_suspended: false,
            fault_zeros: false,
            halt_detail: HaltDetail::None,
        })
    }

    pub(super) fn halt_detail(&self) -> u32 {
        self.halt_detail as u32
    }

    fn blocked(&mut self, detail: HaltDetail) -> bool {
        self.halt_detail = detail;
        false
    }

    pub(super) fn wait_for_natural_drain(&mut self) -> bool {
        // An interrupted handshake can prevent a suspended transaction from
        // completing. Let an already-running silent block retire normally.
        let running = self.pending
            && self.io.read(CH_EN) & 0x3f == BIT
            && self.io.read(RAW_ERR) & BIT == 0
            && self.io.read(CFG) & SUSPEND == 0
            && self.io.read(DMACR) & REQUEST != 0
            && self.io.read(XFER) & 7 == 1;
        if running {
            self.halt_detail = HaltDetail::NaturalDrain;
        }
        running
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

        self.program(address, 0, CONTROL, WORDS, false).map(|_| ())
    }

    pub(super) fn submit_chain(&mut self, first: u32, silence: u32) -> Result<(), Error> {
        // Recheck immediately before claiming registers, even if prefill took
        // a while. Require the inherited channel interrupt masks to be quiet.
        let snapshot = Controller::attach(&mut *self.io)?;
        if self.owned
            || snapshot.saved_dma_cfg != self.saved_dma_cfg
            || snapshot.saved_dmacr != self.saved_dmacr
            || snapshot.saved_intcr != self.saved_intcr
            || (0..5).any(|event| self.io.read(MASK_TFR + event * 8) & BIT != 0)
        {
            return Err(Error::Busy);
        }

        self.owned = true;
        for event in 0..5 {
            let mask = MASK_TFR + event * 8;
            self.io.write(mask, WE);
            if self.io.read(mask) & BIT != 0 {
                return Err(Error::Start);
            }
        }
        self.clear_events();
        if self.events_pending() {
            return Err(Error::Dma);
        }
        self.io.write(DMA_CFG, 1);
        if self.io.read(DMA_CFG) & 1 == 0 {
            return Err(Error::Start);
        }
        // The first transfer is fetched through LLP. Seed SAR/DAR and count
        // with an in-range silent frame even if the hardware were to use the
        // initial registers before fetching the first descriptor.
        self.program(silence, first, CONTROL | LINK, 2, false)?;
        self.set_chain_terminal(silence, WORDS);
        Ok(())
    }

    #[cfg(feature = "audio-engine-output-irq")]
    pub(super) fn rolling_retire(
        &mut self,
        end: u32,
        words: u32,
        live: bool,
    ) -> Result<bool, Error> {
        self.check_dma()?;
        if live && self.underrun() {
            return Err(Error::Underrun);
        }
        if self.io.read(CH_EN) & !BIT & 0x3f != 0 {
            return Err(Error::Busy);
        }
        if self.io.read(RAW_TFR) & BIT == 0
            || self.io.read(CH_EN) & 0x3f != 0
            || self.io.read(LLP) != 0
        {
            return Ok(false);
        }
        // Apply the per-arm witness even when FIFO_EMPTY happens to be high.
        // A software-suspended arm cannot satisfy natural retirement.
        if self.io.read(CFG) & !FIFO_EMPTY != CONFIG
            || self.io.read(XFER) & 7 != 1
            || self.io.read(DMACR) & REQUEST == 0
            || self.io.read(RAW_BLOCK) & BIT == 0
            || self.io.read(SAR) != end
            || self.io.read(CTL_H) & BLOCK_COUNT_MASK != words
        {
            return Ok(false);
        }
        self.check_dma()?;
        // Preserve proof in pending before clearing events. program sets
        // pending just before the enable attempt, including failed readback.
        self.release();
        if self.events_pending() {
            return Err(Error::Dma);
        }
        Ok(true)
    }

    #[cfg(feature = "audio-engine-output-irq")]
    pub(super) fn rolling_quiesce(&mut self, end: u32, words: u32, wait: bool) -> bool {
        if !self.pending {
            return true;
        }
        if wait && !self.rolling_suspended && self.wait_for_natural_drain() {
            return false;
        }
        let channels = self.io.read(CH_EN) & 0x3f;
        if channels & !BIT != 0 {
            return self.blocked(HaltDetail::Channel);
        }
        if self.rolling_suspended || channels == BIT {
            // Once forced cleanup begins, a falling CH_EN cannot establish
            // natural retirement. Keep checking the suspended FIFO instead.
            self.rolling_suspended = true;
            if !self.suspend_and_disable(channels == BIT, true, true) {
                return false;
            }
            self.release();
            return true;
        }
        // Natural EOF or starvation can leave an underrun after proof.
        // Never substitute the direct path's permissive RAW_TFR recovery.
        self.rolling_retire(end, words, false) == Ok(true) || self.blocked(HaltDetail::Terminal)
    }

    #[cfg(feature = "audio-engine-output-irq")]
    pub(super) fn rolling_rearm(&mut self, first: u32, silence: u32) -> Result<usize, Error> {
        self.program(silence, first, CONTROL | LINK, 2, true)
    }

    fn program(
        &mut self,
        source: u32,
        link: u32,
        control: u32,
        words: u32,
        rearm: bool,
    ) -> Result<usize, Error> {
        self.io.write(SAR, source);
        self.io.write(DAR, TXDR);
        self.io.write(LLP, link);
        self.io.write(CTL, control);
        self.io.write(CTL_H, words);
        self.io.write(CFG, CONFIG);
        self.io.write(CFG_H, DEST_CONFIG);
        if link != 0
            && (self.io.read(SAR) != source
                || self.io.read(DAR) != TXDR
                || self.io.read(LLP) != link
                || self.io.read(CTL) != control
                || self.io.read(CTL_H) != words
                || self.io.read(CFG) & !FIFO_EMPTY != CONFIG
                || self.io.read(CFG_H) != DEST_CONFIG)
        {
            return Err(Error::Start);
        }
        let fifo = if rearm {
            self.check_dma()?;
            if self.underrun() {
                return Err(Error::Underrun);
            }
            let fifo = self.words()?;
            if fifo < 8 {
                return Err(if cfg!(feature = "audio-engine-output-irq") {
                    Error::Deadline
                } else {
                    Error::Underrun
                });
            }
            fifo
        } else {
            0
        };
        // Publish all source stores before handing the block to the bus master.
        dma_barrier();
        self.pending = true;
        self.io.write(CH_EN, WE | BIT);
        if self.io.read(CH_EN) & BIT == 0 {
            return Err(Error::Start);
        }
        if !rearm {
            self.io
                .write(DMACR, (self.saved_dmacr & !0x1f) | REQUEST | 16);
        }
        if self.io.read(DMACR) & REQUEST == 0 {
            return Err(Error::Start);
        }
        Ok(fifo)
    }

    pub(super) fn set_chain_terminal(&mut self, source: u32, words: u32) {
        self.linked_tail_end = source + words * 4;
        self.linked_tail_words = words;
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

    pub(super) fn check_chain_prefill(&mut self) -> Result<(), Error> {
        self.check_dma()?;
        // The silent tail alone is bigger than the I²S FIFO. A sound chain
        // cannot terminate before switching on the serializer.
        if self.io.read(CH_EN) & 0x3f != BIT || self.io.read(RAW_TFR) & BIT != 0 {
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

    pub(super) fn complete_chain(&mut self) -> Result<bool, Error> {
        let terminal = self.io.read(RAW_TFR) & BIT != 0;
        let channels = self.io.read(CH_EN) & 0x3f;
        self.check_dma()?;
        if channels & !BIT != 0 {
            return Err(Error::Busy);
        }
        // These registers are sampled separately. Keep the sticky event and
        // the arena owned while any terminal condition is pending. The
        // caller bounds this by the overall transfer deadline.
        if !terminal || channels & BIT != 0 || self.io.read(LLP) != 0 || !self.chain_fifo_retired()
        {
            return Ok(false);
        }
        self.check_dma()?;
        self.release();
        Ok(true)
    }

    fn chain_fifo_retired(&mut self) -> bool {
        let config = self.io.read(CFG);
        if config & FIFO_EMPTY != 0 {
            return true;
        }
        // A disabled channel can report FIFO_EMPTY low. Accept this only
        // after natural retirement of the armed chain's full silent tail.
        // CH_EN auto-clears after the final destination bus transfer (TRM §8.3).
        self.linked_tail_end != 0
            && config & SUSPEND == 0
            && self.io.read(XFER) & 7 == 1
            && self.io.read(RAW_BLOCK) & BIT != 0
            && self.io.read(SAR) == self.linked_tail_end
            && self.io.read(CTL_H) & BLOCK_COUNT_MASK == self.linked_tail_words
            && self.io.read(CH_EN) & 0x3f == 0
    }

    /// Keep request 2 and the serializer available while the DMAC FIFO empties.
    /// A peer that stops accepting writes can leave the source quarantined.
    pub(super) fn halt(&mut self, halt: Halt) -> bool {
        if !self.owned {
            return true;
        }
        if !self.retire(halt) {
            return false;
        }
        if self.io.read(CH_EN) & 0x3f != 0 {
            return self.blocked(HaltDetail::Channel);
        }

        if self.io.read(DMACR) != self.saved_dmacr {
            self.io.write(DMACR, self.saved_dmacr);
            if self.io.read(DMACR) != self.saved_dmacr {
                return self.blocked(HaltDetail::Request);
            }
        }
        if self.io.read(XFER) & 7 != 0 {
            self.io.write(XFER, 0);
            if self.io.read(XFER) & 7 != 0 {
                return self.blocked(HaltDetail::Serializer);
            }
        }
        if self.io.read(CLR) & 3 != 0 {
            return self.blocked(HaltDetail::Clear);
        }
        if !self.clearing || self.io.read(FIFOLR) & 0x3f00_003f != 0 {
            self.io.write(CLR, 1);
            self.clearing = true;
            if self.io.read(CLR) & 3 != 0 {
                return self.blocked(HaltDetail::Clear);
            }
        }
        if self.io.read(FIFOLR) & 0x3f00_003f != 0 {
            return self.blocked(HaltDetail::I2sFifo);
        }
        self.io.write(INTCR, self.saved_intcr | TX_UNDERRUN_CLEAR);
        if self.underrun() {
            return self.blocked(HaltDetail::Underrun);
        }
        self.clear_events();
        if self.events_pending() {
            return self.blocked(HaltDetail::Events);
        }
        self.io.write(DMA_CFG, self.saved_dma_cfg);
        if self.io.read(DMA_CFG) & 1 != self.saved_dma_cfg {
            return self.blocked(HaltDetail::DmaConfig);
        }
        self.clearing = false;
        self.fault_zeros = false;
        self.owned = false;
        self.halt_detail = HaltDetail::None;
        true
    }

    fn retire(&mut self, halt: Halt) -> bool {
        if self.pending {
            let enabled = self.io.read(CH_EN) & BIT != 0;
            if !enabled
                && matches!(halt, Halt::LinkedMutedDrain)
                && self.linked_tail_end != 0
                && self.io.read(CFG) & FIFO_EMPTY == 0
                && self.complete_chain() == Ok(true)
            {
                return true;
            }
            let finished = !matches!(halt, Halt::LinkedMutedDrain)
                && !enabled
                && self.io.read(RAW_TFR) & BIT != 0
                && self.io.read(RAW_ERR) & BIT == 0;
            if !finished
                && !self.suspend_and_disable(enabled, enabled, !matches!(halt, Halt::Passive))
            {
                return false;
            }
            self.release();
        }
        true
    }

    fn suspend_and_disable(&mut self, enabled: bool, require_suspend: bool, muted: bool) -> bool {
        if enabled {
            self.linked_tail_end = 0;
            self.io.write(CFG, CONFIG | SUSPEND);
        }
        let config = self.io.read(CFG);
        if require_suspend && config & SUSPEND == 0 {
            return self.blocked(HaltDetail::Suspend);
        }
        if config & FIFO_EMPTY == 0 {
            // During isolated prefill, start TX to consume words already
            // queued while the DMA source remains suspended.
            if enabled && muted && self.io.read(XFER) & 7 == 0 && self.io.read(DMACR) & REQUEST != 0
            {
                let _ = self.start_tx();
            }
            return self.blocked(HaltDetail::DmaFifo);
        }
        if enabled {
            self.io.write(CH_EN, WE);
        }
        self.io.read(CH_EN) & BIT == 0 || self.blocked(HaltDetail::Channel)
    }

    pub(super) fn feed_fault_zeros(&mut self) -> bool {
        if self.io.read(XFER) & 7 != 1 {
            return false;
        }
        if !self.fault_zeros {
            if !self.owned || !self.retire(Halt::Passive) || self.io.read(CH_EN) & 0x3f != 0 {
                return false;
            }
            self.io.write(DMACR, self.saved_dmacr);
            if self.io.read(DMACR) & REQUEST != 0 {
                return false;
            }
        }

        let Ok(words) = self.words() else {
            return false;
        };
        for _ in words..FIFO_WORDS {
            self.io.write(TXDR, 0);
        }
        if !self.fault_zeros {
            if !self.words().is_ok_and(|words| words >= 8) {
                return false;
            }
            self.fault_zeros = true;
            // A transport fault may already have flagged underrun. Clear
            // once after the first refill and leave later underruns visible.
            self.io.write(INTCR, self.saved_intcr | TX_UNDERRUN_CLEAR);
        }
        !self.underrun()
    }

    fn release(&mut self) {
        dma_barrier();
        self.pending = false;
        self.linked_tail_end = 0;
        self.clear_events();
    }

    fn clear_events(&mut self) {
        for event in 0..5 {
            self.io.write(CLEAR_TFR + event * 8, BIT);
        }
    }

    fn events_pending(&mut self) -> bool {
        (0..5).any(|event| self.io.read(RAW_TFR + event * 8) & BIT != 0)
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
