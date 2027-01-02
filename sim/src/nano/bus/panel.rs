//! GPIO0 open-drain bus and the OLED controller's page-addressed display RAM.

pub(super) const SDA: u32 = 1 << 24;
pub(super) const SCL: u32 = 1 << 25;
pub(super) const LINES: u32 = SDA | SCL;
const WIDTH: usize = 128;
const PAGE_COUNT: usize = 4;
const FRAME_LEN: usize = WIDTH * PAGE_COUNT;

pub(super) struct Panel {
    pub(super) frame: [u8; FRAME_LEN],
    ram: [u8; FRAME_LEN * 2],
    start: usize,
    enabled: bool,
    // OpenDAC already rotates its framebuffer for the physical mount.
    pub(super) guest_orientation: bool,
    segment_remap: bool,
    reverse_scan: bool,
    page: usize,
    column: usize,
    argument: bool,
    pub(super) active: bool,
    bit: u8,
    byte: u8,
    addressed: Option<bool>,
    control: Option<u8>,
    data_count: usize,
    ack: bool,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            frame: [0; FRAME_LEN],
            ram: [0; FRAME_LEN * 2],
            start: 0,
            enabled: false,
            guest_orientation: false,
            segment_remap: false,
            reverse_scan: false,
            page: 0,
            column: 0,
            argument: false,
            active: false,
            bit: 0,
            byte: 0,
            addressed: None,
            control: None,
            data_count: 0,
            ack: true,
        }
    }
}

impl Panel {
    pub(super) fn edge(&mut self, before: u32, after: u32) {
        let high = after & SDA != 0;
        match before ^ after {
            SDA if after & SCL != 0 => {
                if high {
                    self.stop();
                } else {
                    self.active = true;
                    self.bit = 0;
                    self.byte = 0;
                    self.addressed = None;
                    self.control = None;
                    self.data_count = 0;
                }
            }
            SCL if after & SCL != 0 && self.active => {
                if self.bit == 9 {
                    self.bit = 0;
                    self.byte = 0;
                }
                self.bit += 1;
                if self.bit <= 8 {
                    self.byte = (self.byte << 1) | u8::from(high);
                    if self.bit == 8 {
                        self.receive();
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn set_ack(&mut self, enabled: bool) {
        self.ack = enabled;
    }

    pub(super) fn sample(&self, lines: u32) -> u32 {
        if self.ack
            && self.active
            && self.bit == 9
            && self.addressed == Some(true)
            && lines & SCL != 0
        {
            lines & !SDA
        } else {
            lines
        }
    }

    fn receive(&mut self) {
        match self.addressed {
            None => {
                self.addressed = Some(self.byte == 0x78);
                return;
            }
            Some(false) => return,
            Some(true) => {}
        }
        match self.control {
            None => self.control = Some(self.byte),
            Some(0x00) => self.command(self.byte),
            Some(0x40) => {
                if self.page < PAGE_COUNT * 2 && self.column < WIDTH {
                    self.ram[self.page * WIDTH + self.column] = self.byte;
                }
                self.column = (self.column + 1) % WIDTH;
                self.data_count += 1;
            }
            _ => {}
        }
    }

    fn command(&mut self, byte: u8) {
        if core::mem::take(&mut self.argument) {
            return;
        }
        match byte {
            0x00..=0x0f => self.column = (self.column & 0xf0) | usize::from(byte),
            0x10..=0x1f => self.column = (self.column & 0x0f) | (usize::from(byte & 15) << 4),
            0x20 | 0x23 | 0x81 | 0x8d | 0xa8 | 0xd3 | 0xd5 | 0xd9 | 0xda | 0xdb => {
                self.argument = true;
            }
            0x40 | 0x60 => {
                self.start = if byte == 0x60 { FRAME_LEN } else { 0 };
                self.publish();
            }
            0xb0..=0xb7 => self.page = usize::from(byte & 7),
            0xa0 | 0xa1 if self.guest_orientation => {
                self.segment_remap = byte == 0xa1;
                self.publish();
            }
            0xc0 | 0xc8 if self.guest_orientation => {
                self.reverse_scan = byte == 0xc8;
                self.publish();
            }
            0xae => {
                self.enabled = false;
                self.frame.fill(0);
            }
            0xaf => {
                self.enabled = true;
                self.publish();
            }
            _ => {}
        }
    }

    fn stop(&mut self) {
        self.active = false;
        // A sparse refresh may end on any page. Publish at the end of
        // each data packet, including a partial packet before a preview.
        if self.data_count != 0 {
            self.publish();
        }
    }

    fn publish(&mut self) {
        if self.enabled {
            // Account for the physical panel mount and the two independent OLED axes.
            for (i, dst) in self.frame.iter_mut().enumerate() {
                let page = i / WIDTH;
                let x = i % WIDTH;
                let page = if self.reverse_scan {
                    page
                } else {
                    PAGE_COUNT - 1 - page
                };
                let x = if self.segment_remap { x } else { WIDTH - 1 - x };
                let byte = self.ram[self.start + page * WIDTH + x];
                *dst = if self.reverse_scan {
                    byte
                } else {
                    byte.reverse_bits()
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_segment_and_scan_direction() {
        let mut panel = Panel {
            guest_orientation: true,
            enabled: true,
            ..Panel::default()
        };
        panel.ram[0] = 1;
        for (cmd, index, value) in [
            (0xa1, 384, 128),
            (0xc8, 0, 1),
            (0xa0, 127, 1),
            (0xc0, 511, 128),
        ] {
            panel.command(cmd);
            assert_eq!(panel.frame[index], value);
        }
    }

    #[test]
    fn list_changes_publish_only_on_start_line_switch() {
        let mut panel = Panel {
            enabled: true,
            ..Panel::default()
        };
        for (page, command, value) in [(4, 0x60, 0x33u8), (0, 0x40, 0x81)] {
            let before = panel.frame;
            for i in 0..4 {
                panel.command(0xb0 + page + i);
                panel.control = Some(0x40);
                panel.addressed = Some(true);
                panel.byte = value;
                for _ in 0..WIDTH {
                    panel.receive();
                }
                panel.stop();
                assert_eq!(panel.frame, before);
            }
            panel.command(command);
            assert_eq!(panel.frame, [value.reverse_bits(); FRAME_LEN]);
        }
    }

    #[test]
    fn middle_page_is_visible_without_a_header_write() {
        let mut panel = Panel {
            enabled: true,
            page: 1,
            data_count: WIDTH,
            ..Panel::default()
        };
        panel.ram[WIDTH] = 1;
        panel.stop();
        assert_eq!(panel.frame[3 * WIDTH - 1], 0x80);
    }
}
