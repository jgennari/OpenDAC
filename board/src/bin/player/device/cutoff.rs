//! HW 1.0.0 battery cutoff and USB restart after checked peripheral retirement.
use opendac_board::registers::{
    CRU_BASE, GPIO_EXT_PORT_OFFSET, GPIO_SWPORT_DDR_OFFSET, GPIO2_BASE, GRF_BASE, GRF_GPIO2A_IOMUX,
    NVIC_ICER, NVIC_ISER,
};

const HOLD: u32 = 1 << 6;
const BUTTON: u32 = 1 << 5;
const GATE: u32 = CRU_BASE + 0xa0;
const PCLK_WDT: u32 = 1 << 15;
const WDT_CR: u32 = 0x4012_0000;
const WDT_IRQ: u32 = 1 << 8;
const USB_STATUS: u32 = GRF_BASE + 0xe8;

pub trait Bus {
    fn read(&self, address: u32) -> u32;
    fn write(&mut self, address: u32, value: u32);
}

#[derive(Default)]
pub enum Cutoff {
    #[default]
    Disabled,
    Pending,
    Settling(u64),
    Released,
}

fn ready(bus: &impl Bus) -> bool {
    bus.read(GPIO2_BASE + GPIO_EXT_PORT_OFFSET) & BUTTON == 0 && bus.read(USB_STATUS) & 2 == 0
}

fn inherited_hold(bus: &impl Bus) -> bool {
    bus.read(GRF_GPIO2A_IOMUX) & 0x3000 == 0
        && bus.read(GPIO2_BASE + GPIO_SWPORT_DDR_OFFSET) & HOLD != 0
        && bus.read(GPIO2_BASE) & HOLD != 0
}

fn stop_watchdog(bus: &mut impl Bus) -> bool {
    bus.write(NVIC_ICER, WDT_IRQ);
    if bus.read(NVIC_ISER) & WDT_IRQ != 0 {
        return false;
    }
    // Never touch a peripheral behind a gated clock.
    if bus.read(GATE) & PCLK_WDT == 0 {
        let control = bus.read(WDT_CR);
        if control & 1 != 0 {
            bus.write(WDT_CR, control & !1);
            if bus.read(WDT_CR) & 1 != 0 {
                return false;
            }
        }
        bus.write(GATE, PCLK_WDT << 16 | PCLK_WDT);
    }
    bus.read(GATE) & PCLK_WDT != 0
}

impl Cutoff {
    // False latches a failed prerequisite or readback in the shutdown owner.
    pub fn poll(&mut self, bus: &mut impl Bus, now_us: u64) -> bool {
        match *self {
            Self::Disabled | Self::Released => return true,
            _ if !ready(bus) => *self = Self::Pending,
            Self::Pending => {
                if !inherited_hold(bus) || !stop_watchdog(bus) {
                    return false;
                }
                *self = Self::Settling(now_us + 1_000_000);
            }
            Self::Settling(deadline) if now_us >= deadline => {
                if !inherited_hold(bus) || bus.read(GATE) & PCLK_WDT == 0 {
                    return false;
                }
                let data = bus.read(GPIO2_BASE);
                if !ready(bus) {
                    *self = Self::Pending;
                    return true;
                }
                *self = Self::Released;
                bus.write(GPIO2_BASE, data & !HOLD);
                // Execution can continue if external power sustains the CPU.
                return bus.read(GPIO2_BASE) & HOLD == 0;
            }
            Self::Settling(_) => {}
        }
        true
    }
}

/// A shutdown hold must end before a USB-powered restart can begin.
#[derive(Clone, Copy, Default)]
pub enum UsbRestart {
    #[default]
    WaitRelease,
    Released(u64),
    Holding(u64),
}

impl UsbRestart {
    pub fn poll(&mut self, bus: &impl Bus, now_us: u64) -> bool {
        if bus.read(USB_STATUS) & 2 == 0 {
            *self = Self::WaitRelease;
            return false;
        }
        let down = bus.read(GPIO2_BASE + GPIO_EXT_PORT_OFFSET) & BUTTON != 0;
        match (*self, down) {
            (Self::WaitRelease | Self::Holding(_), false) => *self = Self::Released(now_us),
            (Self::Released(since), true) if now_us - since >= 10_000 => {
                *self = Self::Holding(now_us);
            }
            (Self::Released(_), true) => *self = Self::WaitRelease,
            (Self::Holding(since), true) => return now_us - since >= 3_000_000,
            _ => {}
        }
        false
    }
}
