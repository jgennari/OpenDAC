//! Nano GPIO codec control, I²S1 transmit FIFO, wire capture and host audio.

use std::collections::VecDeque;

use super::codec::{Codec, CodecEvent};

const GPIO_DATA: u32 = 0x5003_0000;
const GPIO_DIRECTION: u32 = GPIO_DATA + 4;
const GPIO_INPUT: u32 = GPIO_DATA + 0x50;
pub(super) const DAC_WAKE: u32 = 1 << 2;
const POWER_HOLD: u32 = 1 << 6;
pub(super) const SDA: u32 = 1 << 12;
pub(super) const SCL: u32 = 1 << 13;

const TX_CONTROL: u32 = 0x4003_0000;
const RX_CONTROL: u32 = TX_CONTROL + 4;
const CLOCK: u32 = TX_CONTROL + 8;
pub(super) const FIFO_LEVEL: u32 = TX_CONTROL + 0xc;
const DMA: u32 = TX_CONTROL + 0x10;
const IRQ_CONTROL: u32 = TX_CONTROL + 0x14;
const IRQ_STATUS: u32 = TX_CONTROL + 0x18;
const TRANSFER: u32 = TX_CONTROL + 0x1c;
const CLEAR: u32 = TX_CONTROL + 0x20;
const TX_DATA: u32 = TX_CONTROL + 0x24;
const RX_DATA: u32 = TX_CONTROL + 0x28;

const FIFO_CAPACITY: usize = 32;
const TX_ENABLE: u32 = 1;
const TX_UNDERRUN: u32 = 1 << 1;
const CLEAR_TX_UNDERRUN: u32 = 1 << 2;
const DMA_REQUEST: u32 = 1 << 8;
const SYSTEM_CLOCK_HZ: u64 = 48_000_000;
const MAX_HOST_FRAMES: u64 = 2_000_000;

/// Codec-admitted stereo PCM at one native Nano source rate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostAudio {
    pub rate_hz: u32,
    pub pcm: Vec<i16>,
}

pub struct Audio {
    gpio_data: u32,
    gpio_direction: u32,
    codec: Codec,
    tx_control: u32,
    rx_control: u32,
    clock: u32,
    dma: u32,
    irq_control: u32,
    irq_status: u32,
    transfer: u32,
    fifo: VecDeque<u32>,
    phase: u64,
    clock_num: u64,
    clock_den: u64,
    legacy_elapsed: u64,
    wire: Vec<u32>,
    wire_total: u64,
    wire_nonzero_total: u64,
    host_segments: Vec<HostAudio>,
    host_frames_total: u64,
    host_frames_queued: u64,
    host_stream_ended: bool,
    host_muted: bool,
    rail_high: bool,
    frame_pending: Option<u32>,
    elapsed_cycles: u64,
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            gpio_data: POWER_HOLD,
            gpio_direction: POWER_HOLD,
            codec: Codec::default(),
            tx_control: 0x1f,
            rx_control: 0xf,
            clock: 0x0007_1f1f,
            dma: 0x001f_0000,
            irq_control: 0,
            irq_status: 0,
            transfer: 0,
            fifo: VecDeque::with_capacity(FIFO_CAPACITY),
            phase: 0,
            clock_num: 1,
            clock_den: 500,
            legacy_elapsed: 0,
            wire: Vec::new(),
            wire_total: 0,
            wire_nonzero_total: 0,
            host_segments: Vec::new(),
            host_frames_total: 0,
            host_frames_queued: 0,
            host_stream_ended: false,
            host_muted: false,
            rail_high: true,
            frame_pending: None,
            elapsed_cycles: 0,
        }
    }
}

impl Audio {
    pub(super) fn codec_tx(&mut self, bytes: &[u8]) {
        let was = self.admission_open();
        self.codec.transaction(
            bytes,
            self.elapsed_cycles,
            self.wire_total,
            self.host_frames_total,
        );
        self.sync_admission(was);
    }
    pub(super) fn codec_rx(&mut self) -> u8 {
        let was = self.admission_open();
        let byte = self.codec.read_register();
        self.sync_admission(was);
        byte
    }
    pub(super) fn power_hold_output(&self) -> Option<bool> {
        (self.gpio_direction & POWER_HOLD != 0).then_some(self.gpio_data & POWER_HOLD != 0)
    }

    fn master_pins(&self) -> u32 {
        (self.gpio_data & self.gpio_direction) | ((SDA | SCL) & !self.gpio_direction)
    }

    pub fn read(&mut self, address: u32) -> Option<u32> {
        Some(match address {
            GPIO_DATA => self.gpio_data,
            GPIO_DIRECTION => self.gpio_direction,
            GPIO_INPUT => {
                let peer = if self.codec.sda_low { SDA } else { 0 };
                self.master_pins() & !peer
            }
            TX_CONTROL => self.tx_control,
            RX_CONTROL => self.rx_control,
            CLOCK => self.clock,
            FIFO_LEVEL => self.fifo.len() as u32,
            DMA => self.dma,
            IRQ_CONTROL => self.irq_control,
            IRQ_STATUS => self.irq_status,
            TRANSFER => self.transfer,
            CLEAR | TX_DATA | RX_DATA => 0,
            _ => return None,
        })
    }

    pub fn write(&mut self, address: u32, value: u32) -> bool {
        match address {
            GPIO_DATA | GPIO_DIRECTION => {
                let before = self.master_pins();
                if address == GPIO_DATA {
                    self.gpio_data = value;
                } else {
                    self.gpio_direction = value;
                }
                let after = self.master_pins();
                let was_admitted = self.admission_open();
                if before & DAC_WAKE != 0 && after & DAC_WAKE == 0 {
                    self.codec.reset();
                }
                let probe_only = self.gpio_direction & DAC_WAKE == 0;
                self.codec.edge(
                    before,
                    after,
                    probe_only,
                    self.elapsed_cycles,
                    self.wire_total,
                    self.host_frames_total,
                );
                self.sync_admission(was_admitted);
            }
            TX_CONTROL => self.tx_control = value,
            RX_CONTROL => self.rx_control = value,
            CLOCK => self.clock = value,
            DMA => self.dma = value,
            IRQ_CONTROL => {
                if value & CLEAR_TX_UNDERRUN != 0 {
                    self.irq_status &= !TX_UNDERRUN;
                }
                self.irq_control = value & !CLEAR_TX_UNDERRUN;
            }
            TRANSFER => {
                if (self.transfer ^ value) & TX_ENABLE != 0 {
                    self.phase = 0;
                    self.legacy_elapsed = 0;
                    self.frame_pending = None;
                }
                self.transfer = value & 7;
            }
            CLEAR => {
                if value & TX_ENABLE != 0 {
                    self.fifo.clear();
                    self.frame_pending = None;
                }
            }
            TX_DATA => {
                if self.fifo.len() < FIFO_CAPACITY {
                    self.fifo.push_back(value);
                }
            }
            FIFO_LEVEL | IRQ_STATUS | RX_DATA => {}
            _ => return false,
        }
        true
    }

    fn admission_open(&self) -> bool {
        self.codec.output_admitted() && self.rail_high
    }

    fn sync_admission(&mut self, was_admitted: bool) {
        if was_admitted && !self.admission_open() {
            self.host_stream_ended = true;
        }
    }

    pub(super) fn set_rail(&mut self, rail: bool) {
        let was_admitted = self.admission_open();
        self.rail_high = rail;
        self.sync_admission(was_admitted);
    }

    pub(super) fn clock(&self) -> u32 {
        self.clock
    }

    #[cfg(test)]
    pub(super) fn clock_ratio(&self) -> (u64, u64) {
        (self.clock_num, self.clock_den)
    }

    #[cfg(test)]
    pub(super) fn fifo_words(&self) -> Vec<u32> {
        self.fifo.iter().copied().collect()
    }

    pub(super) fn set_clock_ratio(&mut self, num: u64, den: u64) {
        if num != 0 && den != 0 {
            self.clock_num = num;
            self.clock_den = den;
        }
    }

    pub(super) fn sample_rate_hz(&self) -> u32 {
        let denominator = self.clock_den.saturating_mul(2);
        if denominator == 0 {
            return 48_000;
        }
        ((SYSTEM_CLOCK_HZ.saturating_mul(self.clock_num)) / denominator) as u32
    }

    pub(super) fn dma_control(&self) -> u32 {
        self.dma
    }

    pub(super) fn underrun(&self) -> bool {
        self.irq_status & TX_UNDERRUN != 0
    }

    pub(super) fn dma_requested(&self) -> bool {
        self.dma & DMA_REQUEST != 0
    }

    pub(super) fn queue_level(&self) -> usize {
        self.fifo.len()
    }

    pub(super) fn queue_space(&self) -> usize {
        FIFO_CAPACITY.saturating_sub(self.fifo.len())
    }

    pub(super) fn push_fifo(&mut self, word: u32) -> bool {
        if self.fifo.len() < FIFO_CAPACITY {
            self.fifo.push_back(word);
            true
        } else {
            false
        }
    }

    /// Stop cooperative waits at the next serializer beat so request
    /// backpressure, descriptor updates and IRQ delivery stay ordered.
    pub(super) fn until_slot(&self) -> u32 {
        if self.transfer & TX_ENABLE == 0 || self.clock_num == 0 || self.clock_den == 0 {
            return u32::MAX;
        }
        self.clock_den
            .saturating_sub(self.phase)
            .div_ceil(self.clock_num)
            .clamp(1, u64::from(u32::MAX)) as u32
    }

    /// Advance the serializer by a number of 48 MHz system cycles.
    pub(super) fn advance(&mut self, cycles: u64) {
        self.elapsed_cycles = self.elapsed_cycles.saturating_add(cycles);
        if self.transfer & TX_ENABLE == 0 || self.clock_num == 0 || self.clock_den == 0 {
            return;
        }
        self.phase = self
            .phase
            .saturating_add(cycles.saturating_mul(self.clock_num));
        while self.phase >= self.clock_den {
            self.phase -= self.clock_den;
            self.emit_slot();
        }
    }

    fn emit_slot(&mut self) {
        match self.fifo.pop_front() {
            Some(word) => match self.frame_pending.take() {
                Some(left) => {
                    self.push_wire(left);
                    self.push_wire(word);
                    self.emit_host_frame(left, word);
                }
                None => self.frame_pending = Some(word),
            },
            None => {
                self.irq_status |= TX_UNDERRUN;
                if let Some(left) = self.frame_pending.take() {
                    self.push_wire(left);
                    self.push_wire(0);
                    self.emit_host_frame(left, 0);
                }
            }
        }
    }

    fn push_wire(&mut self, word: u32) {
        self.wire.push(word);
        self.wire_total = self.wire_total.saturating_add(1);
        if word != 0 {
            self.wire_nonzero_total = self.wire_nonzero_total.saturating_add(1);
        }
    }

    fn emit_host_frame(&mut self, left: u32, right: u32) {
        if !self.admission_open() || self.host_muted {
            return;
        }
        let [left_gain, right_gain] = self.codec.host_gain();
        let left = apply_gain(slot_to_pcm16(left), left_gain);
        let right = apply_gain(slot_to_pcm16(right), right_gain);
        let rate_hz = self.sample_rate_hz();
        self.host_frames_total = self.host_frames_total.saturating_add(1);
        if self.host_frames_queued >= MAX_HOST_FRAMES {
            // Bound an unconsumed host queue without an O(n) drain per frame.
            self.host_segments.clear();
            self.host_frames_queued = 0;
        }
        if let Some(last) = self
            .host_segments
            .last_mut()
            .filter(|segment| segment.rate_hz == rate_hz)
        {
            last.pcm.push(left);
            last.pcm.push(right);
        } else {
            self.host_segments.push(HostAudio {
                rate_hz,
                pcm: vec![left, right],
            });
        }
        self.host_frames_queued = self.host_frames_queued.saturating_add(1);
    }

    #[cfg(test)]
    pub fn tick(&mut self, instructions: u32) {
        if self.transfer & TX_ENABLE == 0 {
            return;
        }
        self.legacy_elapsed += u64::from(instructions);
        let frames = self.legacy_elapsed / 500;
        self.legacy_elapsed %= 500;
        let available = self.fifo.len().div_ceil(2) as u64;
        for _ in 0..frames.min(available) {
            for _ in 0..2 {
                match self.fifo.pop_front() {
                    Some(word) => self.wire.push(word),
                    None => self.irq_status |= TX_UNDERRUN,
                }
            }
        }
        if frames > available {
            self.irq_status |= TX_UNDERRUN;
        }
    }

    /// Return interleaved stereo PCM16 captured before codec gain and mute.
    pub(super) fn suppress_done(&mut self) {
        self.codec.suppress_done();
    }

    #[cfg(test)]
    pub(super) fn enable_power_down_done(&mut self) {
        self.codec.enable_power_down_done();
    }

    pub(super) fn suppressed(&self) -> u32 {
        self.codec.suppressed()
    }

    pub(super) fn set_unmute_readback_fault(&mut self, fault: bool) {
        self.codec.set_unmute_readback_fault(fault);
    }

    pub(super) fn codec_events(&self) -> &[CodecEvent] {
        self.codec.events()
    }

    pub(super) fn clear_codec_events(&mut self) {
        self.codec.clear_events();
    }

    pub(super) fn codec_unmuted(&self) -> bool {
        self.codec.output_admitted()
    }

    /// Wire capture converted to PCM16 for compatibility with earlier tests.
    pub fn drain(&mut self) -> Vec<i16> {
        self.wire
            .drain(..)
            // Preserve the signed top bits of the firmware's 32-bit slot.
            .map(|word| (word as i32 >> 16) as i16)
            .collect()
    }

    pub fn drain_wire(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.wire)
    }

    /// Codec-admitted host output, grouped by native source rate.
    pub fn drain_host(&mut self) -> Vec<HostAudio> {
        self.host_frames_queued = 0;
        std::mem::take(&mut self.host_segments)
    }

    pub fn take_host_stream_ended(&mut self) -> bool {
        std::mem::take(&mut self.host_stream_ended)
    }

    pub fn set_host_muted(&mut self, muted: bool) {
        self.host_muted = muted;
        if muted {
            self.host_segments.clear();
            self.host_frames_queued = 0;
            self.host_stream_ended = false;
        }
    }

    pub fn host_muted(&self) -> bool {
        self.host_muted
    }

    pub(super) fn tx_running(&self) -> bool {
        self.transfer & 7 == 1
    }

    pub(super) fn output_admitted(&self) -> bool {
        self.admission_open()
    }

    pub(super) fn wire_total(&self) -> u64 {
        self.wire_total
    }

    pub(super) fn wire_nonzero_total(&self) -> u64 {
        self.wire_nonzero_total
    }
}

fn slot_to_pcm16(word: u32) -> i16 {
    // The native renderer passes left-justified PCM through the 32-bit slots.
    ((word as i32 >> 16).clamp(i32::from(i16::MIN), i32::from(i16::MAX))) as i16
}

fn apply_gain(sample: i16, gain: i32) -> i16 {
    let value = (i32::from(sample) * gain + 0x4000) >> 15;
    value.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive(audio: &mut Audio, low: u32) {
        let direction = audio.read(GPIO_DIRECTION).unwrap();
        assert!(audio.write(GPIO_DIRECTION, (direction & !(SCL | SDA)) | low));
    }

    fn start(audio: &mut Audio) {
        drive(audio, SDA);
        drive(audio, SDA | SCL);
    }

    fn stop(audio: &mut Audio) {
        drive(audio, SDA | SCL);
        drive(audio, SDA);
        drive(audio, 0);
        assert_eq!(audio.read(GPIO_INPUT).unwrap() & (SCL | SDA), SCL | SDA);
    }

    fn clock(audio: &mut Audio, low: u32) -> bool {
        drive(audio, SCL | low);
        drive(audio, low);
        let pins = audio.read(GPIO_INPUT).unwrap();
        assert_ne!(pins & SCL, 0);
        drive(audio, SCL | low);
        pins & SDA != 0
    }

    fn send(audio: &mut Audio, byte: u8) -> bool {
        for bit in (0..8).rev() {
            let high = byte & (1 << bit) != 0;
            assert_eq!(clock(audio, if high { 0 } else { SDA }), high);
        }
        !clock(audio, 0)
    }

    fn select(audio: &mut Audio, address: [u8; 3]) {
        start(audio);
        for byte in [0x66, address[0], address[1], address[2], 1] {
            assert!(send(audio, byte));
        }
    }

    fn read_register(audio: &mut Audio, address: [u8; 3]) -> u8 {
        select(audio, address);
        stop(audio);
        start(audio);
        assert!(send(audio, 0x67));
        let mut value = 0;
        for _ in 0..8 {
            value = (value << 1) | u8::from(clock(audio, 0));
        }
        assert!(clock(audio, 0));
        stop(audio);
        value
    }

    fn write_register(audio: &mut Audio, address: [u8; 3], value: u8) {
        select(audio, address);
        assert!(send(audio, value));
        stop(audio);
    }

    fn wake(audio: &mut Audio) {
        audio.write(GPIO_DATA, POWER_HOLD | DAC_WAKE);
        audio.write(GPIO_DIRECTION, POWER_HOLD | DAC_WAKE);
    }

    fn admit_codec(audio: &mut Audio) {
        wake(audio);
        write_register(audio, [9, 0, 1], 0);
        write_register(audio, [9, 0, 2], 0);
        write_register(audio, [2, 0, 0], 0xa6);
        write_register(audio, [9, 0, 3], 0xec);
        assert_eq!(read_register(audio, [9, 0, 3]), 0xec);
        assert!(audio.codec_unmuted());
    }

    fn play_test_frame(audio: &mut Audio, left: i16, right: i16) {
        let left = (i32::from(left) << 16) as u32;
        let right = (i32::from(right) << 16) as u32;
        audio.write(TRANSFER, 1);
        audio.write(TX_DATA, left);
        audio.write(TX_DATA, right);
        audio.set_clock_ratio(1, 500);
        audio.advance(1000);
    }

    #[test]
    fn host_audio_tags_native_source_rates() {
        for (num, den, rate) in [
            (147u64, 80_000u64, 44_100u32),
            (1, 500, 48_000),
            (147, 40_000, 88_200),
            (1, 250, 96_000),
        ] {
            let mut audio = Audio::default();
            admit_codec(&mut audio);
            audio.set_clock_ratio(num, den);
            audio.write(TRANSFER, 1);
            let left = (0x1234i32 << 16) as u32;
            let right = (-0x2345i32 << 16) as u32;
            audio.write(TX_DATA, left);
            audio.write(TX_DATA, right);
            let cycles = (2 * den).div_ceil(num);
            audio.advance(cycles);
            let host = audio.drain_host();
            assert_eq!(host.len(), 1, "rate {rate}");
            assert_eq!(host[0].rate_hz, rate);
            assert_eq!(host[0].pcm, vec![0x1234, -0x2345]);
        }
    }

    #[test]
    fn dac_probe_and_registers_share_gpio_with_controls() {
        let mut audio = Audio::default();
        let other_output = 1 << 7;
        audio.write(GPIO_DATA, POWER_HOLD | other_output);
        audio.write(GPIO_DIRECTION, POWER_HOLD | other_output);
        start(&mut audio);
        assert!(!send(&mut audio, 0x68));
        stop(&mut audio);
        start(&mut audio);
        assert!(send(&mut audio, 0x66));
        stop(&mut audio);
        audio.write(GPIO_DIRECTION, POWER_HOLD | DAC_WAKE | other_output);
        start(&mut audio);
        assert!(!send(&mut audio, 0x66));
        stop(&mut audio);
        audio.write(GPIO_DATA, POWER_HOLD | DAC_WAKE | other_output);
        assert_eq!(
            audio.read(GPIO_INPUT),
            Some(SCL | SDA | POWER_HOLD | DAC_WAKE | other_output)
        );
        for (i, id) in [0x43, 0x13, 0x10].into_iter().enumerate() {
            assert_eq!(read_register(&mut audio, [1, 0, i as u8]), id);
        }
        assert_eq!(read_register(&mut audio, [9, 0, 3]), 0xa8);
        write_register(&mut audio, [9, 0, 3], 0xab);
        assert_eq!(read_register(&mut audio, [9, 0, 3]), 0xab);
        audio.write(GPIO_DATA, POWER_HOLD | other_output);
        audio.write(GPIO_DATA, POWER_HOLD | DAC_WAKE | other_output);
        assert_eq!(read_register(&mut audio, [9, 0, 3]), 0xa8);
    }

    #[test]
    fn status_tracks_dac_power_sequence() {
        // HW 1.0.0 external VCP_FILT mode does not raise PDN_DONE; firmware
        // uses the timed shutdown path with Status 1 remaining 0x10.
        let mut audio = Audio::default();
        assert_eq!(read_register(&mut audio, [15, 0, 0]), 0);
        write_register(&mut audio, [2, 0, 0], 0xf6);
        assert_eq!(read_register(&mut audio, [15, 0, 0]), 0x10);
        write_register(&mut audio, [2, 0, 0], 0xa6);
        assert_eq!(read_register(&mut audio, [15, 0, 0]), 0x10);
        write_register(&mut audio, [2, 0, 0], 0xb6);
        assert_eq!(read_register(&mut audio, [15, 0, 0]), 0x10);
        assert_eq!(read_register(&mut audio, [15, 0, 0]), 0x10);
        assert_eq!(read_register(&mut audio, [15, 0, 1]), 0);

        // The ideal confirmed-completion path can still be exercised.
        let mut audio = Audio::default();
        audio.enable_power_down_done();
        write_register(&mut audio, [2, 0, 0], 0xa6);
        write_register(&mut audio, [2, 0, 0], 0xb6);
        assert_eq!(read_register(&mut audio, [15, 0, 0]), 0x11);
        assert_eq!(read_register(&mut audio, [15, 0, 0]), 0x10);
    }

    #[test]
    fn stereo_fifo_drains_on_instruction_clock() {
        let mut audio = Audio::default();
        for _ in 0..16 {
            audio.write(TX_DATA, 0x1234_5678);
            audio.write(TX_DATA, 0x8765_4321);
        }
        audio.write(TX_DATA, 0);
        assert_eq!(audio.read(FIFO_LEVEL), Some(32));
        audio.tick(500);
        assert!(audio.drain().is_empty());

        audio.write(TRANSFER, 1);
        for _ in 0..7 {
            audio.tick(64);
        }
        audio.tick(51);
        assert_eq!(audio.read(FIFO_LEVEL), Some(32));
        audio.tick(1);
        assert_eq!(audio.read(FIFO_LEVEL), Some(30));
        assert_eq!(audio.drain(), [0x1234, 0x8765_u16 as i16]);
        assert!(audio.drain().is_empty());
        audio.tick(7500);
        assert_eq!(audio.drain().len(), 30);
        assert_eq!(audio.read(IRQ_STATUS), Some(0));
        audio.tick(500);
        assert_eq!(audio.read(IRQ_STATUS), Some(TX_UNDERRUN));
        audio.write(TRANSFER, 0);
        audio.write(CLEAR, 1);
        audio.write(IRQ_CONTROL, CLEAR_TX_UNDERRUN);
        assert_eq!(audio.read(CLEAR), Some(0));
        assert_eq!(audio.read(FIFO_LEVEL), Some(0));
        assert_eq!(audio.read(IRQ_STATUS), Some(0));
    }

    #[test]
    fn host_audio_waits_for_verified_unmute_and_wire_stays_separate() {
        let mut audio = Audio::default();
        wake(&mut audio);
        write_register(&mut audio, [9, 0, 2], 0);
        write_register(&mut audio, [2, 0, 0], 0xa6);
        write_register(&mut audio, [9, 0, 3], 0xab);
        // Digital-only or muted codec output is silent to the host while the
        // wire capture still observes the serializer's words.
        play_test_frame(&mut audio, 0x1234, -0x2345);
        assert!(audio.drain_host().is_empty());
        assert_eq!(audio.drain_wire().len(), 2);

        write_register(&mut audio, [9, 0, 3], 0xec);
        // Writing unmute alone is not enough; the readback must verify it.
        assert!(!audio.codec_unmuted());
        play_test_frame(&mut audio, 0x1234, -0x2345);
        assert!(audio.drain_host().is_empty());
        assert_eq!(read_register(&mut audio, [9, 0, 3]), 0xec);
        assert!(audio.codec_unmuted());
        assert_eq!(audio.drain_wire().len(), 2);
        play_test_frame(&mut audio, 0x1234, -0x2345);
        let host = audio.drain_host();
        assert_eq!(host.len(), 1);
        assert_eq!(host[0].rate_hz, 48_000);
        assert_eq!(host[0].pcm, vec![0x1234, -0x2345]);
        assert_eq!(audio.drain_wire().len(), 2);

        // Mutings silence the host and mark the stream ended, but leave the
        // wire capture observable.
        write_register(&mut audio, [9, 0, 3], 0xef);
        assert!(audio.take_host_stream_ended());
        play_test_frame(&mut audio, 0x1234, -0x2345);
        assert!(audio.drain_host().is_empty());
        assert_eq!(audio.drain_wire().len(), 2);
    }

    #[test]
    fn host_mute_and_codec_fault_gate_admitted_pcm() {
        let mut audio = Audio::default();
        admit_codec(&mut audio);
        audio.set_host_muted(true);
        play_test_frame(&mut audio, 0x1234, -0x2345);
        assert!(audio.drain_host().is_empty());
        assert_eq!(audio.drain_wire().len(), 2);
        audio.set_host_muted(false);
        play_test_frame(&mut audio, 0x1234, -0x2345);
        assert_eq!(audio.drain_host()[0].pcm, vec![0x1234, -0x2345]);
        assert_eq!(audio.drain_wire().len(), 2);

        // Failed unmute readback rejects admission and emergency mute ends any
        // previous stream.
        write_register(&mut audio, [9, 0, 3], 0xef);
        audio.take_host_stream_ended();
        audio.set_unmute_readback_fault(true);
        write_register(&mut audio, [9, 0, 3], 0xec);
        assert_eq!(read_register(&mut audio, [9, 0, 3]), 0xed);
        assert!(!audio.codec_unmuted());
        play_test_frame(&mut audio, 0x1234, -0x2345);
        assert!(audio.drain_host().is_empty());
        assert_eq!(audio.drain_wire().len(), 2);

        // WAKE falling resets the codec and closes admission.
        audio.set_unmute_readback_fault(false);
        write_register(&mut audio, [9, 0, 3], 0xec);
        assert_eq!(read_register(&mut audio, [9, 0, 3]), 0xec);
        assert!(audio.codec_unmuted());
        audio.write(GPIO_DATA, POWER_HOLD);
        assert!(!audio.codec_unmuted());
        assert!(audio.take_host_stream_ended());
        audio.write(GPIO_DATA, POWER_HOLD | DAC_WAKE);
        assert_eq!(read_register(&mut audio, [9, 0, 3]), 0xa8);
    }

    #[test]
    fn rail_low_blocks_admitted_host_output() {
        let mut audio = Audio::default();
        admit_codec(&mut audio);
        audio.set_rail(false);
        assert!(audio.take_host_stream_ended());
        play_test_frame(&mut audio, 0x1234, -0x2345);
        assert!(audio.drain_host().is_empty());
        assert_eq!(audio.drain_wire().len(), 2);
        audio.set_rail(true);
        write_register(&mut audio, [9, 0, 3], 0xec);
        assert_eq!(read_register(&mut audio, [9, 0, 3]), 0xec);
        play_test_frame(&mut audio, 0x1234, -0x2345);
        assert_eq!(audio.drain_host()[0].pcm, vec![0x1234, -0x2345]);
    }

    #[test]
    fn codec_events_record_shutdown_timing_and_gate_boundaries() {
        let mut audio = Audio::default();
        admit_codec(&mut audio);
        audio.clear_codec_events();
        // Advance 150 ms then write mute, then 100 ms later power down.
        audio.advance(150 * 48); // 150 ms at 48 MHz cycles? 150ms = 7.2M cycles.
        audio.advance(150_000 * 48 - 150 * 48);
        write_register(&mut audio, [9, 0, 3], 0xab);
        let mute_at = audio.codec_events().last().unwrap().cycles;
        assert!(mute_at >= 150_000 * 48);
        audio.advance(100_000 * 48);
        write_register(&mut audio, [8, 0, 0x46], 0x21);
        write_register(&mut audio, [2, 0, 0], 0xb6);
        let hp_down = *audio.codec_events().last().unwrap();
        assert_eq!((hp_down.register, hp_down.value), (0x020000, 0xb6));
        assert!(hp_down.cycles - mute_at >= 100_000 * 48);
        audio.advance(100_000 * 48);
        write_register(&mut audio, [2, 0, 0], 0xf6);
        let asp_down = *audio.codec_events().last().unwrap();
        assert_eq!((asp_down.register, asp_down.value), (0x020000, 0xf6));
        assert!(asp_down.cycles - hp_down.cycles >= 100_000 * 48);
        assert!(!audio.codec_unmuted());
    }
}
