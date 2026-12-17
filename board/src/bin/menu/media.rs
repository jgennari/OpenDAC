//! Read-only SD handoff state for Live. Available even if the mount fails.
use echolab::live::Report;
use echolab_board::registers::{GPIO_EXT_PORT_OFFSET, GPIO0_BASE};

pub fn status(request: &Report) -> Report {
    const CRU: u32 = 0x4018_0000;
    const GRF: u32 = 0x5001_0000;
    let mut reply = *request;
    reply[1] = 0x91;
    reply[4..8].copy_from_slice(b"SD01");
    // SAFETY: fixed aligned GPIO input/direction, pin mux and clock registers.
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
        let value = unsafe { (address as *const u32).read_volatile() };
        out.copy_from_slice(&value.to_le_bytes());
    }
    let mut p = 0x0300_3000usize;
    // SAFETY: Reset paints this dedicated stack before entering Rust.
    while p < 0x0300_4000 && unsafe { (p as *const u32).read_volatile() } == 0xa5a5_a5a5 {
        p += 4;
    }
    reply[60..].copy_from_slice(&((0x0300_4000 - p) as u32).to_le_bytes());
    reply
}

use echolab::ui::{Directory, Event, Transport, Ui};
use echolab_board::{
    fat::{self, BlockDevice, OwnedFat32},
    library::{Folders, Service},
    sd::{self, Controller, OwnedCard, Registers},
};

struct Bus {
    command: u32,
    last: u32,
    ticks: u32,
    us: u32,
}
impl Registers for Bus {
    fn read32(&mut self, address: u32) -> u32 {
        // SAFETY: private adapter used exclusively by Controller with fixed register addresses.
        unsafe { (address as *const u32).read_volatile() }
    }
    fn write32(&mut self, address: u32, value: u32) {
        if address == 0x6002_002c {
            self.command = value;
        }
        // SAFETY: sole foreground owner, same whitelist as read32.
        unsafe { (address as *mut u32).write_volatile(value) }
    }
    fn now_us(&mut self) -> u32 {
        let value = self.read32(0xe000_e018);
        self.ticks += self.last.wrapping_sub(value) & 0xffffff;
        self.last = value;
        self.us = self.us.wrapping_add(self.ticks / 48);
        self.ticks %= 48;
        self.us
    }
}
type Device = OwnedCard<Controller<Bus>>;
struct Disk {
    card: Device,
    sector_zero: u32,
    worst: u32,
    reads: u32,
}
fn ticks() -> u32 {
    // SAFETY: menu's free-running 24-bit SysTick current value.
    unsafe { (0xe000_e018 as *const u32).read_volatile() }
}
impl BlockDevice for Disk {
    type Error = sd::Error;
    fn sectors(&self) -> u64 {
        self.card.sectors()
    }
    fn check_media(&mut self) -> Result<(), sd::Error> {
        self.card.check_media()
    }
    fn read_sector(&mut self, lba: u64, out: &mut [u8; 512]) -> Result<(), sd::Error> {
        let start = ticks();
        self.card.read_sector(lba, out)?;
        self.worst = self
            .worst
            .max((start.wrapping_sub(ticks()) & 0xffffff) / 48);
        if lba == 0 {
            self.sector_zero = out.iter().fold(0x811c9dc5u32, |v, &b| {
                (v ^ u32::from(b)).wrapping_mul(16777619)
            });
        }
        self.reads = self.reads.saturating_add(1);
        Ok(())
    }
}
type Volume = OwnedFat32<Disk>;

struct Media {
    volume: Option<Volume>,
    player: Folders,
}
const _: () = assert!(size_of::<Media>() <= 16384 && align_of::<Media>() <= 32);
#[derive(Default)]
pub struct Slot {
    media: Option<&'static mut Media>,
    due: Option<u64>,
    pub metrics: [u32; 4],
}
impl Slot {
    pub fn title(&self, ui: &Ui) -> &str {
        self.media.as_ref().map_or("", |m| m.player.title(ui))
    }
    pub fn input(&mut self, ui: &mut Ui, event: Event, now: u64) -> bool {
        if ui.music_open()
            && let Some(m) = self.media.as_mut()
        {
            if m.player.input(ui, event) == Service::Remount {
                self.due = Some(now + 20000);
            }
            return true;
        }
        false
    }
    pub fn opened(&mut self, now: u64) {
        if self.media.as_ref().is_none_or(|m| m.volume.is_none()) {
            self.due = Some(now + 20000);
        }
    }
    #[inline(never)]
    pub fn close(&mut self, ui: &mut Ui, status: Directory) {
        self.due = None;
        if let Some(m) = self.media.as_mut() {
            if let Some(v) = m.volume.take() {
                v.into_device().card.into_host().power_off();
            }
            m.player.reset(ui, status);
        }
    }
    #[inline(never)]
    fn mount(&mut self, ui: &mut Ui) -> Result<(), sd::Error> {
        self.close(ui, Directory::Missing);
        self.metrics = [1, 0, 0, 0];
        let m = self.media.get_or_insert_with(|| {
            unsafe extern "C" {
                static mut __scratch: [u32; 4096];
            }
            // SAFETY: initialized once after RX64 proof. This profile never uses the DMA pool.
            let ptr = (&raw mut __scratch).cast::<Media>();
            unsafe {
                (&raw mut (*ptr).volume).write(None);
                (&raw mut (*ptr).player).write(Folders::EMPTY);
                &mut *ptr
            }
        });
        // HW 1.0.0 hands off GPIO0.11 as a GPIO input, high when empty.
        if !inserted() {
            return Err(sd::Error::Removed);
        }
        let mut host = Controller::new(Bus {
            command: 0,
            last: 0,
            ticks: 0,
            us: 0,
        });
        host.prepare()
            .inspect_err(|_| self.metrics[3] = host.registers().command)?;
        self.metrics[0] = 2;
        let card = OwnedCard::init_owned(host, sd::NATIVE_LIMITS).map_err(|(e, h)| {
            self.metrics[3] = h.registers().command;
            e
        })?;
        self.metrics[0] = 3;
        self.metrics[1] = card.sectors() as u32;
        Volume::mount_into(
            Disk {
                card,
                sector_zero: 0,
                worst: 0,
                reads: 0,
            },
            &mut m.volume,
        )
        .map_err(|(e, d)| {
            self.metrics[3] = d.sector_zero;
            d.card.into_host().power_off();
            if let fat::Error::Device(e) = e {
                e
            } else {
                sd::Error::Invalidated
            }
        })?;
        self.metrics[0] = 4;
        self.metrics[3] = m.volume.as_ref().unwrap().device().sector_zero;
        m.player.reset(
            ui,
            Directory::Loaded {
                folders: 0,
                tracks: 0,
            },
        );

        Ok(())
    }
    #[inline(never)]
    pub fn poll(&mut self, ui: &mut Ui, now: u64) -> bool {
        if self.due.is_some_and(|t| now >= t) {
            self.due = None;
            if ui.music_open()
                && let Err(e) = self.mount(ui)
            {
                self.metrics[2] = match e {
                    sd::Error::Removed => 1,
                    sd::Error::Timeout(p) => 2 + p as u32,
                    sd::Error::Controller(raw) => 0x10000 | raw,
                    sd::Error::BadResponse(c) => c.word(),
                    sd::Error::CardStatus(s) => s,
                    sd::Error::UnsupportedCard => 6,
                    sd::Error::InvalidCsd => 7,
                    sd::Error::BadLength => 8,
                    _ => 9,
                };
                if e != sd::Error::Removed {
                    ui.set_card_status(Directory::Unreadable);
                }
            }
            return true;
        }
        let Some(m) = self.media.as_mut() else {
            return false;
        };
        let Some(v) = m.volume.as_mut() else {
            return false;
        };
        if v.check_media().is_err() {
            self.close(ui, Directory::Missing);
            return true;
        }
        self.metrics[2] = v.device().worst;
        if !ui.music_open() {
            return false;
        }
        if ui.transport() == Some(Transport::Playing) {
            ui.music_status(Transport::Failed);
            return true;
        }
        self.scan(ui)
    }
    #[inline(never)]
    fn scan(&mut self, ui: &mut Ui) -> bool {
        let Some(m) = self.media.as_mut() else {
            return false;
        };
        let Some(v) = m.volume.as_mut() else {
            return false;
        };
        match m.player.poll(v, ui) {
            Ok(dirty) => dirty,
            Err(_) => {
                self.close(ui, Directory::Unreadable);
                true
            }
        }
    }
}

fn inserted() -> bool {
    // SAFETY: aligned, read-only GPIO0 external level.
    unsafe { ((GPIO0_BASE + GPIO_EXT_PORT_OFFSET) as *const u32).read_volatile() & (1 << 11) == 0 }
}
