//! Immutable startup observations and explicit standalone qualification commands.
use core::cell::Cell;
use echolab::live::Report;
use echolab_board::core_start::{self, Refusal};

#[path = "handoff/cal_probe.rs"]
mod cal_probe;
#[cfg(feature = "live-dma-trial")]
#[path = "handoff/dma_trial.rs"]
mod dma_trial;

// Dedicated to the standalone diagnostic. The optional DMA trial pool ends
// below this span and the CAL marker line is at 0x0300_7fe0.
const STATE_ADDRESS: usize = 0x0300_7000;
const STATE_LIMIT: usize = 0x0300_7200;
const _: () = assert!(STATE_ADDRESS + core::mem::size_of::<State>() <= STATE_LIMIT);
const _: () = assert!(STATE_ADDRESS.is_multiple_of(core::mem::align_of::<State>()));

pub struct Handoff {
    state: &'static State,
}

struct State {
    probe_used: Cell<bool>,
    #[cfg(feature = "live-dma-trial")]
    dma_trial: dma_trial::Trial,
    #[cfg(feature = "live-dma-trial")]
    quarantined: Cell<bool>,
    dma: [[u32; 13]; 2],
    irq: [u32; 3],
    cal_clock: [u32; 13],
    cal_state: [u32; 9],
}

impl Handoff {
    // Keep capture temporaries out of the long-lived menu stack frame.
    #[inline(never)]
    pub fn capture() -> Self {
        const CRU: usize = 0x4018_0000;
        const DMA: usize = 0x6000_0000;
        const I2S: usize = 0x4003_0000;
        // SAFETY: aligned word reads from a fixed list of configuration and
        // status registers only. No FIFO ports, clear registers or host offsets.
        let read = |addr: usize| unsafe { (addr as *const u32).read_volatile() };
        let mut pages = [[u32::MAX; 13]; 2];
        let [core, dma] = &mut pages;
        core[..5].copy_from_slice(&[0x84, 0x9c, 0xa0, 0xc0, 0xc4].map(|off| read(CRU + off)));
        core[5..9].copy_from_slice(&[0xe000_e100, 0xe000_e200, 0xe000_e300, 0xe000_ed04].map(read));
        // I²S1 is IRQ 32, just beyond the bank containing DMAC1 IRQ 6.
        let irq = [0xe000_e104, 0xe000_e204, 0xe000_e304].map(read);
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
        // SAFETY: this diagnostic runs on Core A before menu clock or power
        // setup, with interrupts masked and the CRU already accessible above.
        let cal = unsafe { core_start::capture_hardware() };
        let status = cal.validate().err().map_or(0, refusal_code);
        let mut clock = [0; 13];
        clock[..3].copy_from_slice(&cal.apll);
        clock[3] = cal.mode;
        clock[4] = cal.clock_select;
        clock[5..].copy_from_slice(&cal.gates);
        let mut cal_state_words = [0; 9];
        cal_state_words[..3].copy_from_slice(&cal.resets);
        cal_state_words[3] = u32::from(cal.power.is_some()) | (u32::from(cal.core.is_some()) << 1);
        cal_state_words[4] = status;
        cal_state_words[5..7].copy_from_slice(&cal.power.unwrap_or_default());
        cal_state_words[7..9].copy_from_slice(&cal.core.unwrap_or_default());
        let state = STATE_ADDRESS as *mut State;
        // SAFETY: startup calls capture once, with interrupts masked. The
        // standalone linker profile never loads data here. Only this owner,
        // disjoint from the optional DMA pool and CAL marker, accesses State.
        unsafe {
            state.write(State {
                probe_used: Cell::new(false),
                #[cfg(feature = "live-dma-trial")]
                dma_trial: dma_trial::Trial::new(),
                #[cfg(feature = "live-dma-trial")]
                quarantined: Cell::new(false),
                dma: pages,
                irq,
                cal_clock: clock,
                cal_state: cal_state_words,
            })
        };
        Self {
            state: unsafe { &*state },
        }
    }

    pub fn reply(&self, request: &Report, loader_pending: bool) -> Option<Report> {
        self.state.reply(request, loader_pending)
    }

    pub fn quarantined(&self) -> bool {
        self.state.quarantined()
    }
}

impl State {
    fn quarantined(&self) -> bool {
        #[cfg(feature = "live-dma-trial")]
        return self.quarantined.get() || self.dma_trial.quarantined();
        #[cfg(not(feature = "live-dma-trial"))]
        false
    }

    #[inline(never)]
    fn reply(&self, request: &Report, loader_pending: bool) -> Option<Report> {
        if request[..2] == [1, 0x05] && self.quarantined() {
            let mut rejected = [0; 64];
            rejected[..4].copy_from_slice(&request[..4]);
            rejected[1] = 0xff;
            return Some(rejected);
        }
        if request[..2] == [1, 0x15]
            && request[4..8] == *b"CALB"
            && request[8..].iter().all(|&b| b == 0)
        {
            let mut words = [0; 14];
            if loader_pending {
                words[0] = 17;
            } else if self.probe_used.replace(true) {
                words[0] = 16;
            } else {
                #[cfg(feature = "live-dma-trial")]
                if self.dma_trial.attempted() {
                    words[0] = 17;
                    return Some(cal_probe::reply(request, words));
                }
                words = cal_probe::run();
                #[cfg(feature = "live-dma-trial")]
                self.quarantined.set(words[0] == 14 || words[1] >= 2);
            }
            return Some(cal_probe::reply(request, words));
        }
        #[cfg(feature = "live-dma-trial")]
        if let Some(reply) = self
            .dma_trial
            .reply(request, loader_pending || self.quarantined())
        {
            return Some(reply);
        }
        let (magic, page): (&[u8; 4], &[u32]) = match (request[0], request[1], request[4]) {
            (1, 0x10, index @ 0..=1) => (b"DMA1", &self.dma[usize::from(index)]),
            (1, 0x10, 2) => (b"DMA1", &self.irq),
            (1, 0x14, 0) => (b"CAL1", &self.cal_clock),
            (1, 0x14, 1) => (b"CAL1", &self.cal_state),
            _ => return None,
        };
        if request[5..].iter().any(|&b| b != 0) {
            return None;
        }
        let mut out = *request;
        out[1] |= 0x80;
        out[4..8].copy_from_slice(magic);
        out[8] = request[4];
        // The checked request padding supplies reserved zero words on short pages.
        for (dst, word) in out[12..].chunks_exact_mut(4).zip(page) {
            dst.copy_from_slice(&word.to_le_bytes());
        }
        Some(out)
    }
}

fn refusal_code(refusal: Refusal) -> u32 {
    match refusal {
        Refusal::PmuOrGrfInaccessible => 1,
        Refusal::WrongCore => 2,
        Refusal::CoreAlreadyReleased => 3,
        Refusal::HighDomainOff => 4,
        Refusal::MemoryPathGatedOrReset => 5,
        Refusal::ClockProfile => 6,
        Refusal::InvalidImage => 7,
    }
}
