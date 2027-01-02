//! CS43131 control-bus model: GPIO wake, I²C register bank and output gating.

use std::collections::BTreeMap;

const DAC_ADDRESS: u8 = 0x33;
const DAC_POWER: u32 = 0x020000;
const MUTE: u32 = 0x090003;
const VOLUME_B: u32 = 0x090001;
const VOLUME_A: u32 = 0x090002;
const STATUS2: u32 = 0x0f0001;
const IRQ1: u32 = 0x0f0000;

/// One accepted CS43131 register write observed on the control bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodecEvent {
    pub register: u32,
    pub value: u8,
    pub cycles: u64,
    pub wire_words: u64,
    pub host_frames: u64,
}

#[derive(Clone, Copy, Debug, Default)]
enum Phase {
    #[default]
    Idle,
    Receive,
    Ack {
        accepted: bool,
    },
    Send {
        byte: u8,
    },
    MasterAck,
}

pub(super) struct Codec {
    phase: Phase,
    pub(super) sda_low: bool,
    nbits: u8,
    address_byte: bool,
    reading: bool,
    byte: u8,
    payload_bytes: u32,
    selector: u32,
    register: u32,
    values: BTreeMap<u32, u8>,

    power_down_done: bool,
    power_down_done_enabled: bool,
    suppress_done: bool,
    suppressed: u32,

    unmute_pending: Option<u8>,
    output_admitted: bool,
    host_gain: [i32; 2],
    unmute_readback_fault: bool,

    cycles: u64,
    wire_words: u64,
    host_frames: u64,
    events: Vec<CodecEvent>,
}

impl Default for Codec {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            sda_low: false,
            nbits: 0,
            address_byte: false,
            reading: false,
            byte: 0,
            payload_bytes: 0,
            selector: 0,
            register: 0,
            values: BTreeMap::new(),
            power_down_done: false,
            power_down_done_enabled: false,
            suppress_done: false,
            suppressed: 0,
            unmute_pending: None,
            output_admitted: false,
            host_gain: [0; 2],
            unmute_readback_fault: false,
            cycles: 0,
            wire_words: 0,
            host_frames: 0,
            events: Vec::new(),
        }
    }
}

impl Codec {
    /// Return the device to reset defaults when WAKE falls. Fault settings,
    /// suppression state and the observed event log survive a reset.
    pub(super) fn reset(&mut self) {
        self.phase = Phase::Idle;
        self.sda_low = false;
        self.nbits = 0;
        self.address_byte = false;
        self.reading = false;
        self.byte = 0;
        self.payload_bytes = 0;
        self.selector = 0;
        self.register = 0;
        self.values.clear();
        self.power_down_done = false;
        self.unmute_pending = None;
        self.output_admitted = false;
        self.refresh_gain();
    }

    pub(super) fn output_admitted(&self) -> bool {
        self.output_admitted
    }

    /// Current codec attenuation as Q15 gains for the admitted stereo output.
    pub(super) fn host_gain(&self) -> [i32; 2] {
        self.host_gain
    }

    fn refresh_gain(&mut self) {
        if !self.output_admitted {
            self.host_gain = [0; 2];
            return;
        }
        let control = self.value(MUTE);
        let linked = control & 0x40 != 0;
        let a = attenuation_gain(self.value(VOLUME_A));
        let b = if linked {
            a
        } else {
            attenuation_gain(self.value(VOLUME_B))
        };
        self.host_gain = [a, b];
    }

    pub(super) fn suppress_done(&mut self) {
        self.suppress_done = true;
    }

    #[cfg(test)]
    pub(super) fn enable_power_down_done(&mut self) {
        self.power_down_done_enabled = true;
    }

    pub(super) fn suppressed(&self) -> u32 {
        self.suppressed
    }

    pub(super) fn set_unmute_readback_fault(&mut self, fault: bool) {
        self.unmute_readback_fault = fault;
    }

    pub(super) fn events(&self) -> &[CodecEvent] {
        &self.events
    }

    pub(super) fn clear_events(&mut self) {
        self.events.clear();
    }

    pub(super) fn edge(
        &mut self,
        before: u32,
        after: u32,
        probe_only: bool,
        now: u64,
        wire_words: u64,
        host_frames: u64,
    ) {
        self.cycles = now;
        self.wire_words = wire_words;
        self.host_frames = host_frames;
        let sda_high = after & super::audio::SDA != 0;
        if before & after & super::audio::SCL != 0 && (before ^ after) & super::audio::SDA != 0 {
            self.sda_low = false;
            self.phase = if sda_high {
                Phase::Idle
            } else {
                Phase::Receive
            };
            self.address_byte = true;
            self.reading = false;
            self.nbits = 0;
            self.byte = 0;
            self.payload_bytes = 0;
            self.selector = 0;
        } else if before & super::audio::SCL == 0 && after & super::audio::SCL != 0 {
            let awake = probe_only || after & super::audio::DAC_WAKE != 0;
            self.rising(sda_high, awake);
        } else if before & super::audio::SCL != 0 && after & super::audio::SCL == 0 {
            self.falling(sda_high);
        }
    }

    fn rising(&mut self, sda_high: bool, awake: bool) {
        match self.phase {
            Phase::Receive => {
                self.nbits += 1;
                self.byte = (self.byte << 1) | u8::from(sda_high);
            }
            Phase::Ack { accepted } => self.sda_low = accepted && awake,
            Phase::Send { byte } => {
                self.sda_low = byte & (0x80 >> self.nbits) == 0;
                self.nbits += 1;
            }
            Phase::Idle | Phase::MasterAck => {}
        }
    }

    fn falling(&mut self, sda_high: bool) {
        self.sda_low = false;
        match self.phase {
            Phase::Receive if self.nbits == 8 => {
                let accepted = if self.address_byte {
                    self.reading = self.byte & 1 != 0;
                    self.byte >> 1 == DAC_ADDRESS
                } else {
                    self.receive_payload(self.byte);
                    true
                };
                self.nbits = 0;
                self.byte = 0;
                self.phase = Phase::Ack { accepted };
            }
            Phase::Ack { accepted } => {
                if !accepted {
                    self.phase = Phase::Idle;
                } else if self.reading {
                    let byte = self.read_register();
                    self.phase = Phase::Send { byte };
                } else {
                    self.phase = Phase::Receive;
                }
                self.address_byte = false;
            }
            Phase::Send { .. } if self.nbits == 8 => self.phase = Phase::MasterAck,
            Phase::MasterAck => {
                if sda_high {
                    self.phase = Phase::Idle;
                } else {
                    self.nbits = 0;
                    self.register = (self.register + 1) & 0xff_ffff;
                    let byte = self.read_register();
                    self.phase = Phase::Send { byte };
                }
            }
            _ => {}
        }
    }

    pub(super) fn transaction(
        &mut self,
        bytes: &[u8],
        cycles: u64,
        wire_words: u64,
        host_frames: u64,
    ) {
        self.payload_bytes = 0;
        self.selector = 0;
        self.cycles = cycles;
        self.wire_words = wire_words;
        self.host_frames = host_frames;
        for &b in bytes {
            self.receive_payload(b);
        }
    }
    fn receive_payload(&mut self, byte: u8) {
        match self.payload_bytes {
            0..=2 => self.selector = (self.selector << 8) | u32::from(byte),
            3 => self.register = self.selector,
            _ => {
                if self.register == DAC_POWER && self.value(DAC_POWER) == 0xa6 && byte == 0xb6 {
                    if self.suppress_done {
                        self.suppressed = self.suppressed.saturating_add(1);
                    } else if self.power_down_done_enabled {
                        self.power_down_done = true;
                    }
                }
                self.apply_write(self.register, byte);
                self.register = (self.register + 1) & 0xff_ffff;
            }
        }
        self.payload_bytes = self.payload_bytes.saturating_add(1);
    }

    fn apply_write(&mut self, register: u32, value: u8) {
        self.values.insert(register, value);
        if register == MUTE {
            let unmuting = unmute_code(value) && self.value(DAC_POWER) & 0x50 == 0;
            self.output_admitted = false;
            self.unmute_pending = Some(value).filter(|_| unmuting);
        } else if register == DAC_POWER && value & 0x50 != 0 {
            // PDN_HP or PDN_ASP asserted: output is no longer admitted.
            self.output_admitted = false;
            self.unmute_pending = None;
        }
        self.refresh_gain();
        self.events.push(CodecEvent {
            register,
            value,
            cycles: self.cycles,
            wire_words: self.wire_words,
            host_frames: self.host_frames,
        });
    }

    fn value(&self, address: u32) -> u8 {
        // (see `unmute_code` for the manual unmute encoding)
        self.values.get(&address).copied().unwrap_or(match address {
            0x010000 => 0x43,
            0x010001 => 0x13,
            0x010002 => 0x10,
            0x010006 => 6,
            0x01000d => 3,
            DAC_POWER => 0xfe,
            0x05000b => 14,
            0x080000 => 0x30,
            0x090001 | 0x090002 => 0x78,
            0x090003 => 0xa8,
            0x0b0000 => 0x1e,
            0x0f0010 => 0xff,
            0x0f0011 => 0xf8,
            _ => 0,
        })
    }

    pub(super) fn read_register(&mut self) -> u8 {
        if self.register == IRQ1 {
            let xtal_ready = if self.value(DAC_POWER) & 8 == 0 {
                0x10
            } else {
                0
            };
            let done = u8::from(std::mem::take(&mut self.power_down_done));
            xtal_ready | done
        } else if self.register == MUTE {
            let actual = self.value(MUTE);
            if unmute_code(actual) && self.unmute_readback_fault {
                // Injected failed unmute readback. The register write was
                // accepted, but verification fails and admission stays closed.
                return actual ^ 1;
            }
            if self.unmute_pending == Some(actual)
                && unmute_code(actual)
                && self.value(DAC_POWER) & 0x50 == 0
            {
                self.output_admitted = true;
                self.unmute_pending = None;
                self.refresh_gain();
            }
            actual
        } else if self.register == STATUS2 {
            self.value(STATUS2)
        } else {
            self.value(self.register)
        }
    }
}

/// Convert a CS43131 attenuation code (0.5 dB steps) to a Q15 linear gain.
fn attenuation_gain(code: u8) -> i32 {
    if code >= 0xfe {
        return 0;
    }
    (32768.0 * 10f64.powf(-f64::from(code) / 40.0)).round() as i32
}

/// Codes written to `PCM_CONTROL` that release both channels: manual mute
/// cleared with soft-ramp control retained (legacy `0xac`, linked `0xec`).
fn unmute_code(value: u8) -> bool {
    value & 0x03 == 0 && value & 0x04 != 0
}
