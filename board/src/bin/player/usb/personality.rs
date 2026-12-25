#[path = "audio.rs"]
mod audio;
#[path = "file.rs"]
mod file;
#[path = "storage.rs"]
mod storage;
pub use audio::Audio;
pub use file::File;

use super::*;
use opendac::ui::UsbMode;

const AUDIO_OUT: usize = DOEPCTL0 + 0x40;
const BULK_OUT: usize = DOEPCTL0 + 0x20;
const SET_GLOBAL_OUT_NAK: u32 = 1 << 9;
const GLOBAL_OUT_NAK: u32 = 1 << 7;
const INCOMPLETE_ISO_OUT: u32 = 1 << 21;
const ODD_FRAME: u32 = 1 << 29;
const ISO: u32 = ACTIVE | (1 << 18) | audio::PACKET as u32;

// bcdDevice separates these descriptors from the USB control interface.
// The three modes share OpenDAC's VID/PID and use distinct product strings.
const DAC_DEVICE: [u8; 18] = device(2);
const FILE_DEVICE: [u8; 18] = device(3);

const fn device(revision: u8) -> [u8; 18] {
    let [vid_lo, vid_hi] = opendac::device_protocol::USB_VID.to_le_bytes();
    let [pid_lo, pid_hi] = opendac::device_protocol::USB_PID.to_le_bytes();
    [
        18, 1, 0, 2, 0, 0, 0, 64, vid_lo, vid_hi, pid_lo, pid_hi, revision, 1, 1, 2, 0, 1,
    ]
}

pub(super) struct Alternate {
    mode: UsbMode,
    stream: bool,
    epoch: u32,
    descriptor_tail: &'static [u8],
    iso_frame: u16,
    stopping_out: bool,
    halt_in: bool,
    halt_out: bool,
    bulk_armed: bool,
    bulk_done: bool,
    bulk_reset: bool,
}

impl Alternate {
    pub(super) const fn new() -> Self {
        Self {
            mode: UsbMode::Control,
            stream: false,
            epoch: 0,
            descriptor_tail: &[],
            iso_frame: 0,
            stopping_out: false,
            halt_in: false,
            halt_out: false,
            bulk_armed: false,
            bulk_done: false,
            bulk_reset: false,
        }
    }
}

impl Usb {
    pub fn connect(mode: UsbMode) -> Self {
        let mut usb = Self::new_device(mode == UsbMode::File);
        usb.alternate.mode = mode;
        usb
    }

    pub fn disconnect(&mut self) -> bool {
        if self.running {
            write(DCTL, SOFT_DISCONNECT);
            self.running = read(DCTL) & SOFT_DISCONNECT == 0;
        }
        !self.running
    }

    pub fn session(&self) -> bool {
        self.running && read(0) & (1 << 19) != 0
    }

    pub fn is_control(&self) -> bool {
        self.alternate.mode == UsbMode::Control
    }

    pub fn operational(&self) -> bool {
        self.running
    }

    pub(super) fn reset_alternate(&mut self) {
        self.alternate.descriptor_tail = &[];
        if self.alternate.mode == UsbMode::Control {
            return;
        }
        let mode = self.alternate.mode;
        update(DCTL, 0, CLEAR_GLOBAL_OUT_NAK);
        let epoch = self.alternate.epoch.wrapping_add(1);
        self.alternate = Alternate::new();
        self.alternate.mode = mode;
        self.alternate.epoch = epoch;
        for ep in [BULK_OUT, AUDIO_OUT] {
            write(ep, SET_NAK);
            write(ep + 8, u32::MAX);
        }
    }

    pub(super) fn continue_descriptor(&mut self) -> bool {
        let tail = core::mem::take(&mut self.alternate.descriptor_tail);
        if tail.is_empty() || self.phase != Phase::DataIn {
            return false;
        }
        self.data_in(tail, tail.len() as u16);
        true
    }

    pub(super) fn setup_alternate(&mut self, setup: [u8; 8]) -> bool {
        self.alternate.descriptor_tail = &[];
        let mode = self.alternate.mode;
        if mode == UsbMode::Control {
            return false;
        }
        let [kind, req, vl, vh, il, ih, ll, lh] = setup;
        let value = u16::from_le_bytes([vl, vh]);
        let index = u16::from_le_bytes([il, ih]);
        let len = u16::from_le_bytes([ll, lh]);
        let dac = mode == UsbMode::Dac;
        let valid_iface = self.configured && (index == 0 || dac && index == 1);
        let valid_ep = self.configured
            && if dac {
                self.alternate.stream && index == 2
            } else {
                matches!(index, 1 | 0x81)
            };
        match (kind, req, value, index, len) {
            // Read-only File link diagnostics, independent of disk state.
            (0xc0, 0x51, 0, 0, 32) if !dac => {
                let mut report = [0; 32];
                for (dst, reg) in report.chunks_exact_mut(4).zip([
                    GHWCFG2, GHWCFG3, GHWCFG4, GRXFSIZ, GNPTXFSIZ, DIEPTXF1, DCFG, DSTS,
                ]) {
                    dst.copy_from_slice(&read(reg).to_le_bytes());
                }
                self.data_in(&report, len);
            }
            (0x80, 6, 0x100, 0, 1..) => {
                self.data_in(if dac { &DAC_DEVICE } else { &FILE_DEVICE }, len);
            }
            (0x80, 6, 0x200, 0, 1..) if dac => {
                let config = &descriptors::DAC;
                let count = config.len().min(usize::from(len));
                let first = count.min(64);
                self.data_in(&config[..first], first as u16);
                self.alternate.descriptor_tail = &config[first..count];
            }
            (0x80, 6, 0x200 | 0x600 | 0x700, 0, 1..) if !dac => {
                if let Some(data) =
                    descriptors::file_descriptor(vh, self.hs_capable, self.high_speed)
                {
                    self.data_in(data, len);
                } else {
                    self.stall();
                }
            }
            (0x80, 6, 0x302, 0x409, 1..) => {
                const DAC_NAME: [u8; 28] = control::usb_string("Echo Nano DAC");
                const FILE_NAME: [u8; 30] = control::usb_string("Echo Nano File");
                self.data_in(if dac { &DAC_NAME } else { &FILE_NAME }, len);
            }
            (0x80, 6, 0x300, 0, 1..)
            | (0x80, 6, 0x301, 0x409, 1..)
            | (0x00, 5, 0..=127, 0, 0)
            | (0x80, 8, 0, 0, 1)
            | (0x80, 0, 0, 0, 2)
            | (0x82, 0, 0, 0 | 0x80, 2) => return false,
            (0x00, 9, 0..=1, 0, 0) => {
                if dac {
                    self.set_stream(false);
                } else {
                    self.reset_bulk();
                }
                self.configured = value == 1;
                self.status_in();
            }
            (0x81, 10, 0, _, 1) if valid_iface => {
                self.data_in(&[u8::from(index == 1 && self.alternate.stream)], 1);
            }
            (0x01, 11, 0, _, 0) if valid_iface => {
                if dac && index == 1 {
                    self.set_stream(false);
                } else if !dac {
                    self.reset_bulk();
                }
                self.status_in();
            }
            (0x01, 11, 1, 1, 0) if valid_iface && dac => {
                self.set_stream(true);
                self.status_in();
            }
            (0x81, 0, 0, _, 2) if valid_iface => self.data_in(&[0, 0], 2),
            (0x82, 0, 0, _, 2) if valid_ep => {
                let halted = !dac
                    && if index == 1 {
                        self.alternate.halt_out
                    } else {
                        self.alternate.halt_in
                    };
                self.data_in(&[u8::from(halted), 0], 2);
            }
            (0x02, 1 | 3, 0, _, 0) if valid_ep && !dac => {
                self.set_bulk_halt(index == 0x81, req == 3);
                self.status_in();
            }
            (0xa1, 0xfe, 0, 0, 1) if valid_iface && !dac => self.data_in(&[1], 1),
            (0x21, 0xff, 0, 0, 0) if valid_iface && !dac => {
                // BOT Reset leaves endpoint halt states intact. CLEAR_FEATURE
                // from the host restores both data toggles separately.
                self.alternate.bulk_reset = true;
                self.status_in();
            }
            _ => self.stall(),
        }
        true
    }

    fn set_stream(&mut self, enabled: bool) {
        if self.alternate.stream == enabled {
            return;
        }
        self.alternate.stream = enabled;
        self.alternate.epoch = self.alternate.epoch.wrapping_add(1);
        if !enabled {
            self.stop_out(AUDIO_OUT);
        }
    }

    fn stop_out(&mut self, ep: usize) {
        if ep == BULK_OUT {
            self.alternate.bulk_armed = false;
        }
        if read(ep) & EP_ENABLE != 0 && !self.alternate.stopping_out {
            self.alternate.stopping_out = true;
            update(DCTL, 0, SET_GLOBAL_OUT_NAK);
        }
    }

    fn service_out_stop(&mut self, ep: usize, config: u32) {
        if !self.alternate.stopping_out || read(GINTSTS) & GLOBAL_OUT_NAK == 0 {
            return;
        }
        if read(ep) & EP_ENABLE != 0 {
            write(ep, config | EP_DISABLE | SET_NAK);
            return;
        }
        write(ep + 8, EP_DISABLED);
        update(DCTL, 0, CLEAR_GLOBAL_OUT_NAK);
        self.alternate.stopping_out = false;
    }

    fn service_iso(&mut self) {
        if read(GINTSTS) & INCOMPLETE_ISO_OUT != 0 {
            write(GINTSTS, INCOMPLETE_ISO_OUT);
        }
        // Snapshot EPENA before the frame counter. If a packet completes
        // between reads, defer rearming to the next poll. Using an earlier
        // frame with a newly cleared EPENA would select the wrong parity.
        let ctl = read(AUDIO_OUT);
        let frame = ((read(DSTS) >> 8) & 0x3fff) as u16;
        if self.alternate.stopping_out {
            self.service_out_stop(AUDIO_OUT, ISO);
        } else if ctl & EP_ENABLE != 0
            && (frame.wrapping_sub(self.alternate.iso_frame) & 0x3fff) < 0x2000
            && frame != self.alternate.iso_frame
        {
            self.stop_out(AUDIO_OUT);
            return;
        }
        if self.alternate.stream && !self.alternate.stopping_out && ctl & EP_ENABLE == 0 {
            let frame = (frame + 1) & 0x3fff;
            self.alternate.iso_frame = frame;
            write(AUDIO_OUT + 0x10, ONE_PACKET | audio::PACKET as u32);
            let parity = if frame & 1 == 0 { DATA0 } else { ODD_FRAME };
            write(AUDIO_OUT, ISO | EP_ENABLE | CLEAR_NAK | parity);
        }
    }

    pub fn poll_audio(&mut self, audio: &mut Audio) {
        let epoch = self.alternate.epoch;
        self.poll_alternate(|packet| audio.receive(packet));
        if epoch != self.alternate.epoch || !self.session() {
            audio.clear();
        }
        if self.running {
            self.service_iso();
        }
    }

    pub fn streaming(&self) -> bool {
        self.configured && self.alternate.stream && self.session() && read(DSTS) & 1 == 0
    }

    pub(super) fn receive_alternate(
        &mut self,
        endpoint: u32,
        packet: u32,
        count: usize,
        mut out: impl FnMut(&[u8]),
    ) -> bool {
        let dac = self.alternate.mode == UsbMode::Dac;
        let file = self.alternate.mode == UsbMode::File;
        if !(dac && endpoint == 2 || file && endpoint == 1) {
            return false;
        }

        let mps = if dac { audio::PACKET } else { self.bulk_mps() };
        if packet == RX_OUT_DATA && count <= mps {
            let mut bytes = [0u8; descriptors::HIGH_SPEED_BULK_MPS];
            // Keep variable-length copies out of the sector hot path.
            let (words, tail) = bytes[..count].as_chunks_mut::<4>();
            for word in words {
                *word = read(FIFO0).to_le_bytes();
            }
            if !tail.is_empty() {
                tail.copy_from_slice(&read(FIFO0).to_le_bytes()[..tail.len()]);
            }
            if self.configured && (self.alternate.bulk_armed || self.alternate.stream) {
                out(&bytes[..count]);
            }
        } else {
            for _ in 0..count.div_ceil(4) {
                read(FIFO0);
            }
        }
        if packet == RX_OUT_DONE {
            write(if dac { AUDIO_OUT } else { BULK_OUT } + 8, TRANSFER_DONE);
            // DWC2 emits one completion status for the arm, after the last
            // packet or an early short packet.
            if file && core::mem::take(&mut self.alternate.bulk_armed) {
                self.alternate.bulk_done = true;
            }
        }
        true
    }

    fn reset_bulk(&mut self) {
        self.stop_out(BULK_OUT);
        self.set_bulk_halt(true, false);
        self.set_bulk_halt(false, false);
        self.alternate.bulk_done = false;
        self.alternate.epoch = self.alternate.epoch.wrapping_add(1);
    }

    pub(super) fn bulk_mps(&self) -> usize {
        if self.high_speed {
            descriptors::HIGH_SPEED_BULK_MPS
        } else {
            descriptors::FULL_SPEED_BULK_MPS
        }
    }

    pub(super) fn bulk_ctl(&self) -> u32 {
        ACTIVE | (2 << 18) | self.bulk_mps() as u32
    }

    fn bulk_in_ctl(&self) -> u32 {
        self.bulk_ctl() | if self.dedicated_fifos { 1 << 22 } else { 0 }
    }

    fn set_bulk_halt(&mut self, input: bool, halt: bool) {
        let ep = if input { DIEPCTL1 } else { BULK_OUT };
        let base = if input {
            self.bulk_in_ctl()
        } else {
            self.bulk_ctl()
        };
        if input {
            self.alternate.halt_in = halt;
            if stop_in(ep) {
                let fifo = u32::from(self.dedicated_fifos);
                write(GRSTCTL, FLUSH_TX | (fifo << 6));
                wait(GRSTCTL, FLUSH_TX, 0, 128);
            }
            write(DIEPINT1, u32::MAX);
        } else {
            self.alternate.halt_out = halt;
            self.alternate.bulk_armed = false;
        }
        write(ep, base | SET_NAK | if halt { STALL } else { DATA0 });
    }

    pub(super) fn arm_bulk_out(&mut self, bytes: usize) {
        debug_assert!(bytes == self.bulk_mps() || bytes == descriptors::HIGH_SPEED_BULK_MPS);
        if !self.alternate.stopping_out
            && !self.alternate.halt_out
            && !self.alternate.bulk_armed
            && read(BULK_OUT) & EP_ENABLE == 0
        {
            write(
                BULK_OUT + 0x10,
                descriptors::bulk_transfer_size(bytes, self.bulk_mps()),
            );
            write(BULK_OUT, self.bulk_ctl() | EP_ENABLE | CLEAR_NAK);
            // EPENA may clear before the RX FIFO completion is serviced.
            self.alternate.bulk_armed = true;
        }
    }

    fn bulk_in(&mut self, data: &[u8]) -> bool {
        let limit = if self.sector_fifo || self.high_speed {
            descriptors::HIGH_SPEED_BULK_MPS
        } else {
            self.bulk_mps()
        };
        if data.len() > limit || self.alternate.halt_in || read(DIEPCTL1) & EP_ENABLE != 0 {
            return false;
        }
        let available = read(if self.dedicated_fifos {
            DTXFSTS0 + 0x20
        } else {
            GNPTXSTS
        });
        if (available & 0xffff) < data.len().div_ceil(4) as u32
            || (!self.dedicated_fifos && available & 0xff0000 == 0)
        {
            return false;
        }
        write(DIEPINT1, TRANSFER_DONE);
        write(
            DIEPCTL1 + 0x10,
            descriptors::bulk_transfer_size(data.len(), self.bulk_mps()),
        );
        write(DIEPCTL1, self.bulk_in_ctl() | EP_ENABLE | CLEAR_NAK);
        let fifo = FIFO0 + 0x1000;
        let (words, tail) = data.as_chunks::<4>();
        for word in words {
            write(fifo, u32::from_le_bytes(*word));
        }
        if !tail.is_empty() {
            let mut word = [0; 4];
            word[..tail.len()].copy_from_slice(tail);
            write(fifo, u32::from_le_bytes(word));
        }
        true
    }
}
