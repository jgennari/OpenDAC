//! Cortex-M3 NVIC and system-control interrupt state for Core A.

const ISER: u32 = 0xe000_e100;
const ICER: u32 = 0xe000_e180;
const ISPR: u32 = 0xe000_e200;
const ICPR: u32 = 0xe000_e280;
const IABR: u32 = 0xe000_e300;
const STIR: u32 = 0xe000_ef00;
const ICTR: u32 = 0xe000_e004;
const ICSR: u32 = 0xe000_ed04;
const IPR: u32 = 0xe000_e400;
const PRIORITIES: usize = 240;

pub(super) const DMAC1_IRQ: u32 = 6;

pub(super) struct Nvic {
    enabled: u32,
    pub(super) systick: bool,
    pending: u32,
    active: u32,
    priority: [u8; PRIORITIES],
    active_exception: u32,
}

impl Default for Nvic {
    fn default() -> Self {
        Self {
            enabled: 0,
            systick: false,
            pending: 0,
            active: 0,
            priority: [0; PRIORITIES],
            active_exception: 0,
        }
    }
}

impl Nvic {
    pub(super) fn read(&self, address: u32) -> Option<u32> {
        if address == ICTR {
            return Some(0); // One 32-bit NVIC bank on this core model.
        }
        if address == ICSR {
            let mut value = self.active_exception & 0x1ff;
            if self.active_exception == 0 {
                value |= 1 << 11; // RETTOBASE
            }
            if let Some((exception, _)) = self.best_pending() {
                value |= (1 << 22) | ((exception & 0x1ff) << 12);
            }
            return Some(value);
        }
        if (ISER..ISER + 0x20).contains(&address) && address & 3 == 0 {
            let bank = (address - ISER) / 4;
            return Some(if bank == 0 { self.enabled } else { 0 });
        }
        if (ICER..ICER + 0x20).contains(&address) && address & 3 == 0 {
            let bank = (address - ICER) / 4;
            return Some(if bank == 0 { self.enabled } else { 0 });
        }
        if (ISPR..ISPR + 0x20).contains(&address) && address & 3 == 0 {
            let bank = (address - ISPR) / 4;
            return Some(if bank == 0 { self.pending } else { 0 });
        }
        if (ICPR..ICPR + 0x20).contains(&address) && address & 3 == 0 {
            let bank = (address - ICPR) / 4;
            return Some(if bank == 0 { self.pending } else { 0 });
        }
        if (IABR..IABR + 0x20).contains(&address) && address & 3 == 0 {
            let bank = (address - IABR) / 4;
            return Some(if bank == 0 { self.active } else { 0 });
        }
        if address == STIR {
            return Some(0);
        }
        if (IPR..IPR + 0x100).contains(&address) && address & 3 == 0 {
            let first = (address - IPR) as usize;
            let mut word = 0u32;
            for (shift, index) in (0..4).enumerate() {
                let value = first
                    .checked_add(index)
                    .and_then(|index| self.priority.get(index))
                    .copied()
                    .unwrap_or(0);
                word |= u32::from(value) << (shift * 8);
            }
            return Some(word);
        }
        None
    }

    pub(super) fn write(&mut self, address: u32, value: u32) -> bool {
        if (ISER..ISER + 0x20).contains(&address) && address & 3 == 0 {
            let bank = (address - ISER) / 4;
            if bank == 0 {
                self.enabled |= value;
            }
            return true;
        }
        if (ICER..ICER + 0x20).contains(&address) && address & 3 == 0 {
            let bank = (address - ICER) / 4;
            if bank == 0 {
                self.enabled &= !value;
            }
            return true;
        }
        if (ISPR..ISPR + 0x20).contains(&address) && address & 3 == 0 {
            let bank = (address - ISPR) / 4;
            if bank == 0 {
                self.pending |= value;
            }
            return true;
        }
        if (ICPR..ICPR + 0x20).contains(&address) && address & 3 == 0 {
            let bank = (address - ICPR) / 4;
            if bank == 0 {
                self.pending &= !value;
            }
            return true;
        }
        if (IABR..IABR + 0x20).contains(&address) {
            return true;
        }
        if address == STIR {
            let irq = value & 0x1ff;
            if irq < 32 {
                self.pending |= 1 << irq;
            }
            return true;
        }
        if (IPR..IPR + 0x100).contains(&address) && address & 3 == 0 {
            let first = (address - IPR) as usize;
            for (shift, byte) in value.to_le_bytes().into_iter().enumerate() {
                if let Some(slot) = self.priority.get_mut(first + shift) {
                    *slot = byte;
                }
            }
            return true;
        }
        if address == ICTR {
            return true;
        }
        false
    }

    /// Latch a level-triggered external interrupt while it is not active.
    pub(super) fn latch_line(&mut self, irq: u32, asserted: bool) {
        if irq >= 32 {
            return;
        }
        let mask = 1 << irq;
        if asserted && self.active & mask == 0 {
            self.pending |= mask;
        }
    }

    pub(super) fn active_exception(&self) -> u32 {
        self.active_exception
    }

    pub(super) fn best_pending(&self) -> Option<(u32, u8)> {
        if self.systick && self.active_exception != 15 {
            return Some((15, 0));
        }
        let available = self.pending & self.enabled & !self.active;
        if available == 0 {
            return None;
        }
        let mut best: Option<(u32, u8)> = None;
        for irq in 0..32u32 {
            if available & (1 << irq) == 0 {
                continue;
            }
            let priority = self.priority[irq as usize];
            if best.is_none_or(|(_, current)| priority < current) {
                best = Some((16 + irq, priority));
            }
        }
        best
    }

    pub(super) fn enter(&mut self, exception: u32) {
        self.active_exception = exception;
        if exception == 15 {
            self.systick = false;
        }
        if exception >= 16 {
            let mask = 1 << (exception - 16);
            self.pending &= !mask;
            self.active |= mask;
        }
    }

    pub(super) fn exit(&mut self, previous: u32, next: u32) {
        self.active_exception = next;
        if previous >= 16 && previous != next {
            self.active &= !(1 << (previous - 16));
        }
    }

    pub(super) fn priority(&self, exception: u32) -> u8 {
        if exception >= 16 {
            let index = (exception - 16) as usize;
            return self.priority.get(index).copied().unwrap_or(0);
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IRQ6: u32 = 1 << DMAC1_IRQ;

    #[test]
    fn enable_pending_active_and_level_repend() {
        let mut nvic = Nvic::default();
        assert_eq!(nvic.read(ICTR), Some(0));
        assert_eq!(nvic.best_pending(), None);

        assert!(nvic.write(ISER, IRQ6));
        assert_eq!(nvic.read(ISER), Some(IRQ6));
        assert!(nvic.write(ISPR, IRQ6));
        assert_eq!(nvic.read(ISPR), Some(IRQ6));
        assert_eq!(nvic.best_pending(), Some((22, 0)));
        assert!(nvic.read(ICSR).unwrap() & (1 << 22) != 0);
        assert_eq!(nvic.read(ICSR).unwrap() >> 12 & 0x1ff, 22);

        // Entry consumes pending and marks the interrupt active.
        nvic.write(ICPR, IRQ6); // no-op after clearing? re-latch via line below
        assert_eq!(nvic.read(ISPR), Some(0));
        nvic.latch_line(DMAC1_IRQ, true);
        assert_eq!(nvic.read(ISPR), Some(IRQ6));
        nvic.enter(22);
        assert_eq!(nvic.read(ISPR), Some(0));
        assert_eq!(nvic.read(IABR), Some(IRQ6));
        assert_eq!(nvic.best_pending(), None);
        assert_eq!(nvic.read(ICSR).unwrap() & 0x1ff, 22);
        assert_eq!(nvic.read(ISER + 4), Some(0));

        // A level still asserted while active does not pend until return.
        nvic.latch_line(DMAC1_IRQ, true);
        assert_eq!(nvic.read(ISPR), Some(0));
        nvic.exit(22, 0);
        assert_eq!(nvic.read(IABR), Some(0));
        assert_eq!(nvic.read(ICSR).unwrap() & 0x1ff, 0);
        nvic.latch_line(DMAC1_IRQ, true);
        assert_eq!(nvic.read(ISPR), Some(IRQ6));

        // Clear-pending re-latches an asserted level; masking the line clears.
        nvic.write(ICPR, IRQ6);
        nvic.latch_line(DMAC1_IRQ, true);
        assert_eq!(nvic.read(ISPR), Some(IRQ6));
        nvic.write(ICER, IRQ6);
        assert_eq!(nvic.read(ISER), Some(0));
        assert_eq!(nvic.best_pending(), None);
        nvic.write(ICPR, IRQ6);
        nvic.latch_line(DMAC1_IRQ, false);
        assert_eq!(nvic.read(ISPR), Some(0));

        // Software trigger through STIR follows the same pending/enable gate.
        nvic.write(ISER, IRQ6);
        nvic.write(ISER + 4, u32::MAX);
        nvic.write(STIR, 6);
        assert_eq!(nvic.read(ISPR), Some(IRQ6));
        nvic.write(ISPR + 4, u32::MAX);
        assert_eq!(nvic.read(ISPR), Some(IRQ6));
    }

    #[test]
    fn priorities_order_pending_interrupts_and_expose_ipr() {
        let mut nvic = Nvic::default();
        // IRQ 6 byte is in IPR word 1, byte 2.
        let word = 0xe000_e404; // IRQ 6 priority byte is in IPR word 1, byte 2.
        assert!(nvic.write(word, 0x0080_0000));
        assert_eq!(nvic.read(word), Some(0x0080_0000));
        assert_eq!(nvic.priority(22), 0x80);
        // Software priorities are byte reads/writes in group order.
        let word1 = 0xe000_e400;
        nvic.write(word1, 0x0000_4020); // IRQ 1 = 0x40, IRQ 0 = 0x20
        assert_eq!(nvic.priority(16), 0x20);
        assert_eq!(nvic.priority(17), 0x40);
        nvic.write(ISER, 0x43);
        nvic.write(ISPR, 0x43);
        // IRQ0 has the numerically lowest (highest urgency) priority.
        assert_eq!(nvic.best_pending(), Some((16, 0x20)));
        assert_eq!(nvic.read(word), Some(0x0080_0000));
    }
}
