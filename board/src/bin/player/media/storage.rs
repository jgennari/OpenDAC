use super::*;

pub fn status(request: &Report) -> Report {
    const CRU: u32 = CRU_BASE;
    const GRF: u32 = GRF_BASE;
    let mut reply = *request;
    reply[1] = 0x91;
    reply[4..8].copy_from_slice(b"SD01");
    // Use only fixed GPIO input/direction, pin mux and clock registers.
    // Never touch the SD peripheral when its bus clock might be gated.
    for (out, address) in reply[8..].chunks_exact_mut(4).zip([
        GPIO0_BASE + GPIO_EXT_PORT_OFFSET,
        GPIO0_BASE + 4,
        GRF + 4,
        GRF + 0x20,
        GRF + 0x24,
        CRU + 0x30,
        CRU + 0x84,
        CRU + 0x98,
        CRU + 0xc4,
    ]) {
        // SAFETY: every address above is aligned and readable at handoff.
        #[expect(unsafe_code)]
        let value = unsafe { (address as *const u32).read_volatile() };
        out.copy_from_slice(&value.to_le_bytes());
    }
    let msp = stack_watermark(STACK_FLOOR, STACK_TOP);
    let psp = stack_watermark(PROCESS_STACK_FLOOR, PROCESS_STACK_TOP);
    reply[56..60].copy_from_slice(&msp.to_le_bytes());
    reply[60..64].copy_from_slice(&psp.to_le_bytes());
    reply
}

#[inline(never)]
fn stack_watermark(mut bottom: u32, top: u32) -> u32 {
    while bottom < top {
        // SAFETY: Reset paints the aligned linker-reserved stacks before Rust starts.
        #[expect(unsafe_code)]
        let word = unsafe { (bottom as *const u32).read_volatile() };
        if word != STACK_FILL {
            break;
        }
        bottom += 4;
    }
    top - bottom
}

pub(crate) struct Bus {
    pub(super) command: u32,
    last: u32,
    ticks: u32,
    us: u32,
}
impl Bus {
    pub(crate) fn new() -> Self {
        Self {
            command: 0,
            last: ticks(),
            ticks: 0,
            us: 0,
        }
    }
}

impl Registers for Bus {
    fn read32(&mut self, address: u32) -> u32 {
        // SAFETY: private adapter used exclusively by Controller with fixed register addresses.
        #[expect(unsafe_code)]
        unsafe {
            (address as *const u32).read_volatile()
        }
    }
    fn write32(&mut self, address: u32, value: u32) {
        if address == SDMMC_CMD {
            self.command = value;
        }
        // SAFETY: sole foreground owner, same whitelist as read32.
        #[expect(unsafe_code)]
        unsafe {
            (address as *mut u32).write_volatile(value)
        }
    }
    fn now_us(&mut self) -> u32 {
        let value = self.read32(SYSTICK_VAL);
        self.ticks += self.last.wrapping_sub(value) & 0xffffff;
        self.last = value;
        self.us = self.us.wrapping_add(self.ticks / 48);
        self.ticks %= 48;
        self.us
    }
}

/// Keep the transaction on the foreground stack, with bounded playback
/// service through every eMMC wait. Only the timer path invokes playback.
/// FIFO words and controller register transitions are never reentrant.
pub(super) struct PlaybackBus<'a> {
    bus: Bus,
    pump: &'a mut dyn FnMut(),
    serviced: u32,
}

impl<'a> PlaybackBus<'a> {
    pub(super) fn new(pump: &'a mut dyn FnMut()) -> Self {
        Self {
            bus: Bus::new(),
            pump,
            serviced: 0,
        }
    }
}

impl Registers for PlaybackBus<'_> {
    fn read32(&mut self, address: u32) -> u32 {
        self.bus.read32(address)
    }

    fn write32(&mut self, address: u32, value: u32) {
        self.bus.write32(address, value);
    }

    fn now_us(&mut self) -> u32 {
        let now = self.bus.now_us();
        if now.wrapping_sub(self.serviced) >= 40 {
            (self.pump)();
            self.serviced = self.bus.now_us();
            self.serviced
        } else {
            now
        }
    }
}

pub(crate) fn ticks() -> u32 {
    // SAFETY: player's free-running 24-bit SysTick current value.
    #[expect(unsafe_code)]
    unsafe {
        (SYSTICK_VAL as *const u32).read_volatile()
    }
}

pub(super) type Volume = OwnedFat32<Disk>;

// The two sessions are mutually exclusive. Share the original streaming
// card reservation, including its 512-byte staging buffer.
pub(super) type NativeCard = RefCell<Option<Source>>;

#[expect(
    clippy::large_enum_variant,
    reason = "exclusive fixed scratch allocation without a heap"
)]
pub(super) enum Source {
    Sd(sd::StreamingCard<Controller<Bus>>),
    Internal(super::internal::Internal),
}

impl Source {
    pub(super) fn pending_lba(&self) -> Option<u64> {
        match self {
            Self::Sd(card) => card.pending_lba(),
            Self::Internal(_) => None,
        }
    }

    pub(super) fn retire_read(&mut self) -> Result<(), sd::StreamingError> {
        match self {
            Self::Sd(card) => card.retire_read(),
            Self::Internal(_) => Ok(()),
        }
    }

    pub(super) fn start_native_streaming(&mut self) -> Result<(), sd::Error> {
        match self {
            Self::Sd(card) => card.start_native_streaming(),
            Self::Internal(device) => device.check_media(),
        }
    }
}

pub(super) struct Disk {
    pub(super) card: &'static NativeCard,
    pub(super) browsing: core::cell::Cell<bool>,
    // MAX disables profiling outside the playback input burst. Samples encode ticks + 1.
    pub(super) playback_sd_peak: core::cell::Cell<u32>,
    pub(super) playback_sd_start: core::cell::Cell<u32>,
}

impl Disk {
    pub(super) fn internal(&self) -> bool {
        matches!(self.card.borrow().as_ref(), Some(Source::Internal(_)))
    }
}

impl BlockDevice for Disk {
    type Error = sd::StreamingError;
    fn cache_id(&self) -> Option<[u32; 4]> {
        match self.card.borrow().as_ref() {
            Some(Source::Sd(card)) => card.cache_id(),
            _ => None,
        }
    }

    fn cache_writable(&self) -> bool {
        matches!(self.card.borrow().as_ref(),Some(Source::Sd(card)) if card.cache_writable())
    }
    fn cache_write(&mut self, lba: u64, data: &[u8; 512]) -> bool {
        match self.card.borrow_mut().as_mut() {
            Some(Source::Sd(card)) => card.cache_write(lba, data),
            _ => false,
        }
    }

    fn sectors(&self) -> u64 {
        match self.card.borrow().as_ref() {
            Some(Source::Sd(card)) => card.sectors(),
            Some(Source::Internal(device)) => device.sectors(),
            None => 0,
        }
    }
    fn check_media(&mut self) -> Result<(), Self::Error> {
        match self.card.borrow_mut().as_mut() {
            Some(Source::Sd(card)) => card.check_media(),
            Some(Source::Internal(device)) => device.check_media().map_err(sd::StreamingError::Sd),
            None => Err(sd::StreamingError::Sd(sd::Error::Invalidated)),
        }
    }
    fn read_sector(&mut self, lba: u64, dst: &mut [u8; 512]) -> Result<(), Self::Error> {
        match self.card.borrow_mut().as_mut() {
            Some(Source::Internal(device)) => {
                device.read_sector(lba, dst).map_err(sd::StreamingError::Sd)
            }
            Some(Source::Sd(card)) => {
                if self.browsing.get() && card.pending_lba().is_some_and(|pending| pending != lba) {
                    card.retire_read()?;
                    return Err(sd::StreamingError::Pending);
                }
                let peak = self.playback_sd_peak.get();
                if peak == u32::MAX {
                    return card.read_sector(lba, dst);
                };
                if card.pending_lba().is_none() {
                    self.playback_sd_start.set(ticks());
                }
                let result = card.read_sector(lba, dst);
                if result.is_ok() {
                    let elapsed = self.playback_sd_start.get().wrapping_sub(ticks()) & 0xff_ffff;
                    self.playback_sd_peak.set(peak.max(elapsed + 1));
                }
                result
            }
            None => Err(sd::StreamingError::Sd(sd::Error::Invalidated)),
        }
    }
}

#[inline(never)]
pub(super) fn install_card(slot: &NativeCard, card: OwnedCard<Controller<Bus>>) {
    *slot.borrow_mut() = Some(Source::Sd(sd::StreamingCard::new(card)));
}

#[inline(never)]
pub(super) fn shutdown_card(slot: &NativeCard) -> Result<(), sd::Error> {
    match slot.take().ok_or(sd::Error::Invalidated)? {
        Source::Sd(card) => card.finish_removable(),
        Source::Internal(mut device) => {
            device.release().then_some(()).ok_or(sd::Error::Invalidated)
        }
    }
}

pub(super) type DiskError = sd::StreamingError;

pub(super) fn inserted() -> bool {
    // SAFETY: aligned, read-only GPIO0 external level.
    #[expect(unsafe_code)]
    unsafe {
        ((GPIO0_BASE + GPIO_EXT_PORT_OFFSET) as *const u32).read_volatile() & (1 << 11) == 0
    }
}
