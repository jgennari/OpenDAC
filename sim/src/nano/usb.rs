//! In-process DWC2 control transactions and full-speed isochronous OUT replay.
//!
//! The controller follows the general slave-mode EP0 semantics used by the
//! linked player and the in-process USB control protocol tests.
//! It models the RX status FIFO, SETUP/OUT/IN stages, dedicated or shared TX
//! FIFO availability, completion interrupts and the host-side setup/OUT/IN
//! handshake. The `Nano` methods below advance guest time between observables
//! so tests and headless callers can enumerate and exchange USB control reports.

use std::collections::{BTreeMap, VecDeque};

use opendac::device_protocol::{self, Command, Reply, Report, diagnostic::Diagnostics};

const USB_BASE: u32 = 0x6008_0000;
const PAGE: u32 = 0x1000;

const GOTGCTL: u32 = 0x000;
const GRSTCTL: u32 = 0x010;
const GINTSTS: u32 = 0x014;
const GRXSTSR: u32 = 0x01c;
const GRXSTSP: u32 = 0x020;
const GNPTXFSIZ: u32 = 0x028;
const DIEPTXF1: u32 = 0x104;
const GNPTXSTS: u32 = 0x02c;
const GSNPSID: u32 = 0x040;
const GHWCFG2: u32 = 0x048;
const GHWCFG3: u32 = 0x04c;
const GHWCFG4: u32 = 0x050;
const DCFG: u32 = 0x800;
const DCTL: u32 = 0x804;
const DSTS: u32 = 0x808;
const DIEPMSK: u32 = 0x810;
const DOEPMSK: u32 = 0x814;
const DAINT: u32 = 0x818;
const DAINTMSK: u32 = 0x81c;
const DIEPCTL0: u32 = 0x900;
const DIEPINT0: u32 = 0x908;
const DIEPTSIZ0: u32 = 0x910;
const DTXFSTS0: u32 = 0x918;
const DIEPCTL1: u32 = 0x920;
const DIEPINT1: u32 = 0x928;
const FILE_OUT: u32 = 0xb20;
const DTXFSTS1: u32 = 0x938;
const DOEPCTL0: u32 = 0xb00;
const DOEPINT0: u32 = 0xb08;
const DOEPTSIZ0: u32 = 0xb10;
const AUDIO_OUT: u32 = DOEPCTL0 + 0x40;
const AUDIO_INT: u32 = AUDIO_OUT + 8;
const AUDIO_SIZE: u32 = AUDIO_OUT + 0x10;
const FIFO0: u32 = 0x1000;
const FIFO1: u32 = 0x2000;

const IN_IRQ: u32 = 1 << 18;
const OUT_IRQ: u32 = 1 << 19;
const BUS_RESET: u32 = 1 << 12;
const ENUM_DONE: u32 = 1 << 13;
const GLOBAL_OUT_NAK: u32 = 1 << 7;
const SET_GLOBAL_OUT_NAK: u32 = 1 << 9;
const CLEAR_GLOBAL_OUT_NAK: u32 = 1 << 10;
const RXFLVL: u32 = 1 << 4;

const EPENA: u32 = 1 << 31;
const EPDIS: u32 = 1 << 30;
const ODD_FRAME: u32 = 1 << 29;
const SNAK: u32 = 1 << 27;
const CNAK: u32 = 1 << 26;
const STALL: u32 = 1 << 21;
const ACTIVE: u32 = 1 << 15;

const XFRC: u32 = 1;
const STUP: u32 = 1 << 3;

const RX_OUT_DATA: u32 = 2;
const RX_OUT_DONE: u32 = 3;
const RX_SETUP_DONE: u32 = 4;
const RX_SETUP: u32 = 6;

pub(super) const SOFT_DISCONNECT: u32 = 1 << 1;

/// A DWC2 device controller with polled slave-mode FIFOs.
pub(super) struct Controller {
    #[cfg(test)]
    utmi: bool,
    #[cfg(test)]
    high_speed: bool,
    dedicated_fifos: bool,
    registers: BTreeMap<u32, u32>,
    interrupts: u32,
    rx: VecDeque<(u32, u32, Vec<u8>)>,
    rx_words: VecDeque<u32>,
    tx_bytes: Vec<u8>,
    // Additional endpoint TX data is accepted for the alternate USB modes.
    ep1_tx: Vec<u8>,
    trace: VecDeque<(u32, u32)>,
}

impl Default for Controller {
    fn default() -> Self {
        Self::new(true)
    }
}

impl Controller {
    pub(super) fn new(dedicated_fifos: bool) -> Self {
        let mut registers = BTreeMap::new();
        registers.insert(DCTL, SOFT_DISCONNECT);
        Self {
            #[cfg(test)]
            utmi: false,
            #[cfg(test)]
            high_speed: false,
            dedicated_fifos,
            registers,
            interrupts: 0,
            rx: VecDeque::new(),
            rx_words: VecDeque::new(),
            tx_bytes: Vec::new(),
            ep1_tx: Vec::new(),
            trace: VecDeque::with_capacity(64),
        }
    }

    pub(super) fn read(&mut self, offset: u32) -> u32 {
        match offset {
            GINTSTS => {
                let active = self.daint() & self.reg(DAINTMSK);
                let mut summary = if self.rx.is_empty() { 0 } else { RXFLVL };
                if active & 1 != 0 && self.reg(DIEPINT0) & self.reg(DIEPMSK) != 0 {
                    summary |= IN_IRQ;
                }
                if active & (1 << 16) != 0 && self.reg(DOEPINT0) & self.reg(DOEPMSK) != 0 {
                    summary |= OUT_IRQ;
                }
                self.interrupts | summary
            }
            DAINT => self.daint(),
            GRXSTSR | GRXSTSP => {
                let Some((ep, status, payload)) = self.rx.front().cloned() else {
                    return 0;
                };
                if offset == GRXSTSP {
                    self.rx.pop_front();
                    for chunk in payload.chunks(4) {
                        let mut word = [0; 4];
                        word[..chunk.len()].copy_from_slice(chunk);
                        self.rx_words.push_back(u32::from_le_bytes(word));
                    }
                    if status == RX_SETUP_DONE {
                        self.set_bits(DOEPINT0, STUP);
                    } else if status == RX_OUT_DONE {
                        self.set_bits(DOEPINT0 + ep * 0x20, XFRC);
                    }
                }
                status << 17 | (payload.len() as u32) << 4 | ep
            }
            FIFO0 => self.rx_words.pop_front().unwrap_or(0),
            GRSTCTL => 1 << 31, // AHB idle; reset and flush self-clear.
            GOTGCTL => 1 << 19, // B-session valid.
            #[cfg(test)]
            DSTS if self.high_speed && self.reg(DCFG) & 3 == 0 => self.reg(DSTS),
            DSTS => self.reg(DSTS) | 3 << 1, // Full speed on a 48 MHz PHY.
            #[cfg(test)]
            GHWCFG2 if self.utmi && !self.dedicated_fifos => 0x0820_cc42,
            #[cfg(test)]
            GHWCFG2 if self.utmi => (1 << 19) | (1 << 6),
            GHWCFG2 => 1 << 19, // Dynamic FIFO sizing.
            GHWCFG3 => 308 << 16,
            GHWCFG4 => u32::from(self.dedicated_fifos) << 25,
            GSNPSID => 0x4f54_280a,
            DTXFSTS1 => (self.reg(DIEPTXF1) >> 16).saturating_sub(self.ep1_tx.len() as u32 / 4),
            GNPTXSTS if !self.dedicated_fifos && self.reg(GNPTXFSIZ) != 0 => {
                let used = (self.tx_bytes.len() + self.ep1_tx.len()) as u32 / 4;
                (1 << 16) | (self.reg(GNPTXFSIZ) >> 16).saturating_sub(used)
            }
            DTXFSTS0 | GNPTXSTS => {
                let words = 64u32.saturating_sub((self.tx_bytes.len() / 4) as u32);
                words | if offset == GNPTXSTS { 1 << 16 } else { 0 }
            }
            _ => self.reg(offset),
        }
    }

    pub(super) fn write(&mut self, offset: u32, value: u32) {
        self.trace.push_back((offset, value));
        if self.trace.len() > 64 {
            self.trace.pop_front();
        }
        match offset {
            GINTSTS => self.interrupts &= !value,
            DIEPINT0 | DOEPINT0 | DIEPINT1 | AUDIO_INT => {
                let old = self.reg(offset);
                self.registers.insert(offset, old & !value);
            }
            DCTL => {
                if value & SET_GLOBAL_OUT_NAK != 0 {
                    self.interrupts |= GLOBAL_OUT_NAK;
                }
                if value & CLEAR_GLOBAL_OUT_NAK != 0 {
                    self.interrupts &= !GLOBAL_OUT_NAK;
                }
                self.registers
                    .insert(offset, value & !(SET_GLOBAL_OUT_NAK | CLEAR_GLOBAL_OUT_NAK));
            }
            GRSTCTL => {
                if value & (1 << 4) != 0 {
                    self.rx.clear();
                    self.rx_words.clear();
                }
                if value & (1 << 5) != 0 {
                    self.tx_bytes.clear();
                    self.ep1_tx.clear();
                }
            }
            FIFO0 => {
                self.tx_bytes.extend_from_slice(&value.to_le_bytes());
            }
            FIFO1 => self.ep1_tx.extend_from_slice(&value.to_le_bytes()),
            DIEPCTL0 | DOEPCTL0 | FILE_OUT | AUDIO_OUT => {
                let mut value = value;
                if value & EPDIS != 0 {
                    value &= !EPENA;
                }
                self.registers
                    .insert(offset, value & !(EPDIS | SNAK | CNAK));
            }
            DIEPCTL1 => {
                let mut value = value;
                if value & EPDIS != 0 {
                    value &= !EPENA;
                }
                self.registers
                    .insert(offset, value & !(EPDIS | SNAK | CNAK));
            }
            _ => {
                self.registers.insert(offset, value);
            }
        }
    }

    /// The generic DWC2 register range owned by the controller.
    pub(super) fn handles(address: u32) -> bool {
        (USB_BASE..USB_BASE + 4 * PAGE).contains(&address)
    }

    pub(super) fn soft_disconnected(&self) -> bool {
        self.reg(DCTL) & SOFT_DISCONNECT != 0
    }

    pub(super) fn signal_bus_reset(&mut self) {
        self.registers.remove(&FILE_OUT);
        self.registers.remove(&AUDIO_OUT);
        self.registers.remove(&DSTS);
        self.interrupts |= BUS_RESET;
    }

    pub(super) fn signal_enum_done(&mut self) {
        self.interrupts |= ENUM_DONE;
    }

    pub(super) fn has_interrupt(&self, bit: u32) -> bool {
        self.interrupts & bit != 0
    }

    fn reg(&self, offset: u32) -> u32 {
        self.registers.get(&offset).copied().unwrap_or(0)
    }

    fn set_bits(&mut self, offset: u32, bits: u32) {
        let value = self.reg(offset) | bits;
        self.registers.insert(offset, value);
    }

    fn daint(&self) -> u32 {
        u32::from(self.reg(DIEPINT0) != 0) | (u32::from(self.reg(DOEPINT0) != 0) << 16)
    }

    pub(super) fn setup_ready(&self) -> bool {
        self.reg(DOEPCTL0) & EPENA != 0
            && self.reg(DOEPTSIZ0) & 0x7f >= 8
            && self.rx.is_empty()
            && self.rx_words.is_empty()
            && self.reg(DOEPINT0) & XFRC == 0
    }

    pub(super) fn setup(&mut self, packet: &[u8]) -> Result<(), String> {
        if !self.rx.is_empty() || !self.rx_words.is_empty() {
            return Err("new SETUP with pending RX data".into());
        }
        if !self.setup_ready() {
            return Err("EP0 not armed for SETUP".into());
        }
        self.queue_setup(packet);
        Ok(())
    }

    fn queue_setup(&mut self, packet: &[u8]) {
        // Slave-mode SETUP reception ignores the OUT enable and NAK state.
        let out = self.reg(DOEPCTL0) & !(EPENA | STALL);
        self.registers.insert(DOEPCTL0, out);
        let input = self.reg(DIEPCTL0) & !STALL;
        self.registers.insert(DIEPCTL0, input);
        self.rx.push_back((0, RX_SETUP, packet.to_vec()));
        self.rx.push_back((0, RX_SETUP_DONE, Vec::new()));
    }

    pub(super) fn out(&mut self, payload: &[u8]) -> Result<(), String> {
        let allocated = self.reg(DOEPTSIZ0) & 0x7f;
        if self.reg(DOEPCTL0) & EPENA == 0 || allocated < payload.len() as u32 {
            return Err(format!("EP0 OUT not armed for {} bytes", payload.len()));
        }
        let ctl = self.reg(DOEPCTL0) & !EPENA;
        self.registers.insert(DOEPCTL0, ctl);
        self.rx.push_back((0, RX_OUT_DATA, payload.to_vec()));
        self.rx.push_back((0, RX_OUT_DONE, Vec::new()));
        Ok(())
    }

    fn iso_out(&mut self, payload: &[u8]) -> bool {
        let frame = ((self.reg(DSTS) >> 8) + 1) & 0x3fff;
        self.registers.insert(DSTS, frame << 8);
        let ctl = self.reg(AUDIO_OUT);
        let allocated = self.reg(AUDIO_SIZE) & 0x7ffff;
        if ctl & EPENA == 0
            || (ctl & ODD_FRAME != 0) != (frame & 1 != 0)
            || self.has_interrupt(GLOBAL_OUT_NAK)
            || allocated < payload.len() as u32
        {
            return false;
        }
        self.registers.insert(AUDIO_OUT, ctl & !EPENA);
        self.rx.push_back((2, RX_OUT_DATA, payload.to_vec()));
        self.rx.push_back((2, RX_OUT_DONE, Vec::new()));
        true
    }

    pub(super) fn in_ready(&self) -> bool {
        let length = self.reg(DIEPTSIZ0) & 0x7f;
        self.reg(DIEPCTL0) & EPENA != 0 && self.tx_bytes.len() >= (length.div_ceil(4) * 4) as usize
    }

    pub(super) fn take_in(&mut self) -> Result<Vec<u8>, String> {
        let length = (self.reg(DIEPTSIZ0) & 0x7f) as usize;
        let expected = length.div_ceil(4) * 4;
        if !self.in_ready() || self.tx_bytes.len() != expected {
            return Err(format!(
                "incorrect EP0 IN FIFO fill: {} bytes for {length} length",
                self.tx_bytes.len()
            ));
        }
        let payload = self.tx_bytes[..length].to_vec();
        self.tx_bytes.clear();
        let ctl = self.reg(DIEPCTL0) & !EPENA;
        self.registers.insert(DIEPCTL0, ctl);
        self.set_bits(DIEPINT0, XFRC);
        Ok(payload)
    }

    pub(super) fn arm_out_allocated(&self) -> u32 {
        self.reg(DOEPTSIZ0) & 0x7f
    }

    pub(super) fn out_enabled(&self) -> bool {
        self.reg(DOEPCTL0) & EPENA != 0
    }

    pub(super) fn ep0_interrupt(&self, offset: u32) -> u32 {
        self.reg(offset)
    }

    pub(super) fn ep1_control(&self) -> u32 {
        self.reg(DIEPCTL1)
    }

    pub(super) fn stalled(&self) -> bool {
        self.reg(DIEPCTL0) & STALL != 0 && self.reg(DOEPCTL0) & STALL != 0
    }
}

/// Short bounded guest-time slices used while waiting for an EP0 phase.
const USB_STEP: u32 = 1024;
const USB_WAIT_LIMIT: usize = 131_072;

impl super::Nano {
    pub(super) fn usb_read(&mut self, offset: u32) -> u32 {
        self.board.usb().read(offset)
    }

    fn usb_wait(
        &mut self,
        mut condition: impl FnMut(&mut super::bus::Board) -> bool,
        description: &str,
    ) -> Result<(), String> {
        if condition(&mut self.board) {
            return Ok(());
        }
        for _ in 0..USB_WAIT_LIMIT {
            self.run(USB_STEP)?;
            if condition(&mut self.board) {
                return Ok(());
            }
        }
        Err(format!("USB timeout: {description}"))
    }

    /// Perform one host control transfer through emulated EP0 SETUP/OUT/IN.
    ///
    /// `payload` is the host-to-device data stage when present. Returned bytes
    /// are the device-to-host data stage, or empty for an OUT/no-data request.
    pub fn usb_control(
        &mut self,
        kind: u8,
        request: u8,
        value: u16,
        index: u16,
        length: u16,
        payload: Option<&[u8]>,
    ) -> Result<Vec<u8>, String> {
        let label = format!("EP0 {kind:02x}/{request:02x} value {value:04x}");
        if let Some(payload) = payload
            && (payload.len() != length as usize || kind & 0x80 != 0)
        {
            return Err(format!("{label}: invalid host OUT data"));
        }
        let setup = [
            kind,
            request,
            value as u8,
            (value >> 8) as u8,
            index as u8,
            (index >> 8) as u8,
            length as u8,
            (length >> 8) as u8,
        ];
        self.usb_wait(
            |board| board.usb().setup_ready(),
            &format!("{label} setup arm"),
        )?;
        self.board.usb().setup(&setup)?;
        if let Some(payload) = payload {
            let len = payload.len() as u32;
            self.usb_wait(
                |board| {
                    let usb = board.usb();
                    usb.out_enabled() && usb.arm_out_allocated() == len
                },
                &format!("{label} OUT data arm"),
            )?;
            self.board.usb().out(payload)?;
        }
        self.usb_wait(|board| board.usb().in_ready(), &format!("{label} IN"))?;
        let response = self.board.usb().take_in()?;
        if kind & 0x80 != 0 {
            if response.len() > length as usize {
                return Err(format!("{label}: oversized response"));
            }
            if response.len() == device_protocol::REPORT_LEN && response.len() < length as usize {
                self.usb_wait(
                    |board| board.usb().in_ready(),
                    &format!("{label} IN terminator"),
                )?;
                if !self.board.usb().take_in()?.is_empty() {
                    return Err(format!("{label}: missing terminating zero-length packet"));
                }
            }
            self.usb_wait(
                |board| {
                    let usb = board.usb();
                    usb.out_enabled() && usb.arm_out_allocated() == 0
                },
                &format!("{label} OUT status arm"),
            )?;
            self.board.usb().out(&[])?;
            self.usb_wait(
                |board| board.usb().setup_ready(),
                &format!("{label} OUT status"),
            )?;
        } else {
            if !response.is_empty() {
                return Err(format!("{label}: nonempty status IN"));
            }
            self.usb_wait(
                |board| {
                    let usb = board.usb();
                    usb.setup_ready() && usb.ep0_interrupt(DIEPINT0) & XFRC == 0
                },
                &format!("{label} IN status"),
            )?;
        }
        Ok(response)
    }

    fn descriptor(
        &mut self,
        kind: u8,
        index: u8,
        length: u16,
        interface: bool,
        language: u16,
    ) -> Result<Vec<u8>, String> {
        self.usb_control(
            if interface { 0x81 } else { 0x80 },
            6,
            u16::from(kind) << 8 | u16::from(index),
            language,
            length,
            None,
        )
    }

    fn usb_reset(&mut self) -> Result<(), String> {
        // Wait for firmware to clear the initial soft disconnect.
        self.usb_wait(|board| !board.usb().soft_disconnected(), "USB attach")?;
        self.board.usb().signal_bus_reset();
        self.usb_wait(
            |board| !board.usb().has_interrupt(BUS_RESET),
            "USB bus reset",
        )?;
        self.board.usb().signal_enum_done();
        self.usb_wait(
            |board| !board.usb().has_interrupt(ENUM_DONE),
            "USB full-speed enumeration",
        )?;

        Ok(())
    }

    /// Reset and configure the full-speed USB DAC personality for replay.
    pub fn usb_enumerate_dac(&mut self) -> Result<(), String> {
        self.usb_reset()?;
        let device = self.descriptor(1, 0, 18, false, 0)?;
        if device.get(12..14) != Some(&[2, 1]) {
            return Err(format!("expected USB DAC, got {}", hex(&device)));
        }
        self.usb_control(0, 5, 7, 0, 0, None)?;
        self.usb_control(0, 9, 1, 0, 0, None)?;
        Ok(())
    }

    /// Deliver one isochronous frame if the guest armed endpoint 2.
    /// The replay caller advances the guest clock by 1 ms between packets.
    pub fn usb_iso_out(&mut self, pcm: &[u8]) -> bool {
        self.board.usb().iso_out(pcm)
    }

    /// Reset, enumerate and configure the emulated USB control device.
    ///
    /// This follows the transaction and descriptor checks in the USB control EP0
    /// tests, including malformed SET_REPORT stall recovery.
    pub fn device_enumerate(&mut self) -> Result<(), String> {
        self.usb_reset()?;
        let device = self.descriptor(1, 0, 8, false, 0)?;
        if device != [0x12, 0x01, 0x00, 0x02, 0x00, 0x00, 0x00, 0x40] {
            return Err(format!("invalid first descriptor {}", hex(&device)));
        }
        self.usb_control(0, 5, 7, 0, 0, None)?;
        if self.usb_read(DCFG) >> 4 & 0x7f != 7 {
            return Err("device address was not applied".into());
        }
        let device = self.descriptor(1, 0, 18, false, 0)?;
        if device.len() != 18
            || device[8..12] != [0x09, 0x12, 0x01, 0x00]
            || device[14] == 0
            || device[15] == 0
            || device[17] != 1
        {
            return Err(format!("invalid device identity {}", hex(&device)));
        }
        let language = self.descriptor(3, 0, 255, false, 0)?;
        if language != [0x04, 0x03, 0x09, 0x04] {
            return Err(format!("invalid language descriptor {}", hex(&language)));
        }
        for (string_index, expected) in [(device[14], "OpenDAC"), (device[15], "OpenDAC Live")] {
            let string = self.descriptor(3, string_index, 255, false, 0x0409)?;
            let mut wanted = vec![(2 + 2 * expected.len()) as u8, 3];
            for unit in expected.encode_utf16() {
                wanted.extend_from_slice(&unit.to_le_bytes());
            }
            if string != wanted {
                return Err(format!("invalid {expected} USB string"));
            }
        }
        let header = self.descriptor(2, 0, 9, false, 0)?;
        if header.len() != 9 || header[0..2] != [0x09, 0x02] || header[4..6] != [0x01, 0x01] {
            return Err(format!("invalid configuration header {}", hex(&header)));
        }
        let total = usize::from(u16::from_le_bytes([header[2], header[3]]));
        let config = self.descriptor(2, 0, total as u16, false, 0)?;
        if config.len() != 34 || !config.starts_with(&header) {
            return Err("expected one HID interface and endpoint".into());
        }
        if config[9..18] != [0x09, 0x04, 0x00, 0x00, 0x01, 0x03, 0x00, 0x00, 0x00] {
            return Err("invalid HID interface".into());
        }
        let hid = &config[18..27];
        if hid[0..2] != [0x09, 0x21] || hid[5..7] != [0x01, 0x22] {
            return Err("invalid HID descriptor".into());
        }
        if self.descriptor(0x21, 0, hid.len() as u16, true, 0)? != hid {
            return Err("mismatched standalone HID descriptor".into());
        }
        let endpoint = &config[27..];
        let packet = usize::from(u16::from_le_bytes([endpoint[4], endpoint[5]]));
        if endpoint[0..4] != [0x07, 0x05, 0x81, 0x03]
            || !(1..=64).contains(&packet)
            || endpoint[6] == 0
        {
            return Err("invalid interrupt IN endpoint 1".into());
        }
        let report_len = usize::from(u16::from_le_bytes([hid[7], hid[8]]));
        let report = self.descriptor(0x22, 0, report_len as u16, true, 0)?;
        check_hid_report(&report)?;
        self.usb_control(0, 9, 1, 0, 0, None)?;
        if self.usb_control(0x80, 8, 0, 0, 1, None)? != [1] {
            return Err("device did not configure".into());
        }
        if self.board.usb().ep1_control() & (EPENA | ACTIVE) != ACTIVE {
            return Err("interrupt endpoint 1 not configured and idle".into());
        }
        for (value, length) in [(0x0301, 64u16), (0x0300, 65u16)] {
            if !self.board.usb().setup_ready() {
                self.usb_wait(
                    |board| board.usb().setup_ready(),
                    "SET_REPORT rejection arm",
                )?;
            }
            let setup = [
                0x21,
                9,
                value as u8,
                (value >> 8) as u8,
                0,
                0,
                length as u8,
                (length >> 8) as u8,
            ];
            self.board.usb().setup(&setup)?;
            self.usb_wait(
                |board| board.usb().stalled(),
                &format!("reject SET_REPORT {value:04x}/{length}"),
            )?;
        }
        let recovery = self.usb_control(0xa1, 1, 0x0300, 0, 65, None)?;
        if recovery != vec![0; device_protocol::REPORT_LEN] {
            return Err("GET_REPORT did not recover after malformed request".into());
        }
        Ok(())
    }

    /// Send one 64-byte USB control feature report with SET_REPORT.
    pub fn device_send(&mut self, report: &Report) -> Result<(), String> {
        self.usb_control(
            0x21,
            9,
            0x0300,
            0,
            device_protocol::REPORT_LEN as u16,
            Some(report),
        )?;
        Ok(())
    }

    /// Read one 64-byte USB control feature report with GET_REPORT.
    pub fn device_receive(&mut self) -> Result<Report, String> {
        let bytes =
            self.usb_control(0xa1, 1, 0x0300, 0, device_protocol::REPORT_LEN as u16, None)?;
        bytes
            .try_into()
            .map_err(|_| "GET_REPORT returned an unexpected length".to_string())
    }

    /// Exchange one raw 64-byte USB control report through SET_REPORT/GET_REPORT.
    pub fn device_exchange(&mut self, request: &Report) -> Result<Report, String> {
        self.device_send(request)?;
        self.device_receive()
    }

    /// Send a typed USB control command and decode its reply.
    pub fn device_command(&mut self, seq: u16, command: Command) -> Result<Reply, String> {
        let response = self.device_exchange(&device_protocol::request(seq, command))?;
        device_protocol::reply(&response, seq)
            .ok_or_else(|| "invalid USB control reply".to_string())
    }

    /// Read USB control status diagnostics with the version-1 diagnostic request.
    pub fn device_diagnostics(&mut self, seq: u16) -> Result<Diagnostics, String> {
        let response = self.device_exchange(&device_protocol::diagnostic::request(seq))?;
        device_protocol::diagnostic::decode(&response, seq)
            .ok_or_else(|| "invalid USB control diagnostics reply".to_string())
    }

    /// Query or change NTC1 output mode. `None` queries without changing mode.
    /// Returns `(mode, status)` where status 1 means busy/rejected.
    pub fn device_ntc1(&mut self, seq: u16, request: Option<u8>) -> Result<(u8, u8), String> {
        let response = self.device_exchange(&ntc1_request(seq, request))?;
        parse_ntc1(&response, seq)
    }

    /// Read the fourteen NTV1 status words.
    pub fn device_ntv1(&mut self, seq: u16) -> Result<[u32; 14], String> {
        let mut report = [0; device_protocol::REPORT_LEN];
        report[0] = 1;
        report[1] = 0x14;
        report[2..4].copy_from_slice(&seq.to_le_bytes());
        let response = self.device_exchange(&report)?;
        if response[0] != 1
            || response[1] != 0x94
            || response[2..4] != seq.to_le_bytes()
            || response[4..8] != *b"NTV1"
        {
            return Err(format!("invalid NTV1 reply {}", hex(&response)));
        }
        let mut words = [0u32; 14];
        for (word, chunk) in words.iter_mut().zip(response[8..].chunks_exact(4)) {
            *word = u32::from_le_bytes(chunk.try_into().unwrap());
        }
        Ok(words)
    }
}

fn ntc1_request(seq: u16, request: Option<u8>) -> Report {
    let mut report = [0; device_protocol::REPORT_LEN];
    report[0] = 1;
    report[1] = 0x15;
    report[2..4].copy_from_slice(&seq.to_le_bytes());
    report[4] = request.unwrap_or(0xff);
    report
}

fn parse_ntc1(response: &Report, seq: u16) -> Result<(u8, u8), String> {
    if response[0] != 1
        || response[1] != 0x95
        || response[2..4] != seq.to_le_bytes()
        || response[4..8] != *b"NTC1"
        || response[10..].iter().any(|&byte| byte != 0)
    {
        return Err(format!("invalid NTC1 reply {}", hex(response)));
    }
    Ok((response[8], response[9]))
}

fn check_hid_report(report: &[u8]) -> Result<(), String> {
    let mut usage_page = None;
    let mut usage = None;
    let mut report_size = None;
    let mut report_count = None;
    let mut collections = 0;
    let mut features = 0;
    let mut cursor = 0;
    while cursor < report.len() {
        let prefix = report[cursor];
        let size = match prefix & 3 {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 4,
        };
        if prefix == 0xfe || cursor + 1 + size > report.len() {
            return Err("malformed HID item".into());
        }
        let mut value = [0u8; 4];
        value[..size].copy_from_slice(&report[cursor + 1..cursor + 1 + size]);
        let value = u32::from_le_bytes(value);
        cursor += 1 + size;
        match prefix & 0xfc {
            0x04 => usage_page = Some(value),
            0x08 => usage = Some(value),
            0x74 => report_size = Some(value),
            0x94 => report_count = Some(value),
            0xa0 => {
                if (usage_page, usage, value, collections)
                    != (
                        Some(device_protocol::USB_USAGE_PAGE.into()),
                        Some(device_protocol::USB_USAGE.into()),
                        1,
                        0,
                    )
                {
                    return Err("invalid vendor HID application collection".into());
                }
                collections += 1;
            }
            0xb0 => {
                if collections != 1
                    || cursor >= report.len()
                    || report_size != Some(8)
                    || report_count != Some(device_protocol::REPORT_LEN as u32)
                    || value & 0x07 != 0x02
                {
                    return Err("expected a 64-byte data/variable/absolute feature".into());
                }
                features += 1;
            }
            0x80 | 0x90 | 0x84 | 0xa4 | 0xb4 => {
                return Err("unexpected HID Input, Output, Report ID or global stack item".into());
            }
            _ => {}
        }
    }
    if collections != 1 || features != 1 || report.last() != Some(&0xc0) {
        return Err("expected one unnumbered feature".into());
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        use std::fmt::Write;
        let _ = write!(text, "{byte:02x}");
    }
    text
}

#[cfg(test)]
impl super::Nano {
    pub(super) fn file_utmi(&mut self) {
        let usb = self.board.usb();
        if !usb.dedicated_fifos {
            // Model fixed shared FIFOs with no dynamic sizing capability.
            usb.registers.insert(0x024, 147);
            usb.registers.insert(GNPTXFSIZ, (128 << 16) | 147);
            usb.registers.insert(DIEPTXF1, (16 << 16) | 275);
        }
        usb.utmi = true;
        self.board.usb().high_speed = true;
    }

    fn file_cbw(&mut self, mps: u32, lun: u8, op: u8) {
        self.usb_wait(|b| b.usb().reg(FILE_OUT) & EPENA != 0, "File CBW")
            .unwrap();
        let usb = self.board.usb();
        assert_eq!(usb.reg(FILE_OUT + 16), (1 << 19) | mps);
        let mut cmd = vec![0; 31];
        cmd[..8].copy_from_slice(b"USBCtest");
        cmd[13] = lun;
        cmd[14] = 10;
        cmd[15] = op;
        if op == 0x1b {
            cmd[19] = 2;
        } else if op == 3 {
            cmd[8] = 18;
            cmd[12] = 128;
            cmd[14] = 6;
            cmd[19] = 18;
        } else {
            let blocks = if lun == 0 { 33u8 } else { 9 };
            cmd[8..12].copy_from_slice(&(u32::from(blocks) * 512).to_le_bytes());
            if op == 0x28 {
                cmd[12] = 128;
            }
            if lun == 1 {
                cmd[17..21].copy_from_slice(&16384u32.to_be_bytes());
            }
            cmd[23] = blocks;
        }
        usb.registers.insert(FILE_OUT, usb.reg(FILE_OUT) & !EPENA);
        usb.rx.push_back((1, RX_OUT_DATA, cmd));
        usb.rx.push_back((1, RX_OUT_DONE, vec![]));
    }

    fn file_in(&mut self, mps: u32, len: u32) -> Vec<u8> {
        self.usb_wait(
            |b| {
                let usb = b.usb();
                usb.reg(DIEPCTL1) & EPENA != 0 && usb.ep1_tx.len() >= len as usize
            },
            "File IN",
        )
        .unwrap();
        let usb = self.board.usb();
        assert_eq!(usb.reg(DIEPCTL1) & (EPENA | 0x7ff), EPENA | mps);
        assert_eq!(
            usb.reg(DIEPCTL1 + 16),
            len | (len.div_ceil(mps).max(1) << 19)
        );
        usb.registers.insert(DIEPCTL1, usb.reg(DIEPCTL1) & !EPENA);
        usb.set_bits(DIEPINT1, XFRC);
        let mut data = std::mem::take(&mut usb.ep1_tx);
        assert_eq!(data.len(), len.next_multiple_of(4) as usize);
        assert!(data[len as usize..].iter().all(|byte| *byte == 0));
        data.truncate(len as usize);
        data
    }

    fn file_sectors(&mut self, mps: u32, blocks: u32) -> Vec<u8> {
        let len = if self.board.usb().dedicated_fifos {
            512
        } else {
            mps
        };
        (0..blocks * 512 / len)
            .flat_map(|_| self.file_in(mps, len))
            .collect()
    }

    fn file_configure(&mut self, mps: u32) {
        self.usb_reset().unwrap();
        self.usb_control(0, 5, 7, 0, 0, None).unwrap();
        let config = self.descriptor(2, 0, 32, false, 0).unwrap();
        assert_eq!(&config[22..24], &(mps as u16).to_le_bytes());
        self.usb_control(0, 9, 1, 0, 0, None).unwrap();
    }

    fn file_write_internal(&mut self, mps: u32, sectors: &[[u8; 512]; 9]) {
        self.file_cbw(mps, 1, 0x2a);
        for data in sectors {
            self.usb_wait(|b| b.usb().reg(FILE_OUT) & EPENA != 0, "File WRITE")
                .unwrap();
            let usb = self.board.usb();
            assert_eq!(usb.reg(FILE_OUT + 16), 512 | ((512 / mps) << 19));
            usb.registers.insert(FILE_OUT, usb.reg(FILE_OUT) & !EPENA);
            for packet in data.chunks(mps as usize) {
                usb.rx.push_back((1, RX_OUT_DATA, packet.to_vec()));
            }
            usb.rx.push_back((1, RX_OUT_DONE, vec![]));
        }
    }

    pub(super) fn replay_file_internal_write_failure(&mut self) {
        let mps = 512;
        self.file_configure(mps);
        self.file_cbw(mps, 0, 0x28);
        let removable = self.file_sectors(mps, 33);
        assert_eq!(&removable[510..512], &[0x55, 0xaa]);
        assert_eq!(self.file_in(mps, 13), b"USBStest\0\0\0\0\0");

        let sectors = core::array::from_fn(|n| [0x41 + n as u8; 512]);
        self.file_write_internal(mps, &sectors);
        // The first CMD24 completed. The faulting sector and seven trailing
        // sectors remain unconfirmed even though all nine arrived over USB.
        assert_eq!(self.file_in(mps, 13), b"USBStest\0\x10\0\0\x01");
        self.file_cbw(mps, 0, 0x28);
        assert_eq!(self.file_sectors(mps, 33), removable);
        assert_eq!(self.file_in(mps, 13), b"USBStest\0\0\0\0\0");
        self.file_cbw(mps, 1, 0x28);
        self.file_in(mps, 0);
        assert_eq!(self.file_in(mps, 13), b"USBStest\0\x12\0\0\x01");
        self.file_cbw(mps, 1, 3);
        let sense = self.file_in(mps, 18);
        assert_eq!((sense[2], sense[12]), (2, 0x3a));
        assert_eq!(self.file_in(mps, 13), b"USBStest\0\0\0\0\0");
    }

    #[cfg(test)]
    pub(super) fn file_sd_read_fault(&mut self, late_detect: bool) {
        let mps = 512;
        let ok = b"USBStest\0\0\0\0\0";
        self.file_configure(mps);

        self.file_cbw(mps, 0, 0x28);
        self.usb_wait(
            |board| {
                if late_detect {
                    board.sd.fault_during_read()
                } else {
                    board.sd.remove_during_read()
                }
            },
            "SD fault in active data phase",
        )
        .unwrap();
        assert!(self.file_in(mps, 0).is_empty());
        assert_eq!(self.file_in(mps, 13), b"USBStest\0\x42\0\0\x01");
        self.file_cbw(mps, 0, 3);
        let sense = self.file_in(mps, 18);
        assert_eq!(
            (sense[2], sense[12]),
            if late_detect { (3, 0x11) } else { (2, 0x3a) }
        );
        assert_eq!(self.file_in(mps, 13), ok);
    }

    #[cfg(test)]
    pub(super) fn replay_file_sd_loss(&mut self, late_detect: bool) {
        let mps = 512;
        let ok = b"USBStest\0\0\0\0\0";
        self.file_sd_read_fault(late_detect);

        // The internal LUN has been offered but has yet to receive a read.
        self.run(20_000_000).unwrap();
        self.file_cbw(mps, 1, 0x28);
        assert_eq!(self.file_sectors(mps, 9), vec![0x52; 9 * 512]);
        assert_eq!(self.file_in(mps, 13), ok);

        // Abort the first internal eject before the host consumes the CSW.
        self.file_cbw(mps, 1, 0x1b);
        self.usb_wait(|b| b.usb().ep1_tx.len() == 16, "eject CSW queued")
            .unwrap();
        self.usb_control(0x21, 0xff, 0, 0, 0, None).unwrap();
        for ep in [0x81, 1] {
            self.usb_control(0x02, 1, 0, ep, 0, None).unwrap();
        }
        self.run(20_000_000).unwrap();
        self.file_cbw(mps, 1, 0x28);
        assert_eq!(self.file_sectors(mps, 9), vec![0x52; 9 * 512]);
        assert_eq!(self.file_in(mps, 13), ok);

        self.file_cbw(mps, 1, 0x1b);
        assert_eq!(self.file_in(mps, 13), ok);
        if late_detect {
            // A retired card with GPIO still reporting inserted cannot authorize
            // recovery, even after an acknowledged internal eject.
            self.run(20_000_000).unwrap();
        }
        self.file_cbw(mps, 0, 3);
        if late_detect {
            // No subsequent SD command is required to observe the edge.
            self.board.sd.signal_removal();
        }
        // Cross the grace period while a command is still awaiting IN.
        self.run(20_000_000).unwrap();
        assert_eq!(self.file_in(mps, 18).len(), 18);
        assert_eq!(self.file_in(mps, 13), ok);
    }

    pub(super) fn replay_file_transfers(&mut self, probe: u8) {
        let mut reference = None;
        for mps in [512u32, 64] {
            assert_eq!(self.usb_read(DCFG) & 3, 0);
            self.file_configure(mps);
            self.file_cbw(mps, 0, 0x28);
            let data = self.file_sectors(mps, 33);
            assert_eq!(&data[510..512], &[0x55, 0xaa]);
            assert_eq!(self.file_in(mps, 13), b"USBStest\0\0\0\0\0");
            if let Some(first) = reference.take() {
                assert_eq!(data, first);
            }
            reference = Some(data);
            let sectors: [[u8; 512]; 9] = core::array::from_fn(|n| {
                core::array::from_fn(|i| {
                    (i as u8) ^ (if probe == 0 { (mps / 8) as u8 } else { 0 }) ^ n as u8
                })
            });
            if probe == 0 {
                self.file_write_internal(mps, &sectors);
                assert_eq!(self.file_in(mps, 13), b"USBStest\0\0\0\0\0");
            }
            self.file_cbw(mps, 1, 0x28);
            assert_eq!(self.file_sectors(mps, 9), sectors.concat());
            assert_eq!(self.file_in(mps, 13), b"USBStest\0\0\0\0\0");
            if mps == 512 {
                self.file_cbw(mps, 0, 0x28);
                self.file_in(mps, 512);
                // Reset between the sectors, then enumerate at Full-Speed.
                self.board.usb().high_speed = false;
            }
        }
        self.file_cbw(64, 1, 0x1b);
        assert_eq!(self.file_in(64, 13), b"USBStest\0\0\0\0\0");
        self.file_cbw(64, 0, 0x1b);
        assert_eq!(self.file_in(64, 13), b"USBStest\0\0\0\0\0");
        self.run(100_000).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Direct controller state-machine checks mirror the USB control transaction
    // oracle without requiring a guest firmware image.
    #[test]
    fn controller_ep0_setup_in_out_and_status_pipeline() {
        for dedicated in [true, false] {
            let mut usb = Controller::new(dedicated);
            assert_eq!(usb.read(GHWCFG4) & (1 << 25) != 0, dedicated);
            assert_eq!(usb.read(GSNPSID), 0x4f54_280a);
            assert_eq!(usb.read(GHWCFG3) >> 16, 308);
            assert_eq!(usb.read(DSTS), 3 << 1);
            assert_eq!(usb.read(GOTGCTL) & (1 << 19), 1 << 19);
            assert_eq!(usb.read(GRSTCTL) & (1 << 31), 1 << 31);
            assert!(usb.soft_disconnected());
            usb.write(DCTL, 0);
            assert!(!usb.soft_disconnected());

            // Firmware-equivalent EP0 arming and SETUP delivery.
            usb.write(DOEPTSIZ0, (3 << 29) | (1 << 19) | 24);
            usb.write(DOEPCTL0, EPENA | CNAK);
            assert!(usb.setup_ready());
            let setup = [0x80, 6, 0, 1, 0, 0, 8, 0];
            usb.setup(&setup).unwrap();
            assert_eq!(usb.read(GINTSTS) & RXFLVL, RXFLVL);
            assert_eq!(usb.read(GRXSTSP), RX_SETUP << 17 | 8 << 4);
            assert_eq!(usb.read(FIFO0), u32::from_le_bytes([0x80, 6, 0, 1]));
            assert_eq!(usb.read(FIFO0), u32::from_le_bytes([0, 0, 8, 0]));
            assert_eq!(usb.read(GRXSTSP), RX_SETUP_DONE << 17);
            assert_ne!(usb.read(DOEPINT0) & STUP, 0);
            assert_eq!(usb.read(DAINT) & (1 << 16), 1 << 16);
            usb.write(DOEPINT0, u32::MAX);
            assert_eq!(usb.read(DOEPINT0), 0);

            // Device IN response: enable, fill FIFO, read, then status OUT.
            usb.write(DIEPTSIZ0, (1 << 19) | 8);
            usb.write(DIEPCTL0, EPENA | CNAK);
            let tx_available = if dedicated {
                usb.read(DTXFSTS0)
            } else {
                usb.read(GNPTXSTS)
            };
            assert_eq!(tx_available & 0xffff, 64);
            if !dedicated {
                assert_ne!(tx_available & 0x00ff_0000, 0);
            }
            for word in [
                u32::from_le_bytes([0x12, 1, 0, 2]),
                u32::from_le_bytes([0, 0, 0, 64]),
            ] {
                usb.write(FIFO0, word);
            }
            assert_eq!(usb.read(DTXFSTS0) & 0xffff, 62);
            assert!(usb.in_ready());
            assert_eq!(usb.take_in().unwrap(), [0x12, 1, 0, 2, 0, 0, 0, 64]);
            assert_eq!(usb.read(DIEPINT0) & XFRC, XFRC);
            assert_eq!(usb.read(DTXFSTS0) & 0xffff, 64);

            // OUT data stage with completion flags.
            usb.write(DOEPTSIZ0, (3 << 29) | (1 << 19) | 4);
            usb.write(DOEPCTL0, EPENA | CNAK);
            usb.out(&[1, 2, 3, 4]).unwrap();
            assert_eq!(usb.read(GRXSTSP), RX_OUT_DATA << 17 | 4 << 4);
            assert_eq!(usb.read(FIFO0), 0x0403_0201);
            assert_eq!(usb.read(GRXSTSP), RX_OUT_DONE << 17);
            assert_eq!(usb.read(DOEPINT0) & XFRC, XFRC);
            // Endpoint disable clears enable and commands self-clear.
            usb.write(DIEPCTL0, STALL | CNAK);
            assert_eq!(usb.read(DIEPCTL0), STALL);
            usb.write(DIEPCTL0, EPENA | EPDIS | SNAK);
            assert_eq!(usb.read(DIEPCTL0), 0);

            // Flush discards pending RX status and TX bytes.
            usb.write(GRSTCTL, 1 << 4 | 1 << 5);
            assert_eq!(usb.read(GINTSTS) & RXFLVL, 0);
            assert_eq!(usb.read(DTXFSTS0) & 0xffff, 64);
        }
    }

    #[test]
    fn ntc1_reports_encode_query_change_and_busy_status() {
        let request = ntc1_request(0x1234, None);
        assert_eq!(&request[..5], &[1, 0x15, 0x34, 0x12, 0xff]);
        assert!(request[5..].iter().all(|&byte| byte == 0));
        assert_eq!(&ntc1_request(7, Some(2))[4..5], &[2]);
        for (mode, status) in [(1, 0), (2, 0), (0, 0), (2, 1), (1, 1)] {
            let mut reply = [0; device_protocol::REPORT_LEN];
            reply[0] = 1;
            reply[1] = 0x95;
            reply[2..4].copy_from_slice(&0x1234u16.to_le_bytes());
            reply[4..8].copy_from_slice(b"NTC1");
            reply[8] = mode;
            reply[9] = status;
            assert_eq!(parse_ntc1(&reply, 0x1234), Ok((mode, status)));
            assert!(parse_ntc1(&reply, 0x1235).is_err());
            let mut malformed = reply;
            malformed[1] = 0x94;
            assert!(parse_ntc1(&malformed, 0x1234).is_err());
            let mut malformed = reply;
            malformed[10] = 1;
            assert!(parse_ntc1(&malformed, 0x1234).is_err());
        }
    }

    #[test]
    fn interrupts_and_completion_status_are_masked_and_w1c() {
        let mut usb = Controller::new(true);
        usb.write(DIEPMSK, 1);
        usb.write(DOEPMSK, 0);
        usb.write(DAINTMSK, (1 << 16) | 1);
        usb.write(DIEPTSIZ0, 0);
        usb.write(DIEPCTL0, EPENA);
        assert!(usb.take_in().unwrap().is_empty());
        assert_ne!(usb.read(DIEPINT0) & XFRC, 0);
        assert_eq!(usb.read(DAINT) & 1, 1);
        assert_ne!(usb.read(GINTSTS) & IN_IRQ, 0);
        // OUT completion sets DOEPINT0, whose DAINT bit is 16.
        usb.write(DOEPTSIZ0, (3 << 29) | (1 << 19));
        usb.write(DOEPCTL0, EPENA | CNAK);
        usb.out(&[]).unwrap();
        assert_eq!(usb.read(GRXSTSP) >> 17, RX_OUT_DATA);
        assert_eq!(usb.read(GRXSTSP) >> 17, RX_OUT_DONE);
        assert_eq!(usb.read(DOEPINT0) & XFRC, XFRC);
        assert_eq!(usb.read(DAINT) & (1 << 16), 1 << 16);
        // OUT summary needs both the DAINT mask and DOEPMSK.
        assert_eq!(usb.read(GINTSTS) & OUT_IRQ, 0);
        usb.write(DOEPMSK, 1);
        assert_ne!(usb.read(GINTSTS) & OUT_IRQ, 0);
        // Writing GINTSTS only clears latched host interrupt bits.
        usb.signal_bus_reset();
        assert_ne!(usb.read(GINTSTS) & BUS_RESET, 0);
        usb.write(GINTSTS, BUS_RESET);
        assert_eq!(usb.read(GINTSTS) & BUS_RESET, 0);
        // W1C clears the endpoint interrupt and its DAINT/status summary.
        usb.write(DOEPINT0, XFRC);
        assert_eq!(usb.read(DOEPINT0) & XFRC, 0);
        assert_eq!(usb.read(GINTSTS) & OUT_IRQ, 0);
    }
}
