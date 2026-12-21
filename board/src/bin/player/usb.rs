//! RKNanoD full-speed USB device, serviced by the player's foreground loop.
//!
//! TRM chapters 2–4 and 14 cover the clock gates, PHY and 16-bit UTMI bus.
//! The OTG core uses the Synopsys DWC2 device registers and slave-mode FIFOs.

#[path = "usb/control.rs"]
mod control;

use control::Request;

#[path = "usb/personality.rs"]
mod personality;
use echolab::device_protocol::{REPORT_LEN, Report};

pub use personality::{Audio, File};

const USB: usize = 0x6008_0000;
const CRU: usize = 0x4018_0000;
const GRF: usize = 0x5001_0000;

const GAHBCFG: usize = 0x008;
const GUSBCFG: usize = 0x00c;
const GRSTCTL: usize = 0x010;
const GINTSTS: usize = 0x014;
const GINTMSK: usize = 0x018;
const GRXSTSP: usize = 0x020;
const GRXFSIZ: usize = 0x024;
const GNPTXFSIZ: usize = 0x028;
const GNPTXSTS: usize = 0x02c;
const GSNPSID: usize = 0x040;
const GHWCFG2: usize = 0x048;
const GHWCFG3: usize = 0x04c;
const GHWCFG4: usize = 0x050;
const DIEPTXF1: usize = 0x104;

const DCFG: usize = 0x800;
const DCTL: usize = 0x804;
const DIEPMSK: usize = 0x810;
const DOEPMSK: usize = 0x814;
const DAINTMSK: usize = 0x81c;
const DIEPEMPMSK: usize = 0x834;
const DIEPCTL0: usize = 0x900;
const DIEPINT0: usize = 0x908;
const DIEPTSIZ0: usize = 0x910;
const DTXFSTS0: usize = 0x918;
const DIEPCTL1: usize = 0x920;
const DIEPINT1: usize = 0x928;
const DOEPCTL0: usize = 0xb00;
const DOEPINT0: usize = 0xb08;
const DOEPTSIZ0: usize = 0xb10;
const PCGCCTL: usize = 0xe00;
const FIFO0: usize = 0x1000;

const RX_READY: u32 = 1 << 4;
const BUS_RESET: u32 = 1 << 12;
const ENUM_DONE: u32 = 1 << 13;
const HOST_MODE: u32 = 1;
const RESET_CORE: u32 = 1;
const FLUSH_RX: u32 = 1 << 4;
const FLUSH_TX: u32 = 1 << 5;
const AHB_IDLE: u32 = 1 << 31;

const SOFT_DISCONNECT: u32 = 1 << 1;
const CLEAR_GLOBAL_IN_NAK: u32 = 1 << 8;
const CLEAR_GLOBAL_OUT_NAK: u32 = 1 << 10;
const POWER_ON_PROGRAM_DONE: u32 = 1 << 11;
const FULL_SPEED_UTMI: u32 = 1;
const STALL_NONZERO_STATUS: u32 = 1 << 2;
const ADDRESS_MASK: u32 = 0x7f << 4;

const EP_ENABLE: u32 = 1 << 31;
const EP_DISABLE: u32 = 1 << 30;
const DATA0: u32 = 1 << 28;
const SET_NAK: u32 = 1 << 27;
const CLEAR_NAK: u32 = 1 << 26;
const STALL: u32 = 1 << 21;
const ACTIVE: u32 = 1 << 15;
const EP1_INTERRUPT: u32 = (1 << 22) | (3 << 18) | ACTIVE | REPORT_LEN as u32;
const ONE_PACKET: u32 = 1 << 19;
const THREE_SETUPS: u32 = 3 << 29;

const IN_NAK_EFFECTIVE: u32 = 1 << 6;
const EP_DISABLED: u32 = 1 << 1;
const TRANSFER_DONE: u32 = 1;
const OUT_SETUP_FLAGS: u32 = (1 << 15) | (1 << 6) | (1 << 3);
const OUT_STATUS_PHASE: u32 = 1 << 5;

const RX_OUT_DATA: u32 = 2;
const RX_OUT_DONE: u32 = 3;
const RX_SETUP_DONE: u32 = 4;
const RX_SETUP: u32 = 6;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Setup,
    SetupPending,
    DataIn,
    DataInTerminator,
    StatusOut,
    DataOut,
    ReportReceived,
    BadReport,
    StatusIn,
}

pub struct Usb {
    running: bool,
    dedicated_fifos: bool,
    configured: bool,
    halted: bool,
    idle: u8,
    phase: Phase,
    setup: Option<[u8; 8]>,
    request: Report,
    reply: Report,

    alternate: personality::Alternate,
}

impl Usb {
    pub const fn idle() -> Self {
        Self {
            running: false,
            dedicated_fifos: false,
            configured: false,
            halted: false,
            idle: 0,
            phase: Phase::Setup,
            setup: None,
            request: [0; REPORT_LEN],
            reply: [0; REPORT_LEN],

            alternate: personality::Alternate::new(),
        }
    }
    pub fn new() -> Self {
        let mut device = Self::idle();

        masked(CRU + 0x80, 1 << 7, 0); // clk_usbphy
        masked(CRU + 0x94, (1 << 5) | (1 << 3), 0); // clk24m and pclk_grf
        masked(CRU + 0x98, 1 << 10, 0); // hclk_usbc
        masked(CRU + 0xc0, 0x7, 0); // USB resets deasserted
        masked(GRF + 0xb0, 0x7, 0); // Normal USB pad path
        masked(GRF + 0xb4, 0x0201, 0); // Use PHY ID and controller UTMI controls
        masked(GRF + 0xb8, 1, 0); // Keep the PHY PLL powered in suspend

        // Validate the core before writing its device registers.
        let id = read(GSNPSID);
        if id >> 16 != 0x4f54 {
            return device;
        }
        write(PCGCCTL, 0);
        write(GAHBCFG, 0); // Slave FIFO access, with external IRQ delivery masked
        write(GINTMSK, 0);

        // Select the integrated 16-bit UTMI PHY and peripheral mode. The
        // Nano loader already initialized this PHY. Preserve its analog trim
        // and avoid resetting the PLL, which can also clock other peripherals.
        const FORCE_DEVICE: u32 = 1 << 30;
        const FORCE_HOST: u32 = 1 << 29;
        const PHY_SELECT: u32 = (1 << 6) | (1 << 4) | (1 << 3);
        update(GUSBCFG, FORCE_HOST | PHY_SELECT, FORCE_DEVICE | (1 << 3));
        if !wait(GINTSTS, HOST_MODE, 0, 10_000) {
            return device;
        }

        write(DCTL, SOFT_DISCONNECT);
        if !wait(GRSTCTL, AHB_IDLE, AHB_IDLE, 10_000) {
            return device;
        }
        write(GRSTCTL, RESET_CORE);
        if !wait(GRSTCTL, RESET_CORE, 0, 10_000) {
            return device;
        }
        update(
            GUSBCFG,
            FORCE_HOST | PHY_SELECT | (0xf << 10),
            FORCE_DEVICE | (1 << 3) | (5 << 10),
        );
        if !wait(GINTSTS, HOST_MODE, 0, 10_000) {
            return device;
        }

        write(DCTL, SOFT_DISCONNECT | POWER_ON_PROGRAM_DONE);
        write(PCGCCTL, 0);
        write(DCFG, FULL_SPEED_UTMI | STALL_NONZERO_STATUS);
        for _ in 0..256 {
            core::hint::spin_loop();
        }
        write(DCTL, SOFT_DISCONNECT);
        device.dedicated_fifos = read(GHWCFG4) & (1 << 25) != 0;
        if read(GHWCFG2) & (1 << 19) != 0 {
            // TRM §14.1.1 specifies 308 FIFO words. RX, nonperiodic IN
            // (EP0), and periodic/dedicated IN (EP1) use 256 words total.
            if read(GHWCFG3) >> 16 < 256 {
                return device;
            }
            write(GRXFSIZ, 128);
            write(GNPTXFSIZ, (64 << 16) | 128);
            write(DIEPTXF1, (64 << 16) | 192);
        }
        write(GINTSTS, u32::MAX);
        device.reset_bus();

        // Preserve a visible disconnect across handoff from a USB loader.
        // This startup-only spin uses no timers or host-dependent conditions.
        for _ in 0..192_000 {
            core::hint::spin_loop();
        }
        write(DCTL, CLEAR_GLOBAL_IN_NAK | CLEAR_GLOBAL_OUT_NAK);
        device.running = true;
        device
    }

    pub fn configured(&self) -> bool {
        self.configured
    }

    /// A new SETUP can wait in the RX FIFO during an SD block. Once a
    /// control transfer starts, prioritize its handshake before another read.
    pub fn control_pending(&self) -> bool {
        self.running
            && (self.phase != Phase::Setup || self.setup.is_some() || read(GINTSTS) & RX_READY != 0)
    }

    #[cfg(not(feature = "audio-engine-output-irq"))]
    pub fn poll(&mut self, mut serve: impl FnMut(&[u8; 64]) -> [u8; 64]) {
        self.poll_inner(&mut serve, |_| {});
    }

    #[cfg(feature = "audio-engine-output-irq")]
    pub fn running(&self) -> bool {
        self.running
    }

    #[cfg(feature = "audio-engine-output-irq")]
    pub fn refuse_loader(&mut self) {
        if self.reply[1] == 0x85 {
            self.reply[1] = 0xe5;
        }
    }

    #[cfg(feature = "audio-engine-output-irq")]
    pub fn poll_native(
        &mut self,
        active: bool,
        defer_reset: bool,
        serve: impl FnMut(&Report) -> Report,
    ) {
        self.poll_with_budget(serve, |_| {}, active, defer_reset);
    }

    fn poll_inner(&mut self, serve: impl FnMut(&Report) -> Report, out: impl FnMut(&[u8])) {
        self.poll_with_budget(serve, out, false, false);
    }

    fn poll_with_budget(
        &mut self,
        mut serve: impl FnMut(&Report) -> Report,
        out: impl FnMut(&[u8]),
        native_active: bool,
        defer_reset: bool,
    ) {
        if !self.running {
            return;
        }
        let mut out = out;
        let status = read(GINTSTS);
        if status & BUS_RESET != 0 {
            // The player observes BUS_RESET and stops native playback. Leave
            // the reset pending until then to keep its FIFO waits off that path.
            if defer_reset {
                return;
            }
            write(GINTSTS, BUS_RESET);
            self.reset_bus();
        }
        if status & ENUM_DONE != 0 {
            write(GINTSTS, ENUM_DONE);
            self.arm_setup();
        }

        // One control transfer fits in a handful of RX status entries.
        // Bound this work even if the host keeps adding entries.
        // Return to TX between individual control-transfer stages.
        let budget = if native_active { 1 } else { 12 };
        for _ in 0..budget {
            if read(GINTSTS) & RX_READY == 0 {
                self.advance_after_rx();
                break;
            }
            if self.receive(
                &mut out,
                #[cfg(not(feature = "audio-engine-output-irq"))]
                false,
            ) {
                self.reply = serve(&self.request);
                self.status_in();
            }
        }
    }

    fn reset_bus(&mut self) {
        update(DCFG, ADDRESS_MASK, 0);
        write(DIEPEMPMSK, 0);
        write(DIEPMSK, 0);
        write(DOEPMSK, 0);
        write(DAINTMSK, 0);

        // Stop inherited transfers before resetting the FIFOs.
        for endpoint in [DIEPCTL0, DIEPCTL1] {
            stop_in(endpoint);
            write(endpoint, SET_NAK);
        }
        for endpoint in [DOEPCTL0, DOEPCTL0 + 0x20, DOEPCTL0 + 0x40, DOEPCTL0 + 0x60] {
            update(endpoint, 0, SET_NAK);
        }
        write(GRSTCTL, FLUSH_TX | (0x10 << 6)); // All Tx FIFOs
        wait(GRSTCTL, FLUSH_TX, 0, 128);
        write(GRSTCTL, FLUSH_RX);
        wait(GRSTCTL, FLUSH_RX, 0, 128);
        for register in [DIEPINT0, DIEPINT1, DOEPINT0] {
            write(register, u32::MAX);
        }

        self.reset_alternate();
        self.configured = false;
        self.halted = false;
        self.idle = 0;
        self.setup = None;
        self.reply = [0; REPORT_LEN];
        self.arm_setup();
    }

    fn arm_setup(&mut self) {
        self.phase = Phase::Setup;
        self.arm_out(24);
    }

    fn arm_out(&self, size: u32) {
        write(DOEPTSIZ0, THREE_SETUPS | ONE_PACKET | size);
        write(DOEPCTL0, EP_ENABLE | CLEAR_NAK); // EP0 MPS encoding 0 = 64 bytes
    }

    /// During SD polling the filesystem owns the UI. Progress only
    /// transport phases. Leave a completed report in place for poll()
    /// to dispatch exactly once after the sector returns.
    pub fn progress(&mut self) {
        if !self.running || self.phase == Phase::ReportReceived {
            return;
        }
        let status = read(GINTSTS);
        if status & (BUS_RESET | ENUM_DONE) != 0 {
            return;
        }
        if status & RX_READY != 0 {
            // Only ReportReceived on entry can yield true.
            // Drain alternate endpoint data without staging it on the SD stack.
            self.receive(
                |_| {},
                #[cfg(not(feature = "audio-engine-output-irq"))]
                true,
            );
        } else {
            self.advance_after_rx();
        }
    }
    fn receive(
        &mut self,
        out: impl FnMut(&[u8]),
        #[cfg(not(feature = "audio-engine-output-irq"))] discard_alternate: bool,
    ) -> bool {
        let status = read(GRXSTSP);
        let endpoint = status & 0xf;
        let count = ((status >> 4) & 0x7ff) as usize;
        let packet = (status >> 17) & 0xf;

        if endpoint != 0
            && self.receive_alternate(
                endpoint,
                packet,
                count,
                out,
                #[cfg(not(feature = "audio-engine-output-irq"))]
                discard_alternate,
            )
        {
            return false;
        }
        match (endpoint, packet, count) {
            (0, RX_SETUP, 8) => {
                let a = read(FIFO0).to_le_bytes();
                let b = read(FIFO0).to_le_bytes();
                self.setup = Some([a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]]);
            }
            (0, RX_SETUP_DONE, 0) => {
                write(DOEPINT0, OUT_SETUP_FLAGS | TRANSFER_DONE);
                if let Some(setup) = self.setup.take() {
                    self.handle_setup(setup);
                } else {
                    self.stall();
                }
            }
            (0, RX_OUT_DATA, REPORT_LEN) if self.phase == Phase::DataOut => {
                for word in self.request.chunks_exact_mut(4) {
                    word.copy_from_slice(&read(FIFO0).to_le_bytes());
                }
                self.phase = Phase::ReportReceived;
            }
            (0, RX_OUT_DONE, 0) => {
                write(DOEPINT0, TRANSFER_DONE | OUT_STATUS_PHASE);
                if self.setup.is_some() {
                    return false;
                }
                match self.phase {
                    Phase::ReportReceived => return true,
                    Phase::BadReport => self.stall(),
                    Phase::StatusOut => self.phase = Phase::SetupPending,
                    _ => {}
                }
            }
            _ => {
                for _ in 0..count.div_ceil(4) {
                    read(FIFO0);
                }
                if endpoint == 0 && packet == RX_OUT_DATA && self.phase == Phase::DataOut {
                    self.phase = Phase::BadReport;
                }
                if endpoint == 0 && packet == RX_SETUP {
                    self.setup = None;
                }
            }
        }
        false
    }

    fn handle_setup(&mut self, setup: [u8; 8]) {
        // A new SETUP cancels any pending EP0 IN response. Clear stale
        // completion flags before arming a transfer for the new request.
        let interrupted = matches!(self.phase, Phase::DataIn | Phase::DataInTerminator)
            && read(DIEPINT0) & TRANSFER_DONE == 0;
        if stop_in(DIEPCTL0) || interrupted {
            write(GRSTCTL, FLUSH_TX);
            wait(GRSTCTL, FLUSH_TX, 0, 128);
        }
        write(DIEPINT0, u32::MAX);
        write(DIEPCTL0, SET_NAK);

        if self.setup_alternate(setup) {
            return;
        }
        match control::decode(setup, self.configured) {
            Request::Descriptor(bytes, length) => self.data_in(bytes, length),
            Request::Address(address) => {
                // DWC2 latches the address for use after the status handshake.
                update(DCFG, ADDRESS_MASK, u32::from(address) << 4);
                self.status_in();
            }
            Request::GetConfiguration => self.data_in(&[u8::from(self.configured)], 1),
            Request::Configure(configured) => {
                self.configure(configured);
                self.status_in();
            }
            Request::GetInterface => self.data_in(&[0], 1),
            Request::SetInterface => {
                self.configure(true);
                self.status_in();
            }
            Request::GetStatus(endpoint_one) => {
                self.data_in(&[u8::from(endpoint_one && self.halted), 0], 2);
            }
            Request::SetHalt(halted) => {
                self.halted = halted;
                let state = if halted { STALL } else { DATA0 | SET_NAK };
                write(DIEPCTL1, EP1_INTERRUPT | state);
                self.status_in();
            }
            Request::GetIdle => self.data_in(&[self.idle], 1),
            Request::SetIdle(idle) => {
                self.idle = idle;
                self.status_in();
            }
            Request::GetReport(length) => {
                let len = length as usize;
                let phase = if len > REPORT_LEN {
                    Phase::DataInTerminator
                } else {
                    Phase::DataIn
                };
                if self.start_in(&self.reply[..len.min(REPORT_LEN)]) {
                    self.phase = phase;
                } else {
                    self.stall();
                }
            }
            Request::SetReport => {
                self.phase = Phase::DataOut;
                self.arm_out(REPORT_LEN as u32);
            }
            Request::Stall => self.stall(),
        }
    }

    fn configure(&mut self, configured: bool) {
        self.configured = configured;
        self.halted = false;
        self.idle = 0;
        self.reply = [0; REPORT_LEN];
        // No interrupt transfers are queued. The active endpoint NAKs polls.
        write(
            DIEPCTL1,
            if configured {
                EP1_INTERRUPT | DATA0 | SET_NAK
            } else {
                SET_NAK
            },
        );
    }

    fn data_in(&mut self, data: &[u8], requested: u16) {
        if self.start_in(&data[..data.len().min(usize::from(requested))]) {
            self.phase = Phase::DataIn;
        } else {
            self.stall();
        }
    }

    fn status_in(&mut self) {
        if self.start_in(&[]) {
            self.phase = Phase::StatusIn;
        } else {
            self.stall();
        }
    }

    fn start_in(&self, data: &[u8]) -> bool {
        let available = read(if self.dedicated_fifos {
            DTXFSTS0
        } else {
            GNPTXSTS
        });
        if (available & 0xffff) < data.len().div_ceil(4) as u32
            || (!self.dedicated_fifos && available & 0xff0000 == 0)
        {
            return false;
        }

        write(DIEPTSIZ0, ONE_PACKET | data.len() as u32);
        write(DIEPCTL0, EP_ENABLE | CLEAR_NAK);
        for chunk in data.chunks(4) {
            let mut word = [0; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            write(FIFO0, u32::from_le_bytes(word));
        }
        true
    }

    fn advance_after_rx(&mut self) {
        // SETUP can arrive with OUT disabled and NAKs both directions.
        // Drain queued SETUP before clearing that NAK for an older transfer.
        if self.setup.is_some() {
            return;
        }
        if self.phase == Phase::SetupPending {
            self.arm_setup();
            return;
        }
        let flags = read(DIEPINT0);
        if flags & TRANSFER_DONE == 0 {
            return;
        }
        write(DIEPINT0, TRANSFER_DONE);

        if self.continue_descriptor() {
            return;
        }
        match self.phase {
            Phase::DataIn => {
                self.phase = Phase::StatusOut;
                self.arm_out(0);
            }
            Phase::DataInTerminator => self.data_in(&[], 0),
            Phase::StatusIn => self.arm_setup(),
            _ => {}
        }
    }

    fn stall(&mut self) {
        self.arm_setup();
        update(DOEPCTL0, 0, STALL);
        write(DIEPCTL0, STALL | CLEAR_NAK);
    }
}

/// Stop an IN transfer without waiting on a cable or a host handshake.
fn stop_in(endpoint: usize) -> bool {
    if read(endpoint) & EP_ENABLE == 0 {
        return false;
    }
    update(endpoint, 0, SET_NAK);
    wait(endpoint + 8, IN_NAK_EFFECTIVE, IN_NAK_EFFECTIVE, 128);
    update(endpoint, 0, EP_DISABLE | SET_NAK);
    wait(endpoint + 8, EP_DISABLED, EP_DISABLED, 128);
    true
}

fn wait(offset: usize, mask: u32, wanted: u32, limit: u32) -> bool {
    (0..limit).any(|_| read(offset) & mask == wanted)
}

fn read(offset: usize) -> u32 {
    // SAFETY: callers provide aligned DWC2 MMIO offsets for this SoC.
    unsafe { ((USB + offset) as *const u32).read_volatile() }
}

fn write(offset: usize, value: u32) {
    // SAFETY: the foreground player exclusively owns this controller.
    unsafe { ((USB + offset) as *mut u32).write_volatile(value) };
}

fn update(offset: usize, clear: u32, set: u32) {
    write(offset, (read(offset) & !clear) | set);
}

fn masked(register: usize, mask: u32, value: u32) {
    // SAFETY: aligned CRU and GRF MMIO, with upper-half write enables.
    unsafe { (register as *mut u32).write_volatile((mask << 16) | value) };
}
