//! DMAC1 channel 5, request 2 (I²S1 TX) with direct and linked-list transfers.

use std::collections::{BTreeMap, VecDeque};

use super::audio::Audio;

const DMAC1: u32 = 0x6000_0000;
const CHANNEL: u32 = 5;
const BIT: u32 = 1 << CHANNEL;
const BANK: u32 = DMAC1 + CHANNEL * 0x58;
const SAR: u32 = BANK;
const DAR: u32 = BANK + 8;
const LLP: u32 = BANK + 0x10;
const CTL: u32 = BANK + 0x18;
const CTL_H: u32 = BANK + 0x1c;
const CFG: u32 = BANK + 0x40;
const CFG_H: u32 = BANK + 0x44;

const CONFIG: u32 = DMAC1 + 0x398;
const ENABLE: u32 = DMAC1 + 0x3a0;
const EVENTS: usize = 5;
const TFR: usize = 0;
const BLOCK: usize = 1;
const ERR: usize = 4;

const SUSPEND: u32 = 1 << 8;
const FIFO_EMPTY: u32 = 1 << 9;
const DONE: u32 = 1 << 12;
const BLOCK_COUNT_MASK: u32 = 0xfff;
const TXDR: u32 = 0x4003_0024;
const BURST: usize = 8;

/// Single-channel DMAC state. The channel FIFO decouples prefetched source
/// beats from the I²S serializer's request watermark.
pub(super) struct Dmac {
    config: u32,
    enabled: u32,
    raw: [u32; EVENTS],
    mask: [u32; EVENTS],
    sar: u32,
    dar: u32,
    llp: u32,
    ctl: u32,
    ctl_h: u32,
    cfg: u32,
    cfg_h: u32,
    other: BTreeMap<u32, u32>,

    active: bool,
    linked: bool,
    descriptor: u32,
    source: u32,
    dest: u32,
    remaining: u32,
    fetched_count: u32,
    source_done: bool,
    src_width: u32,
    dst_width: u32,
    src_inc: bool,
    dst_inc: bool,
    fifo: VecDeque<u32>,
    pub(super) arms: u64,
    pub(super) stuck: bool,
    stuck_pending: bool,
    stuck_start_wire: u64,
    stuck_start_nonzero: u64,
}

impl Default for Dmac {
    fn default() -> Self {
        Self {
            config: 0,
            enabled: 0,
            raw: [0; EVENTS],
            mask: [0; EVENTS],
            sar: 0,
            dar: 0,
            llp: 0,
            ctl: 0,
            ctl_h: 0,
            cfg: 0,
            cfg_h: 0,
            other: BTreeMap::new(),
            active: false,
            linked: false,
            descriptor: 0,
            source: 0,
            dest: 0,
            remaining: 0,
            fetched_count: 0,
            source_done: false,
            src_width: 4,
            dst_width: 4,
            src_inc: true,
            dst_inc: false,
            fifo: VecDeque::with_capacity(BURST),
            arms: 0,
            stuck_pending: false,
            stuck: false,
            stuck_start_wire: 0,
            stuck_start_nonzero: 0,
        }
    }
}

impl Dmac {
    pub(super) fn read(&self, address: u32) -> Option<u32> {
        if !(DMAC1..DMAC1 + 0x1000).contains(&address) {
            return None;
        }
        let offset = address - DMAC1;
        let value = match address {
            CONFIG => self.config,
            ENABLE => self.enabled & 0x3f,
            SAR => self.sar,
            DAR => self.dar,
            LLP => self.llp,
            CTL => self.ctl,
            CTL_H => self.ctl_h,
            CFG => {
                let empty = if self.fifo.is_empty() { FIFO_EMPTY } else { 0 };
                (self.cfg & !FIFO_EMPTY) | empty
            }
            CFG_H => self.cfg_h,
            0x6000_02c0..=0x6000_02ff if (offset - 0x2c0).is_multiple_of(8) => {
                let event = ((offset - 0x2c0) / 8) as usize;
                self.raw.get(event).copied().unwrap_or(0)
            }
            0x6000_0310..0x6000_0338 if (offset - 0x310).is_multiple_of(8) => {
                let event = ((offset - 0x310) / 8) as usize;
                self.mask.get(event).copied().unwrap_or(0)
            }
            0x6000_0360 => self.raw[TFR] & self.mask[TFR],
            _ => self.other.get(&address).copied().unwrap_or(0),
        };
        Some(value)
    }

    pub(super) fn write(&mut self, address: u32, value: u32, ram: &mut [u8]) -> bool {
        if !(DMAC1..DMAC1 + 0x1000).contains(&address) {
            return false;
        }
        let offset = address - DMAC1;
        match address {
            CONFIG => self.config = value,
            ENABLE => {
                let we = (value >> 8) & 0x3f;
                let data = value & 0x3f;
                let old = self.enabled;
                let new = (old & !we) | (data & we);
                let was = old & BIT != 0;
                let now = new & BIT != 0;
                self.enabled = new;
                if now && !was {
                    self.arms += 1;
                    self.begin(ram);
                } else if was && !now {
                    self.stop();
                    if !self.stuck_pending {
                        self.stuck = false;
                    }
                }
            }
            SAR => self.sar = value,
            DAR => self.dar = value,
            LLP => self.llp = value,
            CTL => self.ctl = value,
            CTL_H => self.ctl_h = value,
            CFG => self.cfg = value & !FIFO_EMPTY,
            CFG_H => self.cfg_h = value,
            0x6000_02c0..=0x6000_02ff if (offset - 0x2c0).is_multiple_of(8) => {}
            0x6000_0310..0x6000_0338 if (offset - 0x310).is_multiple_of(8) => {
                let event = ((offset - 0x310) / 8) as usize;
                if event < EVENTS {
                    let we = (value >> 8) & 0x3f;
                    let old = self.mask[event];
                    self.mask[event] = (old & !we) | (value & we);
                }
            }
            0x6000_0338..=0x6000_036f if (offset - 0x338).is_multiple_of(8) => {
                let event = ((offset - 0x338) / 8) as usize;
                if event < EVENTS {
                    self.raw[event] &= !(value & 0x3f);
                }
            }
            _ => {
                self.other.insert(address, value);
            }
        }
        true
    }

    /// Direct playback polls for retirement and must have time to reach
    /// service before the residual serializer FIFO runs dry. Resume the
    /// firmware two FIFO lengths ahead of the last request.
    pub(super) fn needs_service(&self) -> bool {
        !self.active || (!self.linked && self.remaining <= 64)
    }

    pub(super) fn prefetch_pending(&self) -> bool {
        self.stuck_pending || (!self.source_done && self.fifo.len() < BURST)
    }

    pub(super) fn active(&self) -> bool {
        self.active
    }

    pub(super) fn linked(&self) -> bool {
        self.linked
    }

    /// The level-triggered channel event output after masking.
    pub(super) fn level(&self) -> bool {
        (0..EVENTS).any(|event| self.raw[event] & self.mask[event] & BIT != 0)
    }

    fn stop(&mut self) {
        self.active = false;
        self.source_done = false;
        self.fifo.clear();
        self.linked = false;
        self.descriptor = 0;
    }

    fn error(&mut self) {
        self.raw[ERR] |= BIT;
        self.active = false;
        self.source_done = false;
        self.fifo.clear();
        self.enabled &= !BIT;
    }

    fn begin(&mut self, ram: &mut [u8]) {
        self.fifo.clear();
        self.source_done = false;
        self.active = true;
        if self.llp != 0 {
            self.fetch(self.llp, ram);
        } else {
            self.linked = false;
            self.descriptor = 0;
            self.source = self.sar;
            self.dest = self.dar;
            self.fetched_count = self.ctl_h & BLOCK_COUNT_MASK;
            self.remaining = self.fetched_count;
            self.configure_control(self.ctl);
            if self.remaining == 0 {
                self.error();
            }
        }
    }

    fn fetch(&mut self, address: u32, ram: &mut [u8]) {
        if address & 3 != 0 {
            self.error();
            return;
        }
        let mut descriptor = [0u32; 6];
        for (index, word) in descriptor.iter_mut().enumerate() {
            match read_word(ram, address.wrapping_add(index as u32 * 4)) {
                Some(value) => *word = value,
                None => {
                    self.error();
                    return;
                }
            }
        }
        let count = descriptor[4] & BLOCK_COUNT_MASK;
        if count == 0 {
            self.error();
            return;
        }
        self.linked = true;
        self.descriptor = address;
        self.source = descriptor[0];
        self.dest = descriptor[1];
        self.llp = descriptor[2];
        self.ctl = descriptor[3];
        self.ctl_h = count;
        self.sar = self.source;
        self.dar = self.dest;
        self.fetched_count = count;
        self.remaining = count;
        self.source_done = false;
        self.configure_control(self.ctl);
        self.active = true;
    }

    fn configure_control(&mut self, control: u32) {
        self.src_width = width_bytes((control >> 4) & 7);
        self.dst_width = width_bytes((control >> 1) & 7);
        self.src_inc = ((control >> 9) & 3) == 0;
        self.dst_inc = ((control >> 7) & 3) == 0;
    }

    pub(super) fn arm_stuck(&mut self, audio: &Audio) {
        self.stuck_pending = true;
        self.stuck = false;
        self.stuck_start_wire = audio.wire_total();
        self.stuck_start_nonzero = audio.wire_nonzero_total();
    }

    pub(super) fn advance(&mut self, ram: &mut [u8], audio: &mut Audio) {
        if self.stuck {
            return;
        }
        if self.stuck_pending
            && self.active
            && self.enabled & BIT != 0
            && audio.tx_running()
            && audio.output_admitted()
            && audio.wire_nonzero_total() > self.stuck_start_nonzero
            && audio.wire_total().saturating_sub(self.stuck_start_wire) >= 960
        {
            self.stuck_pending = false;
            self.stuck = true;
            self.raw[ERR] |= BIT;
            return;
        }
        if !self.active || self.enabled & BIT == 0 {
            return;
        }

        // Source side prefetch fills the channel FIFO unless suspended.
        if !self.source_fill(ram) {
            return;
        }

        // Destination side services request 2 while the I²S FIFO is at or
        // below its programmed watermark.
        if !self.destination_drain(ram, audio) {
            return;
        }

        if self.source_done && self.fifo.is_empty() {
            self.complete_block(ram);
            if !self.active {
                return;
            }
        }

        // Keep the channel FIFO prefetched for the next request window.
        let _ = self.source_fill(ram);
    }

    fn source_fill(&mut self, ram: &[u8]) -> bool {
        if self.cfg & SUSPEND != 0 || self.source_done || self.fifo.len() >= BURST {
            return true;
        }
        let room = BURST - self.fifo.len();
        let count = room.min(self.remaining as usize);
        for _ in 0..count {
            let Some(word) = read_beat(ram, self.source, self.src_width) else {
                self.error();
                return false;
            };
            self.fifo.push_back(word);
            if self.src_inc {
                self.source = self.source.wrapping_add(self.src_width);
                self.sar = self.source;
            }
            self.remaining -= 1;
        }
        if self.remaining == 0 {
            self.source_done = true;
        }
        true
    }

    fn destination_drain(&mut self, ram: &mut [u8], audio: &mut Audio) -> bool {
        let request = audio.dma_requested();
        let watermark = (audio.dma_control() & 0x1f) as usize;
        if !request
            || self.fifo.is_empty()
            || audio.queue_level() > watermark
            || audio.queue_space() == 0
        {
            return true;
        }
        let count = self.fifo.len().min(BURST).min(audio.queue_space());
        for _ in 0..count {
            let word = self.fifo.pop_front().unwrap();
            if self.dest == TXDR {
                audio.push_fifo(word);
            } else {
                if !write_word(ram, self.dest, word) {
                    self.error();
                    return false;
                }
                if self.dst_inc {
                    self.dest = self.dest.wrapping_add(self.dst_width);
                    self.dar = self.dest;
                }
            }
        }
        true
    }

    fn complete_block(&mut self, ram: &mut [u8]) {
        if self.linked {
            let count = self.fetched_count;
            let descriptor = self.descriptor;
            if !write_word(ram, descriptor.wrapping_add(16), count | DONE) {
                self.error();
                return;
            }
            self.raw[BLOCK] |= BIT;
            if self.llp != 0 {
                let next = self.llp;
                self.fetch(next, ram);
                return;
            }
        }
        self.enabled &= !BIT;
        self.active = false;
        self.source_done = false;
        self.raw[TFR] |= BIT;
    }
}

fn width_bytes(code: u32) -> u32 {
    match code {
        0 => 1,
        1 => 2,
        _ => 4,
    }
}

fn read_word(ram: &[u8], address: u32) -> Option<u32> {
    if address & 3 != 0 {
        return None;
    }
    let offset = address.checked_sub(super::bus::RAM_BASE)? as usize;
    let bytes = ram.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn write_word(ram: &mut [u8], address: u32, value: u32) -> bool {
    if address & 3 != 0 {
        return false;
    }
    let Some(offset) = address.checked_sub(super::bus::RAM_BASE) else {
        return false;
    };
    let offset = offset as usize;
    let Some(dest) = ram.get_mut(offset..offset.saturating_add(4)) else {
        return false;
    };
    dest.copy_from_slice(&value.to_le_bytes());
    true
}

fn read_beat(ram: &[u8], address: u32, width: u32) -> Option<u32> {
    let offset = address.checked_sub(super::bus::RAM_BASE)?;
    let offset = offset as usize;
    let bytes = ram.get(offset..offset.checked_add(width as usize)?)?;
    let mut word = 0u32;
    for (shift, byte) in bytes.iter().enumerate() {
        word |= u32::from(*byte) << (shift * 8);
    }
    Some(word)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAM_SIZE: usize = 0x4000;
    const RAW_BASE: u32 = DMAC1 + 0x2c0;
    const SOURCE: u32 = 0x0300_1000;
    const DESCRIPTORS: u32 = 0x0300_2000;
    const CTL32: u32 = 0x0090_9125;
    const LINK: u32 = 3 << 27;
    const CONFIG: u32 = 0x0000_0840;
    const DEST_CONFIG: u32 = 0x0000_1007;
    const MARK: u32 = 1 << 5;
    const WE: u32 = 1 << 13;
    const REQUEST_16: u32 = 1 << 8 | 16;

    fn write_ram(ram: &mut [u8], address: u32, value: u32) {
        let offset = (address - super::super::bus::RAM_BASE) as usize;
        ram[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn read_ram(ram: &[u8], address: u32) -> u32 {
        let offset = (address - super::super::bus::RAM_BASE) as usize;
        u32::from_le_bytes(ram[offset..offset + 4].try_into().unwrap())
    }

    fn setup(fifo: &mut Dmac, audio: &mut Audio) {
        audio.write(0x4003_0010, REQUEST_16);
        fifo.write(CONFIG, 1, &mut []);
        fifo.write(CFG, CONFIG, &mut []);
        fifo.write(CFG_H, DEST_CONFIG, &mut []);
        fifo.write(DAR, TXDR, &mut []);
    }

    fn arm(fifo: &mut Dmac, ram: &mut [u8], source: u32, control: u32, count: u32, llp: u32) {
        fifo.write(SAR, source, ram);
        fifo.write(DAR, TXDR, ram);
        fifo.write(LLP, llp, ram);
        fifo.write(CTL, control, ram);
        fifo.write(CTL_H, count, ram);
        fifo.write(ENABLE, WE | MARK, ram);
    }

    fn descriptor(ram: &mut [u8], address: u32, source: u32, next: u32, control: u32, count: u32) {
        for (index, value) in [source, TXDR, next, control, count, 0]
            .into_iter()
            .enumerate()
        {
            write_ram(ram, address + index as u32 * 4, value);
        }
    }

    fn drain(fifo: &mut Dmac, audio: &mut Audio, ram: &mut [u8], steps: usize) {
        for _ in 0..steps {
            fifo.advance(ram, audio);
        }
    }

    #[test]
    fn direct_transfer_serves_watermark_and_retires() {
        let mut ram = vec![0u8; RAM_SIZE];
        for index in 0..12u32 {
            write_ram(&mut ram, SOURCE + index * 4, 0x1234_0000 + index);
        }
        let mut audio = Audio::default();
        let mut fifo = Dmac::default();
        setup(&mut fifo, &mut audio);
        arm(&mut fifo, &mut ram, SOURCE, CTL32, 12, 0);

        // Prefill is paced by the 16-word request watermark in 8-word bursts.
        drain(&mut fifo, &mut audio, &mut ram, 1);
        assert_eq!(audio.queue_level(), 8);
        drain(&mut fifo, &mut audio, &mut ram, 1);
        assert_eq!(audio.queue_level(), 12);
        assert_eq!(
            audio.fifo_words(),
            (0..12).map(|i| 0x1234_0000 + i).collect::<Vec<_>>()
        );
        assert_eq!(fifo.read(SAR), Some(SOURCE + 12 * 4));
        assert_eq!(fifo.read(DAR), Some(TXDR));
        assert_eq!(fifo.read(ENABLE), Some(0));
        assert_eq!(fifo.read(RAW_BASE), Some(MARK));
        assert_eq!(fifo.read(RAW_BASE + 8), Some(0));
        assert_eq!(fifo.read(RAW_BASE + 32), Some(0));
        assert_ne!(fifo.read(CFG).unwrap() & FIFO_EMPTY, 0);
        assert!(!fifo.level());
    }

    #[test]
    fn linked_descriptors_walk_write_done_and_clear_w1c() {
        let mut ram = vec![0u8; RAM_SIZE];
        for index in 0..5u32 {
            write_ram(&mut ram, SOURCE + index * 4, 0xabc0_0000 + index);
        }
        let first = DESCRIPTORS;
        let second = DESCRIPTORS + 24;
        descriptor(&mut ram, first, SOURCE, second, CTL32 | LINK, 3);
        descriptor(&mut ram, second, SOURCE + 12, 0, CTL32, 2);

        let mut audio = Audio::default();
        let mut fifo = Dmac::default();
        setup(&mut fifo, &mut audio);
        arm(&mut fifo, &mut ram, SOURCE + 8, CTL32 | LINK, 2, first);

        // The arm fetches the first descriptor synchronously.
        assert_eq!(fifo.read(LLP), Some(second));
        assert_eq!(fifo.read(CTL_H), Some(3));
        assert_eq!(fifo.read(SAR), Some(SOURCE));
        drain(&mut fifo, &mut audio, &mut ram, 8);

        assert_eq!(
            audio.fifo_words(),
            (0..5).map(|i| 0xabc0_0000 + i).collect::<Vec<_>>()
        );
        assert_eq!(read_ram(&ram, first + 16), 3 | DONE);
        assert_eq!(read_ram(&ram, second + 16), 2 | DONE);
        assert_eq!(fifo.read(RAW_BASE + 8), Some(MARK));
        assert_eq!(fifo.read(RAW_BASE), Some(MARK));
        assert_eq!(fifo.read(LLP), Some(0));
        assert_eq!(fifo.read(SAR), Some(SOURCE + 20));
        assert_eq!(fifo.read(CTL), Some(CTL32));
        assert_eq!(fifo.read(ENABLE), Some(0));
        assert_eq!(fifo.read(CFG).unwrap() & FIFO_EMPTY, FIFO_EMPTY);

        fifo.write(0x6000_0338, MARK, &mut ram); // CLEAR_TFR
        assert_eq!(fifo.read(RAW_BASE), Some(0));
        fifo.write(0x6000_0340, MARK, &mut ram); // CLEAR_BLOCK
        assert_eq!(fifo.read(RAW_BASE + 8), Some(0));
    }

    #[test]
    fn masks_use_write_enable_and_clear_is_w1c() {
        let mut ram = vec![0u32; 16]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        let mut audio = Audio::default();
        let mut fifo = Dmac::default();
        setup(&mut fifo, &mut audio);

        fifo.write(0x6000_0310, WE | MARK, &mut ram);
        fifo.write(0x6000_0330, WE | MARK, &mut ram);
        assert_eq!(fifo.read(0x6000_0310), Some(MARK));
        assert_eq!(fifo.read(0x6000_0330), Some(MARK));
        fifo.write(0x6000_0310, WE, &mut ram);
        assert_eq!(fifo.read(0x6000_0310), Some(0));
        assert_eq!(fifo.read(0x6000_0330), Some(MARK));
        // The same write enable isolates other channels.
        fifo.write(0x6000_0310, (1 << 8) | 1, &mut ram);
        assert_eq!(fifo.read(0x6000_0310), Some(1));
        fifo.write(0x6000_0310, 1 << 8, &mut ram);
        assert_eq!(fifo.read(0x6000_0310), Some(0));

        // Invalid descriptors raise RAW_ERR; W1C acknowledges it.
        fifo.write(LLP, 0xdead_0000, &mut ram);
        fifo.write(ENABLE, WE | MARK, &mut ram);
        drain(&mut fifo, &mut audio, &mut ram, 2);
        assert_eq!(fifo.read(RAW_BASE + 32), Some(MARK));
        assert_eq!(fifo.read(ENABLE), Some(0));
        assert!(fifo.level());
        fifo.write(0x6000_0358, MARK, &mut ram);
        assert_eq!(fifo.read(RAW_BASE + 32), Some(0));
        assert!(!fifo.level());
    }

    #[test]
    fn backpressure_width_updates_and_suspend_fifo_empty() {
        let mut ram = vec![0u8; RAM_SIZE];
        // 16-bit source beats expand to zero-extended 32-bit FIFO words.
        for index in 0..20u32 {
            let address = SOURCE + index * 2;
            let offset = (address - super::super::bus::RAM_BASE) as usize;
            ram[offset..offset + 2].copy_from_slice(&(0x4000 + index as u16).to_le_bytes());
        }
        let control = (CTL32 & !(0x7 << 4)) | (1 << 4); // 16-bit source, 32-bit destination
        let mut audio = Audio::default();
        let mut fifo = Dmac::default();
        audio.write(0x4003_0010, 1 << 8 | 4);
        fifo.write(CONFIG, 1, &mut []);
        fifo.write(CFG, CONFIG, &mut []);
        fifo.write(CFG_H, DEST_CONFIG, &mut []);
        arm(&mut fifo, &mut ram, SOURCE, control, 20, 0);

        // Watermark 4: the first burst is sent and the next one waits.
        drain(&mut fifo, &mut audio, &mut ram, 4);
        assert_eq!(audio.queue_level(), 8);
        assert_eq!(fifo.read(SAR), Some(SOURCE + 32));
        assert_eq!(fifo.read(CFG).unwrap() & FIFO_EMPTY, 0);

        // Suspend stops source prefetch but lets already fetched beats drain.
        fifo.write(CFG, CONFIG | SUSPEND, &mut ram);
        audio.set_clock_ratio(1, 1);
        audio.write(0x4003_001c, 1);
        audio.advance(8);
        drain(&mut fifo, &mut audio, &mut ram, 2);
        assert_eq!(fifo.read(CFG).unwrap() & SUSPEND, SUSPEND);
        assert_eq!(fifo.read(CFG).unwrap() & FIFO_EMPTY, FIFO_EMPTY);
        let suspended_sar = fifo.read(SAR).unwrap();
        drain(&mut fifo, &mut audio, &mut ram, 4);
        assert_eq!(fifo.read(SAR), Some(suspended_sar));
        assert_eq!(fifo.read(ENABLE), Some(MARK));
        fifo.write(ENABLE, WE, &mut ram);
        assert_eq!(fifo.read(ENABLE), Some(0));

        let wire = audio.drain_wire();
        assert_eq!(wire[..8], (0..8).map(|i| 0x4000 + i).collect::<Vec<u32>>());
    }
}
