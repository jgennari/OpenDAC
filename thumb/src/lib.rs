//! Shared integer Thumb execution core and its memory and exception interface.
#![forbid(unsafe_code)]

mod cpu;
#[path = "../../src/nano_layout/mod.rs"]
pub mod nano_layout;

pub use cpu::Cpu;

pub trait Bus {
    fn cal_data(&mut self) -> Option<&mut [u8]> {
        None
    }

    fn fetch16(&mut self, address: u32) -> Result<u16, String> {
        self.read(address, 2).map(|v| v as u16)
    }

    fn read(&mut self, address: u32, size: u32) -> Result<u32, String>;
    fn write(&mut self, address: u32, size: u32, value: u32) -> Result<(), String>;

    /// Register a load-exclusive reservation with the shared monitor.
    fn exclusive_load(&mut self, _address: u32, _size: u32) {}
    /// Consume a store-exclusive reservation if it is still valid.
    fn exclusive_store(&mut self, _address: u32, _size: u32) -> bool {
        true
    }

    /// Highest pending and enabled NVIC exception, without consuming it.
    fn pending_exception(&mut self) -> Option<(u32, u8)> {
        None
    }

    fn exception_priority(&self, _exception: u32) -> u8 {
        0
    }

    fn exception_enter(&mut self, _exception: u32) {}

    fn exception_return(&mut self, _previous: u32, _next: u32) {}

    /// Enter low-power wait until a pending exception or external wake arrives.
    fn wait_for_interrupt(&mut self) {}

    /// Local SysTick `(current, reload)` when enabled and counting.
    fn systick_state(&self) -> Option<(u32, u32)> {
        None
    }

    /// Remaining cycle budget available for exact pure-loop fast-forwarding.
    fn fast_forward_budget(&self) -> u32 {
        0
    }
}
