//! Native-rate CS43131 lifecycle. The caller owns I²S1 clocks, DMA and audio data.
//! Audible operation uses the existing Live Player's authorized bench wiring.

#[path = "native_output/io.rs"]
mod io;
#[cfg(test)]
#[path = "native_output/tests.rs"]
mod tests;

use io::{Bus, GPIO1A, read, write};
use opendac_board::registers::{
    CRU_BASE, GPIO_SWPORT_DDR_OFFSET, GPIO1_BASE, GRF_GPIO0A_IOMUX, GRF_IOMUX_CON, I2S1_BASE,
};
use opendac_board::{
    clocks::playback::Rate,
    codec::{
        ADDRESS,
        gain::{BENCH_VOLUME, IRQ_PLAYER_QUIETEST},
        native::Format,
        receiver,
        shutdown::Io,
    },
};

const POWER: u32 = 0x020000;
const MUTE: u32 = 0x090003;
const VOLUME_B: u32 = 0x090001;
const VOLUME_A: u32 = 0x090002;
const SOURCE: u32 = 0x010006;
const PAD: u32 = 0x01000d;
const STATUS1: u32 = 0x0f0000;
const STATUS2: u32 = 0x0f0001;
const MASK1: u32 = 0x0f0010;
const MASK2: u32 = 0x0f0011;
const CLASS_H: u32 = 0x0b0000;
const HP: u32 = 0x080000;
const VENDOR: u32 = 0x010010;
const HP_START: u32 = 0x080032;
const HP_STOP: u32 = 0x080046;
const MUTED: u8 = 0xab;
// PCM_VOL_BEQA links both channels to register A. PCM_SZC remains in
// soft-ramp mode, including for simultaneous manual mute and unmute.
const LINKED_PLAY: u8 = 0xec;
const LINKED_MUTE: u8 = 0xef;
// The best-effort fault mute must work even when the PCM clocks have stopped.
const FAULT_MUTE: u8 = LINKED_MUTE & !0x30;

const I2S: u32 = I2S1_BASE;
const PAD_MASK: u32 = 0x00fc;
const PAD_I2S: u32 = 0x0054;
const STATE: u8 = 65;
const ROUTE: u8 = 66;
const CODEC: u8 = 67;
const XTAL: u8 = 68;
const ASP: u8 = 69;
const SHUTDOWN: u8 = 70;
const PDN_STATUS: u8 = 71;
pub const EMERGENCY_MUTE_FAILED: u8 = 72;

pub struct Output {
    format: Format,
    digital_only: bool,
    claimed: bool,
    codec_dirty: bool,
    pads_claimed: bool,
    prepared: bool,
    rail_possible: bool,
    hp_attempted: bool,
    stopped: bool,
    shutdown_timed: bool,
    volume: Volume,
}

impl Output {
    pub const fn new(format: Format, digital_only: bool) -> Self {
        Self {
            format,
            digital_only,
            claimed: false,
            codec_dirty: false,
            pads_claimed: false,
            prepared: false,
            rail_possible: false,
            hp_attempted: false,
            stopped: false,
            shutdown_timed: false,
            volume: Volume::Inactive,
        }
    }

    /// Includes a partially successful GPIO/codec claim.
    pub fn owned(&self) -> bool {
        self.claimed
    }

    /// The post-guard status selected timed shutdown. Check stop and release
    /// results separately, since subsequent evidence or cleanup can fail.
    #[allow(dead_code)] // Available to native telemetry.
    pub fn shutdown_timed(&self) -> bool {
        self.shutdown_timed
    }

    #[inline(never)]
    pub fn prepare(&mut self) -> Result<(), u8> {
        if self.claimed {
            return Err(STATE);
        }
        io::preflight()?;
        self.route(false)?;
        if read(GPIO1A) & 0x00ff != 0
            || read(GPIO1_BASE + GPIO_SWPORT_DDR_OFFSET) & 0xf != 0
            || read(GRF_IOMUX_CON) & (1 << 13) != 0
        {
            return Err(ROUTE);
        }
        let gpio0a = read(GRF_GPIO0A_IOMUX);
        if (0..5).any(|pin| (gpio0a >> (pin * 2)) & 3 == 2) {
            return Err(ROUTE);
        }
        self.stopped = false;
        self.claimed = true;
        io::claim()?;
        let mut idle = || Ok(());
        let mut io = Bus::new(&mut idle);
        expect(&mut io, 0x010000, 0x43)?;
        expect(&mut io, 0x010001, 0x13)?;
        if reg(&mut io, 0x010002)? & 0xf0 != 0x10 {
            return Err(CODEC);
        }
        for (addr, value) in [
            (POWER, 0xfe),
            (MUTE, 0xa8),
            (PAD, 3),
            (SOURCE, 6),
            (MASK1, 255),
            (MASK2, 0xf8),
            (CLASS_H, 0x1e),
            (HP, 0x30),
            (VOLUME_B, BENCH_VOLUME),
            (VOLUME_A, BENCH_VOLUME),
        ] {
            expect(&mut io, addr, value)?;
        }
        self.codec_dirty = true;
        set(&mut io, MUTE, MUTED)?;
        if !self.digital_only {
            // Stage external mode with the same all-down guard as Live Player.
            set(&mut io, CLASS_H, 0x1f)?;
            io.wait_us(10_000)?;
            set(&mut io, HP, 0x10)?;
            expect(&mut io, POWER, 0xfe)?;
        }
        if let Err(error) = receiver::prepare_crystal(&mut io) {
            // A failed STOP may follow an accepted clock selection.
            io.wait_us(150)?;
            return Err(receiver_fault(error));
        }
        self.format
            .configure_codec(&mut io)
            .map_err(receiver_fault)?;
        set(&mut io, PAD, 2)?;
        set(&mut io, MASK2, 0)?;
        reg(&mut io, STATUS2)?;

        if !self.digital_only {
            // Run the same external-enable mode and settle guards as the
            // Live bench path. Physical rail voltage is not visible in MMIO.
            io::awake(false)?;
            self.rail_possible = true;
            io::rail(true);
            io.wait_us(105_000)?;
            io::awake(true)?;
            expect(&mut io, CLASS_H, 0x1f)?;
        }
        expect(&mut io, MUTE, MUTED)?;
        expect(&mut io, POWER, 0xf6)?;
        self.pads_claimed = true;
        pad_mux(PAD_I2S)?;
        self.prepared = true;
        Ok(())
    }

    #[inline(never)]
    pub fn start(&mut self, service: &mut dyn FnMut() -> Result<(), u8>) -> Result<(), u8> {
        if !self.prepared || self.stopped {
            return Err(STATE);
        }
        self.prepared = false; // Consume startup even if a write only partially succeeds.
        let mut io = Bus::new(service);
        let result = self.start_muted(&mut io);
        if result.is_err() && self.hp_attempted {
            self.volume = Volume::Faulted;
            emergency_mute(&mut io)?;
        }
        result
    }

    fn start_muted(&mut self, io: &mut Bus<'_>) -> Result<(), u8> {
        (io.service)()?;
        self.running()?;
        io::awake(self.rail_possible)?;
        expect(io, MUTE, MUTED)?;
        expect(io, POWER, 0xf6)?;
        if !self.digital_only {
            // Cirrus Example 5-5 brackets ASP and HP startup. Keep the
            // default matched (-60 dB) digital gain until A6 is verified.
            put(io, VENDOR, 0x99)?;
            put(io, HP_START, 0x20)?;
        }
        set(io, POWER, 0xb6)?;
        // Discard the ASP enable transition, then check a steady clock window.
        reg(io, STATUS2)?;
        io.wait_us(1_000)?;
        status1(io)?;
        asp_status(io)?;
        if self.digital_only {
            return expect(io, MUTE, MUTED);
        }

        for (addr, value) in [
            (SOURCE, 4),
            (PAD, 2),
            (CLASS_H, 0x1f),
            (HP, 0x10),
            (VOLUME_B, BENCH_VOLUME),
            (VOLUME_A, BENCH_VOLUME),
            (MUTE, MUTED),
            (POWER, 0xb6),
        ] {
            expect(io, addr, value)?;
        }
        io::awake(true)?;
        self.running()?;
        set(io, MUTE, LINKED_MUTE)?;
        self.hp_attempted = true;
        set(io, POWER, 0xa6)?;
        io.wait_us(12_000)?;
        put(io, HP_START, 0)?;
        put(io, VENDOR, 0)?;
        expect(io, POWER, 0xa6)?;
        expect(io, MUTE, LINKED_MUTE)?;
        status1(io)?;
        asp_status(io)?;
        self.running()?;
        self.volume = Volume::Muted;
        Ok(())
    }

    /// Retarget the codec ramp, or request manual mute on both channels.
    /// The service callback keeps TX running during control-port transfers.
    #[inline(never)]
    pub fn set_volume(
        &mut self,
        attenuation: Option<u8>,
        detail: &mut u32,
        service: &mut dyn FnMut() -> Result<(), u8>,
    ) -> Result<(), u8> {
        if self.digital_only || !self.hp_attempted || self.stopped {
            return Err(STATE);
        }
        let unmute = self.volume == Volume::Muted && attenuation.is_some();
        // Unmute performs two complete write/readback sequences while TX
        // carries silence. Keep the shorter bound for a single live write.
        let limit = if unmute { io::UNMUTE_US } else { io::UPDATE_US };
        let (result, update_detail) =
            io::bounded(limit, service, |bus| self.volume.update(bus, attenuation));
        if result.is_err() || (unmute && *detail == 0) {
            *detail = update_detail;
        }
        if result.is_err() {
            self.volume = Volume::Faulted;
            emergency_mute(&mut Bus::new(service))?;
        }
        result
    }

    /// Mute, apply the HP shutdown policy, and verify ASP power-down before
    /// the pipeline tears down TX and DMA.
    #[inline(never)]
    pub fn stop(&mut self, service: &mut dyn FnMut() -> Result<(), u8>) -> Result<(), u8> {
        if !self.claimed || self.stopped {
            return Ok(());
        }
        if self.codec_dirty {
            let mut idle = || Ok(());
            // A failed DMA prefill or digital track may already have stopped
            // TX. With no possible HP startup, the muted ASP can power down
            // directly without trying to rearm that transport.
            let service = if !self.hp_attempted && i2s_accessible() && read(I2S + 0x1c) & 7 == 0 {
                &mut idle
            } else {
                service
            };
            let mut io = Bus::new(service);
            let result = self.stop_codec(&mut io);
            if result.is_err() && self.hp_attempted {
                self.volume = Volume::Faulted;
                emergency_mute(&mut io)?;
            }
            result?;
        }
        self.stopped = true;
        Ok(())
    }

    /// Attempt codec mute as soon as the player latches a transport fault.
    /// Continue servicing any surviving clocks during the write. This leaves
    /// full codec shutdown and verification to stop.
    #[inline(never)]
    pub fn mute_fault(&mut self, service: &mut dyn FnMut()) -> Result<(), u8> {
        if self.hp_attempted && !self.stopped {
            self.volume = Volume::Faulted;
            emergency_mute(&mut Bus::new(&mut || {
                service();
                Ok(())
            }))?;
        }
        Ok(())
    }

    fn stop_codec(&mut self, io: &mut Bus<'_>) -> Result<(), u8> {
        if self.hp_attempted {
            // Clocks must remain valid throughout the HP shutdown guard.
            self.running()?;
            put(io, VENDOR, 0x99)?;
            put(io, HP_STOP, 0x21)?;
        }
        let muted = if self.hp_attempted {
            LINKED_MUTE
        } else {
            MUTED
        };
        set(io, MUTE, muted)?;
        if self.hp_attempted {
            expect(io, POWER, 0xa6)?;
            io.wait_us(150_000)?;
            self.running()?;
            io::awake(true)?;
            power_down_hp(io, &mut self.shutdown_timed)?;
            put(io, HP_STOP, 0x20)?;
            set(io, MASK1, 0xe7)?;
        } else {
            match reg(io, POWER)? {
                0xb6 => set(io, POWER, 0xf6)?,
                0xf6 | 0xfe => (),
                _ => return Err(SHUTDOWN),
            }
        }
        if !self.digital_only {
            put(io, HP_START, 0)?;
            put(io, VENDOR, 0)?;
            set(io, VOLUME_B, BENCH_VOLUME)?;
            set(io, VOLUME_A, BENCH_VOLUME)?;
            set(io, MUTE, MUTED)?;
        }
        expect(io, MUTE, MUTED)
    }

    #[inline(never)]
    pub fn release(&mut self) -> Result<(), u8> {
        if !self.claimed {
            return Ok(());
        }
        if !self.stopped
            || !i2s_accessible()
            || read(I2S + 0x1c) & 7 != 0
            || read(I2S + 0x10) & 0x0100_0100 != 0
            || read(I2S + 0x20) & 3 != 0
            || read(I2S + 0x0c) & 0x3f00_003f != 0
        {
            return Err(STATE);
        }
        if self.pads_claimed {
            pad_mux(0)?;
        }
        if self.codec_dirty {
            let mut idle = || Ok(());
            let mut io = Bus::new(&mut idle);
            let power = reg(&mut io, POWER)?;
            if !matches!(power, 0xf6 | 0xfe) {
                return Err(SHUTDOWN);
            }
            expect(&mut io, MUTE, MUTED)?;
            set(&mut io, PAD, 3)?;
            set(&mut io, MASK2, 0xf8)?;
            set(&mut io, SOURCE, 6)?;
            set(&mut io, POWER, 0xfe)?;
            set(&mut io, MASK1, 255)?;
            self.codec_dirty = false;
        }
        if self.rail_possible {
            io::rail(false);
            Bus::new(&mut || Ok(())).wait_us(22_000)?;
            io::awake(false)?;
        }
        io::release()?;
        *self = Self::new(self.format, self.digital_only);
        Ok(())
    }

    fn running(&self) -> Result<(), u8> {
        self.route(true)?;
        if read(GPIO1A) & PAD_MASK != PAD_I2S || read(I2S + 0x18) & 2 != 0 {
            return Err(ROUTE);
        }
        Ok(())
    }

    fn route(&self, running: bool) -> Result<(), u8> {
        if !i2s_accessible() {
            return Err(ROUTE);
        }
        let parent = match read(CRU_BASE + 0x14) & 7 {
            0 => Rate::Idle,
            3 => Rate::Playback,
            _ => return Err(ROUTE),
        };
        let (select, fraction) = self.format.i2s_clock_words(parent);
        if read(CRU_BASE + 0x20) & 0x937f != select
            || read(CRU_BASE + 0x54) != fraction
            || read(CRU_BASE + 0x84) & 0xf != 4
            || read(I2S) != 0x401f
            || read(I2S + 8) != self.format.i2s_ckr()
            || read(I2S + 0x1c) & 7 != u32::from(running)
        {
            return Err(ROUTE);
        }
        Ok(())
    }
}

fn i2s_accessible() -> bool {
    read(CRU_BASE + 0xa0) & 4 == 0 && read(CRU_BASE + 0xc0) & 16 == 0
}

fn pad_mux(value: u32) -> Result<(), u8> {
    write(GPIO1A, (PAD_MASK << 16) | value);
    if read(GPIO1A) & PAD_MASK != value {
        return Err(ROUTE);
    }
    Ok(())
}

fn receiver_fault(error: receiver::Error<u8>) -> u8 {
    match error {
        receiver::Error::Io(code) => code,
        receiver::Error::Mismatch(..) => CODEC,
        receiver::Error::ClockFault(_) | receiver::Error::Timeout => XTAL,
    }
}

fn reg(io: &mut impl Io<Error = u8>, addr: u32) -> Result<u8, u8> {
    let [_, high, mid, low] = addr.to_be_bytes();
    io.write(ADDRESS, &[high, mid, low, 1])?;
    io.read_one(ADDRESS)
}

fn put(io: &mut impl Io<Error = u8>, addr: u32, value: u8) -> Result<(), u8> {
    let [_, high, mid, low] = addr.to_be_bytes();
    let result = io.write(ADDRESS, &[high, mid, low, 1, value]);
    if addr == SOURCE {
        io.wait_us(150)?;
    }
    result
}

fn expect(io: &mut impl Io<Error = u8>, addr: u32, value: u8) -> Result<(), u8> {
    if reg(io, addr)? != value {
        return Err(CODEC);
    }
    Ok(())
}

fn set(io: &mut impl Io<Error = u8>, addr: u32, value: u8) -> Result<(), u8> {
    put(io, addr, value)?;
    expect(io, addr, value)
}

fn status1(io: &mut impl Io<Error = u8>) -> Result<u8, u8> {
    let flags = reg(io, STATUS1)?;
    if flags & 0x0a != 0 {
        return Err(XTAL);
    }
    Ok(flags)
}

fn asp_status(io: &mut impl Io<Error = u8>) -> Result<(), u8> {
    if reg(io, STATUS2)? != 0 {
        return Err(ASP);
    }
    Ok(())
}

fn power_down_hp(io: &mut impl Io<Error = u8>, timed: &mut bool) -> Result<(), u8> {
    set(io, MASK1, 0xe6)?;
    status1(io)?;
    if status1(io)? & 1 != 0 {
        return Err(SHUTDOWN);
    }
    expect(io, MUTE, LINKED_MUTE)?;
    expect(io, POWER, 0xa6)?;
    set(io, POWER, 0xb6)?;
    // Live Music's HW 1.0.0 policy. Bus::wait_us services silent TX
    // throughout the guard, including when PDN_DONE is available.
    io.wait_us(100_000)?;
    *timed = match status1(io)? {
        0x11 => false,
        0x10 => true,
        _ => return Err(PDN_STATUS),
    };
    asp_status(io)?;
    expect(io, MUTE, LINKED_MUTE)?;
    expect(io, POWER, 0xb6)?;
    set(io, POWER, 0xf6)
}

pub(super) fn exception_mute() -> bool {
    io::exception_bus_idle() && emergency_mute(&mut Bus::new(&mut || Ok(()))).is_ok()
}

fn emergency_mute(io: &mut Bus<'_>) -> Result<(), u8> {
    mute_with_retry(|service_tx| {
        let service: &mut dyn FnMut() -> Result<(), u8> = if service_tx {
            io.service
        } else {
            &mut || Ok(())
        };
        io::bounded(io::EMERGENCY_MUTE_US, service, |io| {
            set(io, MUTE, FAULT_MUTE)
        })
        .0
    })
}

fn mute_with_retry(mut mute: impl FnMut(bool) -> Result<(), u8>) -> Result<(), u8> {
    mute(true)
        .or_else(|_| mute(false))
        .map_err(|_| EMERGENCY_MUTE_FAILED)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Volume {
    Inactive,
    Muted,
    Audible(u8),
    Faulted,
}

impl Volume {
    fn update(&mut self, io: &mut impl Io<Error = u8>, attenuation: Option<u8>) -> Result<(), u8> {
        if matches!(self, Self::Inactive | Self::Faulted) {
            return Err(STATE);
        }
        let target = match attenuation {
            Some(value) if value <= IRQ_PLAYER_QUIETEST => Self::Audible(value),
            Some(_) => return Err(CODEC),
            None => Self::Muted,
        };
        if target == *self {
            return Ok(());
        }
        match target {
            Self::Muted => set(io, MUTE, LINKED_MUTE)?,
            Self::Audible(value) => {
                // Both channels see this single write. Read back the target
                // before unmuting; the codec controls ramp timing internally.
                set(io, VOLUME_A, value)?;
                if *self == Self::Muted {
                    set(io, MUTE, LINKED_PLAY)?;
                }
            }
            _ => unreachable!(),
        }
        *self = target;
        Ok(())
    }
}
