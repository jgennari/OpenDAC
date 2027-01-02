mod peq;
use super::{Directory, NOTES, Page, Tool, Transport, Ui, nearest_note};
use super::{HomeItem, LiveTool, SETTINGS, UsbDacCause, UsbMode, UsbStatus};
use crate::signal::Signal;
use crate::signal::{BENCH_DURATION_MS, bench_stage_label};
pub use peq::EqSnapshot;

mod battery;
pub(super) use battery::badge_changed as battery_badge_changed;
mod font;
mod reading;
pub use reading::ReadFeedback;
mod settings_overlay;
pub use settings_overlay::SettingsSnapshot;
mod study;
mod wheel_hold;
use study::*;
pub use wheel_hold::{WheelStage, draw_wheel_hold, draw_wheel_hold_serviced};

use font::{glyph, music_character};

const WIDTH: usize = 128;
const HEIGHT: usize = 32;
const STRIDE: usize = WIDTH / 8;
const FOOTER_Y: usize = 25;
const MARGIN: usize = 2;
const RIGHT: usize = WIDTH - MARGIN;

/// A packed 128 × 32 monochrome framebuffer.
#[derive(Clone, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct Framebuffer {
    bytes: [u8; STRIDE * HEIGHT],
}

impl Default for Framebuffer {
    fn default() -> Self {
        Self {
            bytes: [0; STRIDE * HEIGHT],
        }
    }
}

impl Framebuffer {
    /// True when the preceding display update cleared every pixel.
    pub fn is_blank(&self) -> bool {
        self.bytes.iter().all(|&byte| byte == 0)
    }

    /// Bit zero represents the top eight rows of the upright panel.
    pub fn changed_pages(&self, previous: &Self) -> u8 {
        let mut changed = 0;
        for (page, (a, b)) in self
            .bytes
            .chunks_exact(128)
            .zip(previous.bytes.chunks_exact(128))
            .enumerate()
        {
            if a != b {
                changed |= 1 << page;
            }
        }
        changed
    }

    /// Diagnostic screen shared by the standalone startup and desktop preview.
    pub fn hello() -> Self {
        let mut frame = Self::default();
        frame.text(23, 2, b"OPENDAC", 2, true);
        for (i, half) in [1, 3, 6, 4, 2].into_iter().enumerate() {
            for x in [2 + i * 4, 124 - i * 4] {
                frame.fill(x, 9 - half, 2, half * 2, true);
            }
        }
        frame.fill(2, 19, 124, 1, true);
        frame.text(2, 23, b"HELLO, JOEY.", 1, true);
        frame.right_text(23, b"V0.0.1");
        frame
    }

    /// Show the actual bytes even if the chip differs from our expectation.
    pub fn dac_id(bytes: [u8; 3]) -> Self {
        let mut frame = Self::default();
        frame.text(2, 0, b"DAC ID", 1, true);
        frame.right_text(0, b"0X33");
        for (i, byte) in bytes.into_iter().enumerate() {
            let digits = [byte >> 4, byte & 15].map(|n| b"0123456789ABCDEF"[n as usize]);
            frame.text(10 + 42 * i, 9, &digits, 2, true);
        }
        let matched = bytes[0] == 0x43 && bytes[1] == 0x13 && bytes[2] >> 4 == 1;
        frame.text(
            2,
            25,
            if matched { b"CS43131" } else { b"OTHER ID" },
            1,
            true,
        );
        frame.right_text(25, b"SILENT");
        frame
    }

    /// Raw CS43131 register bytes in bus order. Avoid inferring analog silence.
    pub fn dac_state(bytes: [u8; 4]) -> Self {
        Self::hex_columns([b"PWR", b"B  ", b"A  ", b"CTL"], bytes)
    }

    /// Sticky ASP events before, at start, during and after TX.
    pub fn rx_status(bytes: [u8; 4]) -> Self {
        Self::hex_columns([b"PRE", b"ON ", b"RUN", b"END"], bytes)
    }

    fn hex_columns(labels: [&[u8; 3]; 4], bytes: [u8; 4]) -> Self {
        let mut frame = Self::default();
        for (i, label) in labels.into_iter().enumerate() {
            let x = 3 + i * 32;
            frame.text(x, 2, label, 1, true);
            let digits = [bytes[i] >> 4, bytes[i] & 15].map(|n| b"0123456789ABCDEF"[n as usize]);
            frame.text(x, 14, &digits, 2, true);
        }
        frame
    }

    /// Raw load registers, high byte first within each pair.
    pub fn load_result([dl, dh, al, ah]: [u8; 4]) -> Self {
        let mut frame = Self::default();
        frame.text(2, 0, b"LOAD A", 1, true);
        frame.right_text(0, b"DC   AC");
        for (x, byte) in [(2, dh), (26, dl), (70, ah), (94, al)] {
            let digits = [byte >> 4, byte & 15].map(|n| b"0123456789ABCDEF"[n as usize]);
            frame.text(x, 12, &digits, 2, true);
        }
        frame
    }

    /// Diagnostic status after the wake pins have been released.
    pub fn ack_status(status: u8) -> Self {
        let mut frame = Self::default();
        if status >= 0xc0 || (0x90..=0x93).contains(&status) {
            let late = status < 0xc0;
            frame.text(
                2,
                0,
                if late {
                    b"JACK AFTER DC"
                } else {
                    b"JACK  RCO / XTAL X2"
                },
                1,
                true,
            );
            for i in 0..if late { 1 } else { 3 } {
                let shift = if late { 0 } else { 4 - 2 * i };
                let high = ((status >> shift) & 3) * 2;
                frame.text(5 + i * 42, 12, &[b'0' + high, b'0'], 2, true);
            }
            return frame;
        }
        let label: &[u8] = match status {
            0 => b"ACK",
            1 => b"NACK",
            2 => b"PIN STATE",
            3 => b"BUS LOW",
            4 => b"SCL TIME",
            5 => b"RELEASE",
            6 => b"CONFLICT",
            7 => b"PIN GUARD",
            8 => b"PIN LEVEL",
            9 => b"RESTORE",
            10 => b"OTHER ID",
            11 => b"BASELINE",
            12 => b"READBACK",
            13 => b"LOAD GUARD",
            14 => b"JACK CFG",
            15 => b"XTAL FAIL",
            16 => b"LOAD START",
            17 => b"DC FAIL",
            18 => b"DC RANGE",
            19 => b"AC FAIL",
            20 => b"LOAD OFF",
            21 => b"PWR CHANGE",
            22 => b"ASP GUARD",
            23 => b"ASP FORMAT",
            24 => b"MUTE CHECK",
            25 => b"ASP POWER",
            26 => b"ASP OFF",
            30 => b"TX CLOCK",
            31 => b"TX PINS",
            32 => b"TX BUSY",
            33 => b"TX CONFIG",
            34 => b"TX STALL",
            35 => b"TX EMPTY",
            36 => b"TX RESTORE",
            _ => b"UNKNOWN",
        };
        frame.text(2, 0, b"I2C  0X33", 1, true);
        frame.right_text(0, b"STATUS");
        frame.text(2, 9, label, 2, true);
        frame.text(2, 25, b"DAC PROBE", 1, true);
        frame
    }

    /// Internal TX timing. No external clock or audio is measured here.
    pub fn tx_proof(status: u8, ticks: u32) -> Self {
        let mut frame = Self::default();
        frame.text(2, 0, b"I2S1 TX", 1, true);
        frame.right_text(0, b"INTERNAL");
        let mut buf = [0; 10];
        let label: &[u8] = match status {
            0 => decimal(ticks, &mut buf),
            1 => b"CLOCK",
            2 => b"PIN MUX",
            3 => b"BUSY",
            4 => b"CONFIG",
            5 => b"STALL",
            6 => b"UNDERRUN",
            7 => b"RATE",
            8 => b"RESTORE",
            _ => b"UNKNOWN",
        };
        frame.text(2, 9, label, 2, true);
        frame.text(
            2,
            25,
            if status == 0 {
                b"CYCLES / 512 FRAMES"
            } else {
                b"TX CHECK FAILED"
            },
            1,
            true,
        );
        frame
    }

    /// Four rows of four hexadecimal words, read left to right.
    pub fn register_snapshot(words: [u16; 16]) -> Self {
        let mut frame = Self::default();
        for (i, word) in words.iter().enumerate() {
            let mut digits = [0; 4];
            for (j, digit) in digits.iter_mut().enumerate() {
                *digit = b"0123456789ABCDEF"[usize::from((word >> (12 - 4 * j)) & 15)];
            }
            frame.text(4 + i % 4 * 32, i / 4 * 8, &digits, 1, true);
        }
        frame
    }

    /// Silent benchmark result, with a checksum over all four stereo blocks.
    pub fn pcm_bench(cycles: Option<u32>, hash: u32) -> Self {
        let mut frame = Self::default();
        frame.text(2, 0, b"PCM 1KHZ   480 FRAMES", 1, true);
        frame.text(2, 12, b"MAX", 1, true);
        let mut buf = [0; 10];
        let value = match cycles {
            Some(n) => decimal(n, &mut buf),
            None => b"OVERFLOW",
        };
        frame.text(26, 12, value, 1, true);
        frame.right_text(12, b"CYCLES");
        let mut hex = [0; 8];
        for (i, c) in hex.iter_mut().enumerate() {
            *c = b"0123456789ABCDEF"[((hash >> (28 - i * 4)) & 15) as usize];
        }
        frame.text(2, 24, b"HASH", 1, true);
        frame.text(32, 24, &hex, 1, true);
        frame.right_text(24, b"SILENT");
        frame
    }

    /// Show the local Stop action while the Nano is streaming PCM.
    pub fn playing(&mut self, test: bool) {
        if test {
            self.fill(0, 9, WIDTH, HEIGHT - 9, false);
            self.text(MARGIN, 10, b"PLAYING", 2, true);
        }
        self.fill(0, FOOTER_Y - 1, WIDTH, HEIGHT - FOOTER_Y + 1, false);
        self.icon(MARGIN, FOOTER_Y, 4, &PLAY);
        self.text(MARGIN + 8, FOOTER_Y, b"STOP", 1, true);
    }

    /// Overlay a latched rocker failure on the next visible menu redraw.
    pub fn rocker_fault(&mut self) {
        self.fill(104, 0, 24, 8, false);
        self.text(104, 0, b"ADC!", 1, true);
    }

    /// Raw ADC1 count or last control byte on timeout, plus GPIO2 levels.
    pub fn input_probe(&mut self, sample: Result<u16, u8>, pins: u16) {
        self.bytes.fill(0);
        let mut buf = [0; 5];
        match sample {
            Ok(value) => {
                self.text(2, 0, b"ADC1", 2, true);
                self.text(64, 0, decimal(value.into(), &mut buf), 2, true);
            }
            Err(control) => {
                self.text(2, 0, b"TIMEOUT", 2, true);
                self.text(2, 16, b"CTRL", 1, true);
                self.text(32, 16, decimal(control.into(), &mut buf), 1, true);
            }
        }
        let mut hex = [0; 4];
        for (i, c) in hex.iter_mut().enumerate() {
            *c = b"0123456789ABCDEF"[usize::from((pins >> (12 - i * 4)) & 15)];
        }
        self.text(2, 25, b"GPIO2", 1, true);
        self.text(37, 25, &hex, 1, true);
        self.text(74, 25, b"PLAY", 1, true);
        self.text(106, 25, if pins & 2 == 0 { b"0" } else { b"1" }, 1, true);
    }

    /// Rotate the packed pixels in place for a panel mounted upside down.
    pub fn rotate_180(&mut self) {
        self.bytes.reverse();
        for byte in &mut self.bytes {
            *byte = byte.reverse_bits();
        }
    }

    /// Read a pixel from the top-left origin. Coordinates outside the display are dark.
    pub fn pixel(&self, x: usize, y: usize) -> bool {
        x < WIDTH && y < HEIGHT && self.bytes[y * STRIDE + x / 8] & (0x80 >> (x % 8)) != 0
    }

    pub(crate) fn set(&mut self, x: usize, y: usize, lit: bool) {
        if x >= WIDTH || y >= HEIGHT {
            return;
        }
        let byte = &mut self.bytes[y * STRIDE + x / 8];
        let mask = 0x80 >> (x % 8);
        if lit {
            *byte |= mask;
        } else {
            *byte &= !mask;
        }
    }

    fn fill(&mut self, x: usize, y: usize, width: usize, height: usize, lit: bool) {
        // Fill a byte at a time. A full Now Playing progress bar must
        // leave time to rearm the polled audio DMA between service calls.
        let end = (x + width).min(WIDTH);
        let mut column = x;
        while column < end {
            let count = (8 - column % 8).min(end - column);
            let mask = (0xffu8 << (8 - count)) >> (column % 8);
            for row in y..(y + height).min(HEIGHT) {
                let byte = &mut self.bytes[row * STRIDE + column / 8];
                if lit {
                    *byte |= mask;
                } else {
                    *byte &= !mask;
                }
            }
            column += count;
        }
    }

    pub(crate) fn text(
        &mut self,
        mut x: usize,
        y: usize,
        label: &[u8],
        scale: usize,
        lit: bool,
    ) -> usize {
        for &character in label {
            if character != b' ' {
                for (column, &bits) in glyph(character).iter().enumerate() {
                    for row in 0..7 {
                        if bits & (1 << row) != 0 {
                            self.fill(x + column * scale, y + row * scale, scale, scale, lit);
                        }
                    }
                }
            }
            x += advance(character, scale);
        }
        x
    }

    fn right_text(&mut self, y: usize, label: &[u8]) {
        self.text(RIGHT - text_width(label, 1), y, label, 1, true);
    }

    fn header_value(&mut self, right: usize, label: &[u8]) {
        self.text(right - text_width(label, 1), 0, label, 1, true);
    }

    fn icon(&mut self, x: usize, y: usize, width: usize, rows: &[u16]) {
        for (row, &bits) in rows.iter().enumerate() {
            for column in 0..width {
                if bits & (1 << (width - 1 - column)) != 0 {
                    self.set(x + column, y + row, true);
                }
            }
        }
    }
}

impl Ui {
    /// Draw the badge and return the exclusive right edge for header content.
    fn header_right(&self, frame: &mut Framebuffer) -> usize {
        if let Some(state) = self.battery {
            battery::badge(frame, state);
            battery::BADGE_X - 3
        } else {
            RIGHT
        }
    }
}

const EXTERNAL_SCREENS: bool = cfg!(all(target_os = "none", feature = "playback-screens"));
fn external_screen(ui: &Ui) -> bool {
    EXTERNAL_SCREENS
        && matches!(
            ui.page,
            Page::Equalizer
                | Page::Settings
                | Page::DisplaySettings
                | Page::EditWheelPosition
                | Page::EditSetting
        )
}

pub(super) fn render(ui: &Ui, frame: &mut Framebuffer) {
    frame.bytes.fill(0);
    if ui.asleep {
        return;
    }

    if external_screen(ui) {
        header(frame, b"SCREEN UNAVAILABLE");
        frame.text(MARGIN, 12, b"PRESS BACK", 1, true);
        return;
    }
    let tool = ui.tool();
    match ui.page {
        Page::Home => home(frame, ui),
        Page::Equalizer if !EXTERNAL_SCREENS => peq::render(frame, ui, &mut || {}),
        Page::Equalizer => unreachable!(),
        Page::Tools => tool_card(frame, ui),
        Page::Settings | Page::DisplaySettings | Page::EditWheelPosition | Page::EditSetting => {
            if !EXTERNAL_SCREENS {
                settings(frame, ui, &mut || {})
            }
        }
        Page::Tool(Tool::Usb) | Page::UsbStatus => usb(frame, ui),
        Page::Tool(Tool::Notes) => {
            header(frame, b"NOTES");
            notes(frame, ui);
            let right = ui.header_right(frame);
            active_tone(frame, ui.hz, true, right);
        }
        Page::Tool(Tool::Tone) => sine_tone(frame, ui),
        Page::TuneWave => {
            header(frame, ui.choice().map_or(tool.title(), |(name, _)| name));
            tone(frame, ui);
        }
        Page::Tool(Tool::Bench) => bench(frame, ui),
        Page::Tool(Tool::Music) if ui.music.standalone.is_some() => music(frame, ui, ""),
        Page::Tool(Tool::Music) if ui.nano => {
            notice(frame, ui, (b"SD CARD", b""), b"SD OFFLINE", b"", Icon::Sd);
        }
        Page::Tool(Tool::Music) => {
            ui.header_right(frame);
            header(frame, Tool::Music.title());
            frame.text(MARGIN, 12, b"NO LIBRARY", 1, true);
        }
        Page::Tool(Tool::Screen) => unreachable!(),
        Page::Tool(_) => {
            let title = tool.title();
            let title = if tool == Tool::Waveform && ui.battery.is_some() {
                b"WAVE"
            } else if tool == Tool::Stereo {
                b"STEREO"
            } else {
                title
            };
            header(frame, title);
            details(frame, ui);
            let (name, _) = ui.choice().unwrap();
            frame.text(MARGIN, 10, name, 2, true);
            // Detail screens also have a right-aligned value.
            let x = if ui.battery.is_some() {
                MARGIN + text_width(title, 1) + 4
            } else {
                54
            };
            dots(frame, ui.options().len(), ui.choices[tool as usize], x, 4);
            footer(
                frame,
                ui,
                if tool == Tool::Waveform {
                    b"CLICK TUNE"
                } else if ui.live_tool == LiveTool::Idle {
                    b"CLICK DONE"
                } else {
                    b""
                },
            );
        }
    }

    if let Some(success) = ui.feedback {
        let message: &[u8] = if success { b"WAV SAVED" } else { b"WAV FAILED" };
        frame.fill(0, FOOTER_Y - 1, WIDTH, HEIGHT - FOOTER_Y + 1, true);
        let x = (WIDTH - text_width(message, 1)) / 2;
        frame.text(x, FOOTER_Y, message, 1, false);
    }
}

fn bench(frame: &mut Framebuffer, ui: &Ui) {
    header(frame, b"BENCH TEST");
    let right = ui.header_right(frame);
    let Some(elapsed) = ui.bench_elapsed else {
        frame.header_value(right, b"30 SEC");
        frame.text(MARGIN, 10, b"READY", 2, true);
        footer(frame, ui, b"BACK");
        return;
    };

    let mut buffer = [0; 2];
    let seconds = decimal(elapsed / 1000, &mut buffer);
    let x = right - text_width(b"/30S", 1) - 1 - text_width(seconds, 1);
    frame.text(x, 0, seconds, 1, true);
    frame.header_value(right, b"/30S");
    let action: &[u8] = if let Some(label) = bench_stage_label(elapsed) {
        frame.text(MARGIN, 10, label, 2, true);
        b"STOP"
    } else {
        frame.text(MARGIN, 10, b"COMPLETE", 2, true);
        b"REPLAY"
    };
    if ui.live_tool == LiveTool::Idle {
        frame.icon(RIGHT - text_width(action, 1) - 7, FOOTER_Y, 4, &PLAY);
        frame.right_text(FOOTER_Y, action);
    } else {
        live_status(frame, ui);
        if live_volume(frame, ui) {
            return;
        }
    }
    let width = 61;
    frame.fill(MARGIN, 26, width, 5, true);
    frame.fill(MARGIN + 1, 27, width - 2, 3, false);
    let progress = elapsed as usize * (width - 2) / BENCH_DURATION_MS as usize;
    frame.fill(MARGIN + 1, 27, progress, 3, true);
}

fn header(frame: &mut Framebuffer, title: &[u8]) {
    frame.text(MARGIN, 0, title, 1, true);
    frame.bytes[8 * STRIDE..9 * STRIDE].fill(0xff);
}

fn active_tone(frame: &mut Framebuffer, hz: u32, with_label: bool, right: usize) {
    let mut buffer = [0; 5];
    let digits = decimal(hz, &mut buffer);
    let x = right - text_width(digits, 1) - 16;
    if with_label {
        frame.text(x - 28, 0, b"TONE", 1, true);
    }
    frame.text(x, 0, digits, 1, true);
    frame.text(right - 11, 0, b"Hz", 1, true);
}

fn details(frame: &mut Framebuffer, ui: &Ui) {
    let right = ui.header_right(frame);
    match ui.tool() {
        Tool::Noise => frame.header_value(right, b"2 SEC"),
        Tool::Sweep => frame.header_value(right, b"20-20K 10S"),
        Tool::Stereo if !ui.nano => frame.header_value(right, b"1K 2S"),
        Tool::Stereo => frame.header_value(right, b"1K Hz"),
        _ => active_tone(frame, ui.hz, false, right),
    }
}

fn home(frame: &mut Framebuffer, ui: &Ui) {
    home_serviced(frame, ui, &mut || {});
}
fn home_serviced(frame: &mut Framebuffer, ui: &Ui, service: &mut dyn FnMut()) {
    let (title, subtitle, icon) = home_labels(ui);
    if let Some(battery) = ui.battery {
        battery::home_heading(frame, ui, battery, service);
        card_body(frame, ui, (title, subtitle), icon, "", service);
        return;
    }
    serviced_card(
        frame,
        ui,
        (b"OPENDAC", (ui.home_index, ui.home_len())),
        (title, subtitle),
        icon,
        (None, ""),
        service,
    );
}

fn home_labels(ui: &Ui) -> (&'static [u8], &[u8], Icon) {
    match ui.home_item() {
        HomeItem::Player => (b"PLAYER", player_subtitle(ui), Icon::Note),
        HomeItem::Tools => (b"TOOLS", b"TEST SIGNALS", Icon::Wave),
        HomeItem::Usb => (b"USB", b"CONNECT HOST", Icon::Usb),
        HomeItem::Settings => (b"SETTINGS", b"PREFERENCES", Icon::Sliders),
    }
}

impl SettingsSnapshot {
    /// Capture an awake Settings card or editor. Equalizer and the other
    /// screens have separate renderers. All input is copied before return.
    pub fn capture(ui: &Ui) -> Option<Self> {
        use settings_overlay::*;

        if ui.asleep {
            return None;
        }
        let page = match ui.page {
            Page::Settings => SETTINGS_CARD,
            Page::DisplaySettings => DISPLAY_CARD,
            Page::EditWheelPosition => WHEEL_EDITOR,
            Page::EditSetting if ui.setting < 2 => TIMER_EDITOR,
            Page::EditSetting => VALUE_EDITOR,
            _ => return None,
        };
        let (item, value, name) = settings_label_state(ui);
        let mut eq_name = [0; 32];
        eq_name[..name.len()].copy_from_slice(name);
        let badge = match ui.battery {
            None => 0,
            Some(battery) if battery.supply != crate::battery::Supply::Battery => 1,
            Some(battery) => battery.level.map_or(2, |bars| bars + 3),
        };
        let hold_step = ui.hold_preview_step();
        let hold_action = if matches!(page, TIMER_EDITOR | VALUE_EDITOR | WHEEL_EDITOR) {
            HOLD_CANCEL
        } else if ui.hold_stops_activity() {
            HOLD_STOP
        } else {
            HOLD_BACK
        };
        let (selected, count) = if page == DISPLAY_CARD {
            (0, 1)
        } else {
            (ui.setting as u8, ui.settings_len() as u8)
        };
        Some(Self {
            marquee_step: ui.nav_scroll_step(),
            eq_name,
            eq_name_len: name.len() as u8,
            page,
            item,
            selected,
            count,
            value,
            committed: ui.setting_value() as u8,
            badge,
            nano: u8::from(ui.nano),
            hold_step,
            hold_action,
            reserved: 0,
        })
    }
}

fn settings_label_state(ui: &Ui) -> (u8, u8, &[u8]) {
    use settings_overlay::*;

    if matches!(ui.page, Page::DisplaySettings | Page::EditWheelPosition) {
        let right = if ui.page == Page::EditWheelPosition {
            ui.setting_edit != 0
        } else {
            ui.wheel_right
        };
        return (WHEEL, u8::from(right), b"");
    }
    if ui.setting == ui.display_setting() {
        return (DISPLAY, 0, b"");
    }
    if ui.peq.available && ui.setting == super::EQUALIZER_SETTING {
        let name = if ui.peq.enabled {
            peq::trimmed(&ui.peq.active.name)
        } else {
            b""
        };
        return (EQUALIZER, u8::from(ui.peq.enabled), name);
    }
    if ui.setting == ui.rebuild_library_setting() {
        return (REBUILD, u8::from(ui.rebuild_accepted), b"");
    }
    let index = if ui.page == Page::EditSetting {
        ui.setting_edit
    } else {
        ui.setting_value()
    };
    (ui.setting as u8, index as u8, b"")
}

fn settings_labels<'a>(ui: &'a Ui, buffer: &'a mut [u8]) -> (&'static [u8], &'a [u8], Icon) {
    let (item, value, name) = settings_label_state(ui);
    settings_overlay::labels(item, value, name, buffer)
}

fn invert_list_row(frame: &mut Framebuffer, y: usize, service: &mut dyn FnMut()) {
    for j in y..y + 9 {
        for byte in &mut frame.bytes[j * STRIDE..(j + 1) * STRIDE] {
            *byte = !*byte;
        }
        if j == y || j == y + 8 {
            frame.set(0, j, false);
            frame.set(127, j, false);
        }
        service();
    }
}

fn timer_choices(frame: &mut Framebuffer, ui: &Ui, service: &mut dyn FnMut()) {
    let (title, values) = SETTINGS[ui.setting];
    let cursor = ui.setting_edit;
    serviced_heading(
        frame,
        ui,
        (title, b""),
        None,
        Some((cursor, values.len())),
        None,
        service,
    );
    settings_overlay::timer_rows(frame, values, cursor, ui.setting_value(), service);
}

fn settings(frame: &mut Framebuffer, ui: &Ui, service: &mut dyn FnMut()) {
    let mut buffer = [0; 4];
    let (title, subtitle, icon) = settings_labels(ui, &mut buffer);
    if ui.page == Page::Settings || ui.page == Page::DisplaySettings {
        serviced_card(
            frame,
            ui,
            if ui.page == Page::DisplaySettings {
                (b"DISPLAY", (0, 1))
            } else {
                (b"SETTINGS", (ui.setting, ui.settings_len()))
            },
            (title, subtitle),
            icon,
            (None, ""),
            service,
        );
    } else if ui.setting < 2 {
        timer_choices(frame, ui, service);
    } else {
        study::serviced_notice(
            frame,
            ui,
            (title, b"EDIT"),
            subtitle,
            b"",
            Icon::Sliders,
            service,
        );
    }
}

fn player_subtitle(ui: &Ui) -> &'static [u8] {
    if ui.nano && ui.music.standalone.is_none() {
        b"SD OFFLINE"
    } else {
        b"BROWSE LIBRARY"
    }
}

fn note_name(index: usize, buffer: &mut [u8; 3]) -> &[u8] {
    let midi = index + 21;
    // Fixed-width names avoid twelve slice pointers and lengths in low RX.
    const NAMES: [[u8; 2]; 12] = [
        *b"C ", *b"C#", *b"D ", *b"D#", *b"E ", *b"F ", *b"F#", *b"G ", *b"G#", *b"A ", *b"A#",
        *b"B ",
    ];
    let name = NAMES[midi % 12];
    let len = if name[1] == b'#' { 2 } else { 1 };
    buffer[..2].copy_from_slice(&name);
    buffer[len] = b'0' + (midi / 12 - 1) as u8;
    &buffer[..len + 1]
}

fn tool_labels<'a>(ui: &Ui, caption: &'a mut [u8; 24]) -> (&'static [u8], &'a [u8], Icon) {
    let tool = ui.tool();
    let mut note = [0; 3];
    let (label, icon): (&[u8], Icon) = match tool {
        Tool::Tone => (b"", Icon::Wave),
        Tool::Notes => (note_name(nearest_note(ui.hz), &mut note), Icon::Note),
        Tool::Waveform | Tool::Noise | Tool::Sweep => (ui.choice().unwrap().0, Icon::Wave),
        Tool::Stereo => (ui.choice().unwrap().0, Icon::Volume),
        Tool::Bench => (b"30 SEC", Icon::Sliders),
        Tool::Music | Tool::Screen | Tool::Usb => unreachable!(),
    };
    let subtitle =
        if tool == Tool::Tone || (!ui.nano && matches!(tool, Tool::Waveform | Tool::Notes)) {
            let mut buffer = [0; 5];
            let digits = decimal(ui.hz, &mut buffer);
            caption[..label.len()].copy_from_slice(label);
            let start = if label.is_empty() { 0 } else { label.len() + 2 };
            caption[label.len()..start].fill(b' ');
            let end = start + digits.len();
            caption[start..end].copy_from_slice(digits);
            caption[end..end + 3].copy_from_slice(b" HZ");
            &caption[..end + 3]
        } else {
            caption[..label.len()].copy_from_slice(label);
            &caption[..label.len()]
        };
    (tool.title(), subtitle, icon)
}

fn tool_card(frame: &mut Framebuffer, ui: &Ui) {
    let mut buffer = [0; 24];
    let (title, subtitle, icon) = tool_labels(ui, &mut buffer);
    serviced_card(
        frame,
        ui,
        (b"TOOLS", (ui.tools_index, Ui::TOOLS_LEN)),
        (title, subtitle),
        icon,
        (None, ""),
        &mut || {},
    );
}

fn sine_tone(frame: &mut Framebuffer, ui: &Ui) {
    let step: &[u8] = if ui.coarse {
        b"STEP 100 HZ"
    } else {
        b"STEP 1 HZ"
    };
    heading(frame, ui, b"SINE TONE", step);
    let mut frequency = [0; 5];
    let digits = decimal(ui.hz, &mut frequency);
    let end = ink(frame, 2, 9, digits, false, 2);
    ink(frame, end + 2, 17, b"HZ", true, 1);
    let (icon, action): (Icon, &[u8]) = match ui.live_tool {
        LiveTool::Idle => (Icon::Wave, b"PLAY  START"),
        LiveTool::Playing => (Icon::Play, b"ROCKER  VOL"),
        LiveTool::Paused => (Icon::Pause, b"ROCKER  VOL"),
    };
    symbol(frame, 119, 12, icon, 1);
    if ui.volume_ms == 0 {
        ink(frame, 2, 27, b"WHEEL  PITCH", true, 1);
    } else {
        let end = ink(frame, 2, 27, b"VOL ", true, 1);
        let mut volume = [0; 4];
        ink(frame, end, 27, volume_label(ui, &mut volume), true, 1);
    }
    ink(frame, 126 - measure(action, true), 27, action, true, 1);
}

fn usb_labels(ui: &Ui) -> (&'static [u8], &'static [u8], Icon) {
    match UsbMode::ALL[ui.usb.index] {
        UsbMode::Control => (b"CONTROL", b"REMOTE INPUT", Icon::Usb),
        UsbMode::Dac => (b"USB DAC", b"COMPUTER AUDIO", Icon::Wave),
        UsbMode::File => (b"USB FILE", b"FILE TRANSFER", Icon::Sd),
    }
}

fn usb(frame: &mut Framebuffer, ui: &Ui) {
    if ui.page != Page::UsbStatus {
        let (title, subtitle, icon) = usb_labels(ui);
        serviced_card(
            frame,
            ui,
            (b"USB", (ui.usb.index, UsbMode::ALL.len())),
            (title, subtitle),
            icon,
            (None, ""),
            &mut || {},
        );
        return;
    }

    let mode = ui.usb.mode;
    if let Some(error) = ui.usb.dac_error {
        usb_dac_error(frame, ui, error);
        return;
    }
    if mode == UsbMode::Dac
        && matches!(
            ui.usb.status,
            UsbStatus::Waiting | UsbStatus::Connected | UsbStatus::Active
        )
    {
        usb_dac(frame, ui, &mut || {});
        return;
    }
    let title: &[u8] = match mode {
        UsbMode::File => b"USB FILE",
        UsbMode::Dac => b"USB DAC",
        _ => b"USB",
    };
    let (main, action, badge): (&[u8], &[u8], &[u8]) = match (mode, ui.usb.status) {
        (UsbMode::File, UsbStatus::Sharing) => (b"EJECT ON HOST", b"BEFORE EXIT", b"USB"),
        (UsbMode::File, UsbStatus::Active) => (b"EJECTED", b"HOLD TO EXIT", b"SAFE"),
        (UsbMode::File, UsbStatus::Connected) => {
            (b"EJECT ON HOST", b"THEN HOLD TO EXIT", b"READ ONLY")
        }
        (UsbMode::Control, UsbStatus::Active) => (b"CONTROL ACTIVE", b"HOLD TO EXIT", b""),
        (_, status) => {
            let label: &[u8] = match status {
                UsbStatus::Active => b"ACTIVE",
                UsbStatus::Unavailable => b"UNAVAILABLE",
                UsbStatus::DeviceOnly => b"DEVICE ONLY",
                UsbStatus::Waiting => b"WAITING",
                UsbStatus::Connected | UsbStatus::Sharing => b"CONNECTED",
                UsbStatus::Error => b"USB ERROR",
            };
            (label, b"HOLD TO EXIT", b"")
        }
    };
    notice(frame, ui, (title, badge), main, action, Icon::Usb);
}

fn usb_dac_error(frame: &mut Framebuffer, ui: &Ui, error: super::UsbDacError) {
    // render() clears the frame before dispatch, including old meters and volume hints.
    ink(frame, 2, 0, b"USB DAC", true, 1);
    let mut label = *b"ERROR  E000";
    let badge = if let Some(code) = error.code {
        let end = if code >= 100 { 11 } else { 10 };
        decimal(code.into(), &mut label[8..end]);
        &label[..end]
    } else {
        &label[..5]
    };
    let right = if ui.battery.is_some() {
        ui.header_right(frame)
    } else {
        WIDTH
    };
    let badge_x = right - measure(badge, true) - 6;
    frame.fill(37, 2, badge_x.saturating_sub(41), 1, true);
    ink(frame, badge_x + 3, 1, badge, true, 1);
    for y in 0..7 {
        for x in badge_x..right {
            frame.set(x, y, !frame.pixel(x, y));
        }
    }

    const WARNING: [u32; 14] = [
        0b00000000100000000,
        0b00000001110000000,
        0b00000001110000000,
        0b00000011111000000,
        0b00000011011000000,
        0b00000111011100000,
        0b00001111011110000,
        0b00001111011110000,
        0b00011111011111000,
        0b00011111111111000,
        0b00111111011111100,
        0b00111111011111100,
        0b01111111111111110,
        0b11111111111111111,
    ];
    for (row, bits) in WARNING.into_iter().enumerate() {
        for x in 0..17 {
            if bits & (1 << (16 - x)) != 0 {
                frame.set(x + 2, row + 9, true);
            }
        }
    }
    let (headline, guidance): (&[u8], &[u8]) = match error.cause {
        Some(UsbDacCause::RateUnsupported) => (b"RATE UNSUPPORTED", b"SET HOST TO 48 KHZ"),
        Some(UsbDacCause::ConnectionLost) => (b"CONNECTION LOST", b"CHECK USB CABLE"),
        None => (b"AUDIO UNAVAILABLE", b""),
    };
    ink(
        frame,
        24,
        if guidance.is_empty() { 12 } else { 9 },
        headline,
        false,
        1,
    );
    if !guidance.is_empty() {
        ink(frame, 24, 18, guidance, true, 1);
    }
    if error.retry {
        ink(frame, 2, 26, b"CLICK RETRY", true, 1);
    }
    ink(frame, 72, 26, b"HOLD TO EXIT", true, 1);
}

#[inline(never)]
fn usb_dac(frame: &mut Framebuffer, ui: &Ui, service: &mut dyn FnMut()) {
    service();
    ink(frame, 2, 0, b"USB DAC", true, 1);
    service();
    let (label, width): (&[u8], usize) = if ui.usb.meters.is_some() {
        if ui.battery.is_some() {
            (b"48KHZ/16BIT", 16)
        } else {
            (b"48 KHZ / 16 BIT", 16)
        }
    } else if ui.usb.status == UsbStatus::Waiting {
        (b"WAITING", 50)
    } else {
        (b"CONNECTED", 40)
    };
    let mut x = ui.header_right(frame) - measure(label, true);
    frame.fill(39, 2, width.min(x.saturating_sub(42)), 1, true);
    if ui.peq.enabled {
        frame.fill(43, 0, 7, 5, false);
        peq::badge(frame, 43, 0, super::peq::SignalState::Skip);
    }
    for part in label.chunks(4) {
        x = ink(frame, x, 0, part, true, 1);
        service();
    }

    if let Some(meters) = ui.usb.meters {
        for (channel, meter) in meters.into_iter().enumerate() {
            let y = 9 + 8 * channel;
            let (level, hold) = meter.pixels();
            ink(frame, 2, y, &b"LR"[channel..=channel], true, 1);
            for x in (12..=124).step_by(16) {
                frame.set(x, y + 2, true);
            }
            for segment in 0..usize::from(level) {
                frame.fill(11 + 4 * segment, y, 3, 5, true);
                if segment % 4 == 3 {
                    service();
                }
            }
            if hold != 0 {
                frame.fill((12 + 4 * usize::from(hold)).min(126), y, 1, 5, true);
            }
            service();
        }
    } else {
        symbol(frame, 3, 8, Icon::Usb, 2);
        ink(frame, 22, 12, b"WAITING FOR AUDIO", false, 1);
    }

    service();
    symbol(frame, 2, 25, Icon::Volume, 1);
    let mut buffer = [0; 4];
    let volume = volume_label(ui, &mut buffer);
    let x = if ui.volume_ms == 0 {
        ink(frame, 72, 26, b"HOLD TO EXIT", true, 1);
        13
    } else {
        let level = (85 * usize::from(ui.music_volume()) + 50) / 100;
        let limit = 85 * usize::from(ui.volume_limit()) / 100;
        frame.fill(13, 28, 86, 1, true);
        for y in 26..31 {
            frame.fill(13, y, level, 1, true);
            service();
        }
        frame.fill(13 + limit, 25, 1, 7, true);
        RIGHT - measure(volume, false)
    };
    service();
    ink(frame, x, 25, volume, false, 1);
    service();
}

fn dots(frame: &mut Framebuffer, count: usize, selected: usize, x: usize, y: usize) {
    for position in 0..count {
        let x = x + position * 4;
        let rise = if position == selected { 2 } else { 0 };
        frame.fill(x, y - rise, 3, rise + 1, true);
    }
}

pub(super) fn music(frame: &mut Framebuffer, ui: &Ui, name: &str) {
    if ui.music.standalone.is_some() {
        ui.render_music_serviced(frame, name, || {});
        return;
    }
    frame.bytes.fill(0);
    let m = &ui.music;
    let title: &[u8] = match m.now {
        None => b"LIBRARY",
        Some(Transport::Ready) => b"READY",
        Some(Transport::Playing) => b"NOW PLAYING",
        Some(Transport::Paused) => b"PAUSED",
        Some(Transport::Finished) => b"FINISHED",
        Some(Transport::Failed) => b"AUDIO ERROR",
    };
    if m.directory.len() == 0 {
        ui.header_right(frame);
        header(frame, title);
        let message: &[u8] = match m.directory {
            Directory::Missing => b"NO LIBRARY",
            Directory::Unreadable => b"CANNOT OPEN",
            Directory::TooLarge => b"FOLDER TOO LARGE",
            Directory::TooDeep => b"FOLDER TOO DEEP",
            Directory::Reading => b"READING",
            Directory::Unavailable => b"UNAVAILABLE",
            Directory::Loaded { .. } => b"EMPTY FOLDER",
        };
        frame.text(MARGIN, 12, message, 1, true);
        if !m.nested {
            frame.text(MARGIN, FOOTER_Y, b"DROP MUSIC FOLDER", 1, true);
        }
        return;
    }
    let folders = m.directory.folders();
    let skip = if m.now.is_some() { folders } else { 0 };
    let (mut total_buffer, mut current_buffer) = ([0; 6], [0; 6]);
    let total = decimal((m.directory.len() - skip) as u32, &mut total_buffer);
    let current = decimal((m.index + 1 - skip) as u32, &mut current_buffer);
    let x = ui.header_right(frame) - text_width(total, 1);
    let current_x = x - 7 - text_width(current, 1);
    let title: &[u8] = if MARGIN + text_width(title, 1) >= current_x {
        match m.now {
            Some(Transport::Playing) => b"PLAYING",
            Some(Transport::Failed) => b"ERROR",
            _ => title,
        }
    } else {
        title
    };
    header(frame, title);
    frame.text(x, 0, total, 1, true);
    frame.text(x - 6, 0, b"/", 1, true);
    frame.text(current_x, 0, current, 1, true);

    let folder = m.index < folders;
    let (stem, ext) = if folder {
        (name, "FOLDER")
    } else {
        name.rsplit_once('.').unwrap_or((name, "TRACK"))
    };
    label(frame, MARGIN, 12, stem, 20);
    label(frame, MARGIN, FOOTER_Y, ext, 6);
    frame.right_text(
        FOOTER_Y,
        match m.now {
            None if folder => b"CLICK OPEN",
            None => b"CLICK VIEW",
            Some(Transport::Playing) => b"CLICK PAUSE",
            Some(Transport::Paused) => b"CLICK RESUME",
            Some(Transport::Failed) => b"CLICK RETRY",
            _ => b"CLICK PLAY",
        },
    );
}

fn draw_hold_preview(
    frame: &mut Framebuffer,
    step: u8,
    label: &[u8],
    header_right: impl FnOnce(&mut Framebuffer) -> usize,
    service: &mut dyn FnMut(),
) {
    frame.bytes[..7 * STRIDE].fill(0);
    let after = ink(frame, 2, 0, label, true, 1);
    let start = 47.max(after + 2);
    let pitch = (header_right(frame) + 2 - start) / 10;
    for i in 0..10 {
        service();
        let filled = i < usize::from(step);
        frame.fill(
            start + i * pitch,
            if filled { 0 } else { 2 },
            pitch - 2,
            if filled { 5 } else { 1 },
            true,
        );
    }
    service();
}

impl Ui {
    /// Visible hold step, or zero when the current frame has no preview.
    pub fn hold_preview_step(&self) -> u8 {
        let step = self.wheel_preview;
        if self.asleep
            || step > 10
            || self.page == Page::Home
                && (self.music.standalone.is_none() || self.music_playing_index().is_none())
        {
            return 0;
        }
        step
    }

    /// Replace the top line in a previously rendered frame.
    pub fn render_hold_preview(&self, frame: &mut Framebuffer) {
        self.render_hold_preview_serviced(frame, &mut || {});
    }

    /// Draw the hold preview while allowing foreground audio to refill.
    #[inline(never)]
    pub fn render_hold_preview_serviced(&self, frame: &mut Framebuffer, service: &mut dyn FnMut()) {
        let step = self.hold_preview_step();
        if step == 0 {
            return;
        }
        let label: &[u8] = if self.page == Page::Home {
            b"NOW PLAYING"
        } else if matches!(self.page, Page::EditSetting | Page::EditWheelPosition) {
            b"CANCEL"
        } else if self.hold_stops_activity() {
            b"STOP"
        } else if self.page == Page::UsbStatus {
            b"EXIT"
        } else if self.music_open()
            && self
                .music
                .standalone
                .as_ref()
                .is_some_and(|b| b.root && !b.source)
        {
            b"HOME"
        } else {
            b"BACK"
        };
        draw_hold_preview(
            frame,
            step,
            label,
            |frame| self.header_right(frame),
            service,
        );
    }

    fn hold_stops_activity(&self) -> bool {
        (!self.nano && self.music_now_playing()) || self.live_tool != LiveTool::Idle
    }

    /// Render the active list or track, yielding between small groups of glyphs.
    pub fn render_music_serviced(
        &self,
        frame: &mut Framebuffer,
        name: &str,
        service: impl FnMut(),
    ) {
        let mut rows = [""; 4];
        let slot = if self.music_now_playing() {
            0
        } else {
            self.music_index()
                .saturating_sub_signed(self.music_viewport_start() as isize)
        };
        rows[slot] = name;
        self.render_music_rows_serviced(frame, rows, service);
    }

    /// Draw the sliding viewport in the first three slots, or the queued title on Now Playing.
    pub fn render_music_rows_serviced(
        &self,
        frame: &mut Framebuffer,
        rows: [&str; 4],
        mut service: impl FnMut(),
    ) {
        self.render_music_rows(frame, rows, &mut service);
    }

    #[inline(never)]
    fn render_music_rows(
        &self,
        frame: &mut Framebuffer,
        rows: [&str; 4],
        service: &mut dyn FnMut(),
    ) {
        frame.bytes.fill(0);
        service();
        if !self.asleep
            && let Some(browser) = &self.music.standalone
        {
            standalone_music(frame, self, browser, rows, service);
            if self.wheel_preview != 0 {
                self.render_hold_preview(frame);
                service();
            }
        }
    }

    /// Draw a browser viewport with source-relative labels and playback identity.
    pub fn render_music_list_serviced(
        &self,
        frame: &mut Framebuffer,
        rows: [&str; 4],
        context: MusicList<'_>,
        service: &mut dyn FnMut(),
    ) {
        frame.bytes.fill(0);
        service();
        if self.music_list_visible() {
            music_rows(frame, self, &rows, context, service);
            self.render_hold_preview(frame);
        }
    }

    /// Draw a host-supplied status in place of a presented listing.
    pub fn render_music_status_serviced(
        &self,
        frame: &mut Framebuffer,
        status: &str,
        mut service: impl FnMut(),
    ) {
        if !self.music_list_visible() {
            self.render_music_rows(frame, [""; 4], &mut service);
            return;
        }
        frame.bytes.fill(0);
        let mut label = [0; 40];
        let text = if status == "Loading" {
            &b"READING CARD"[..]
        } else {
            fold(status, &mut label)
        };
        service();
        notice(
            frame,
            self,
            (b"SD CARD", b""),
            text,
            b"PLEASE WAIT",
            Icon::Sd,
        );
        service();
        if self.wheel_preview != 0 {
            self.render_hold_preview(frame);
            service();
        }
    }

    /// Current navigation card marquee step on Nano.
    pub fn nav_scroll_step(&self) -> u32 {
        match self.page {
            Page::Tool(Tool::Music) => self
                .music
                .standalone
                .as_ref()
                .filter(|browser| browser.nav_card_visible())
                .map_or(0, |browser| super::music::scroll_step(browser.scroll_ms)),
            Page::Home
            | Page::Tools
            | Page::Settings
            | Page::DisplaySettings
            | Page::Tool(Tool::Usb) => super::music::scroll_step(self.nav_scroll_ms),
            _ => 0,
        }
    }

    fn nav_card_step(&self) -> Option<usize> {
        self.nano.then(|| self.nav_scroll_step() as usize)
    }

    /// Compare visible card offsets without drawing a framebuffer.
    pub fn nav_scroll_changed(&self, queued_title: &str, previous: u32) -> bool {
        let Some(step) = self.nav_card_step() else {
            return false;
        };
        if self.asleep || self.wheel_pressed || step == previous as usize {
            return false;
        }
        let mut buffer = [0; 24];
        let (title, sub, song) = match self.page {
            Page::Home => {
                let (title, sub, _) = home_labels(self);
                (title, sub, "")
            }
            Page::Tools => {
                let (title, sub, _) = tool_labels(self, &mut buffer);
                (title, sub, "")
            }
            Page::Settings | Page::DisplaySettings => {
                let (title, sub, _) = settings_labels(self, &mut buffer);
                (title, sub, "")
            }
            Page::Tool(Tool::Usb) => {
                let (title, sub, _) = usb_labels(self);
                (title, sub, "")
            }
            Page::Tool(Tool::Music) => {
                let Some(browser) = self
                    .music
                    .standalone
                    .as_ref()
                    .filter(|b| b.nav_card_visible())
                else {
                    return false;
                };
                let view = super::LibraryView::card(self.nano, browser.root_index);
                let (title, sub, _, song) = library_labels(self, view, queued_title);
                (title, sub, song)
            }
            _ => return false,
        };
        card_scroll_changed(title, sub, song, previous as usize, step)
    }

    /// Whether the supplied label needs a marquee on the visible music screen.
    pub fn music_label_overflows(&self, name: &str) -> bool {
        self.music_overflow_pixels(name) != 0
    }

    /// Only redraw when the visible offset changes, including entry and exit.
    pub fn music_scroll_changed(&self, name: &str, previous: u32) -> bool {
        let tail = self.music_overflow_pixels(name);
        marquee_offset(previous as usize, tail)
            != marquee_offset(self.music_scroll_step() as usize, tail)
    }

    fn music_overflow_pixels(&self, name: &str) -> usize {
        let list = self.music_list_visible();
        if self.asleep || !(list || self.music_now_playing()) {
            return 0;
        }
        let filename = list
            && self.nano
            && self
                .music
                .standalone
                .as_ref()
                .is_some_and(|b| b.root_index == 0);
        let folder = list && self.music_index() < self.music.directory.folders();
        let label = if filename {
            name
        } else {
            list_label(name, folder)
        };
        let right = if list { 127 } else { music_title_right(self) };
        music_tail(label, filename, right - LIST_X)
    }
}

fn music_title_right(ui: &Ui) -> usize {
    if ui.battery.is_some() {
        battery::BADGE_X - 2
    } else {
        127
    }
}

fn music_text(
    frame: &mut Framebuffer,
    mut x: usize,
    y: usize,
    text: &[u8],
    service: &mut dyn FnMut(),
) {
    for chunk in text.chunks(2) {
        x = frame.text(x, y, chunk, 1, true);
        service();
    }
}

fn library_labels<'a>(
    ui: &Ui,
    view: super::LibraryView,
    song: &'a str,
) -> (&'static [u8], &'static [u8], Icon, &'a str) {
    use super::LibraryView;
    let source: &[u8] = if ui.nano {
        if ui.music_internal() {
            b"INTERNAL STORAGE"
        } else {
            b"SD CARD"
        }
    } else {
        b"LOCAL FOLDER"
    };
    let (subtitle, icon): (&[u8], Icon) = match view {
        LibraryView::Folders => (source, Icon::Folder),
        LibraryView::AllTracks => (b"ALL TRACKS", Icon::Note),
        LibraryView::Artists => (source, Icon::Artist),
        LibraryView::Albums => (source, Icon::Disc),
    };
    let (subtitle, song) = match ui.music.now {
        Some(Transport::Playing) => (&b"PLAYING"[..], song),
        Some(Transport::Paused) => (&b"PAUSED"[..], song),
        _ => (subtitle, ""),
    };
    (view.label(ui.nano), subtitle, icon, song)
}

fn standalone_music(
    frame: &mut Framebuffer,
    ui: &Ui,
    browser: &super::music::Browser,
    rows: [&str; 4],
    service: &mut dyn FnMut(),
) {
    let music = &ui.music;
    if browser.now_playing {
        now_playing(frame, ui, browser, rows[0], rows[1], service);
        return;
    }
    if browser.list_open() && music.directory.len() != 0 {
        let top = ui.music_viewport_start();
        let mut kinds = [MusicRow::Track; 3];
        for (i, kind) in kinds.iter_mut().enumerate() {
            if (top + i as i32) < music.directory.folders() as i32 {
                *kind = MusicRow::Folder;
            }
        }
        let context = MusicList {
            parent: core::str::from_utf8(
                super::LibraryView::card(ui.nano, browser.root_index).label(ui.nano),
            )
            .unwrap(),
            position: (music.index + 1) as u32,
            total: music.directory.len() as u32,
            kinds,
            active: browser
                .active_index
                .and_then(|i| (i as i32 - top).try_into().ok()),
        };
        music_rows(frame, ui, &rows, context, service);
        return;
    }
    let directory = if browser.root {
        browser.card
    } else {
        music.directory
    };
    let source: &[u8] = if ui.nano {
        if ui.music_internal() {
            b"INTERNAL STORAGE"
        } else {
            b"SD CARD"
        }
    } else {
        b"LOCAL FOLDER"
    };
    if browser.root && (matches!(directory, Directory::Loaded { .. }) || browser.source) {
        if browser.source {
            if ui.nano && browser.internal_enabled {
                heading(frame, ui, b"FILES", b"");
                for (index, label) in [b"SD CARD".as_slice(), b"INTERNAL STORAGE"]
                    .into_iter()
                    .enumerate()
                {
                    let y = 10 + index * 12;
                    frame.text(4, y + 1, label, 1, true);
                    if browser.source_index == (index == 1) {
                        frame.text(119, y + 1, b">", 1, true);
                        invert_list_row(frame, y, service);
                    }
                }
                return;
            }
            heading(frame, ui, b"FOLDERS", b"");
            symbol(frame, 3, 12, Icon::Folder, 2);
            if measure(source, true) * 2 <= 94 {
                ink(frame, 24, 9, source, true, 2);
            } else {
                ink(frame, 24, 11, source, false, 1);
            }
            symbol(frame, 121, 16, Icon::Open, 1);
        } else {
            let (title, prefix, icon, song) = library_labels(
                ui,
                super::LibraryView::card(ui.nano, browser.root_index),
                rows[0],
            );
            let mut buffer = [0; 48];
            let subtitle = if ui.nano || song.is_empty() {
                prefix
            } else {
                buffer[..prefix.len()].copy_from_slice(prefix);
                buffer[prefix.len()..prefix.len() + 2].fill(b' ');
                let mut end = prefix.len() + 2;
                let mut title = music_characters(song);
                let limit = buffer.len() - end;
                if music_characters(song).take(limit + 1).count() > limit {
                    // Retain both ends for the caption's middle truncation.
                    let tail = &mut buffer[32..];
                    for (slot, byte) in tail.iter_mut().rev().zip(title.by_ref().rev()) {
                        *slot = byte;
                    }
                    for (slot, byte) in buffer[end..32].iter_mut().zip(title) {
                        *slot = byte;
                    }
                    end = buffer.len();
                } else {
                    for byte in title {
                        buffer[end] = byte;
                        end += 1;
                    }
                }
                &buffer[..end]
            };
            serviced_card(
                frame,
                ui,
                (
                    b"LIBRARY",
                    (browser.root_index, super::LibraryView::card_count(ui.nano)),
                ),
                (title, subtitle),
                icon,
                (browser.progress, song),
                service,
            );
        }
    } else {
        let (message, hint, icon): (&[u8], &[u8], Icon) = match directory {
            Directory::Missing if !ui.nano => (b"NO LIBRARY", b"CHOOSE MUSIC FOLDER", Icon::Folder),
            Directory::Missing if browser.internal => {
                (b"UNAVAILABLE", b"CLICK FOR SOURCES", Icon::Folder)
            }
            Directory::Missing if browser.internal_enabled => {
                (b"NO CARD", b"CLICK FOR SOURCES", Icon::Sd)
            }
            Directory::Missing => (b"NO CARD", b"INSERT THEN CLICK", Icon::Sd),
            Directory::Reading if browser.internal => {
                (b"READING FILES", b"PLEASE WAIT", Icon::Folder)
            }
            Directory::Reading => (b"READING CARD", b"PLEASE WAIT", Icon::Sd),
            Directory::Unreadable if ui.transport().is_none() => {
                (b"CANNOT READ", b"CLICK TO RETRY", Icon::Sd)
            }
            Directory::Loaded { .. } => (b"EMPTY FOLDER", b"", Icon::Folder),
            status => (card_message(status), b"", Icon::Sd),
        };
        if ui.nano && directory == Directory::Missing && browser.interrupted {
            notice(frame, ui, (source, b"STOPPED"), b"CARD REMOVED", hint, icon);
        } else {
            notice(frame, ui, (source, b""), message, hint, icon);
        }
    }
    service();
}

fn now_playing(
    frame: &mut Framebuffer,
    ui: &Ui,
    browser: &super::music::Browser,
    title: &str,
    secondary: &str,
    service: &mut dyn FnMut(),
) {
    let playing = ui.music.now == Some(Transport::Playing);
    let paused = ui.music.now == Some(Transport::Paused);
    if playing || paused {
        symbol(
            frame,
            2,
            0,
            if paused { Icon::Pause } else { Icon::Play },
            1,
        );
    }
    let title_right = music_title_right(ui);
    music_marquee(
        frame,
        (LIST_X, title_right),
        0,
        (list_label(title, false), false),
        ui.music_scroll_step() as usize,
        service,
    );
    if let Some(state) = ui.battery {
        battery::badge(frame, state);
        service();
    }
    if ui.music.now == Some(Transport::Failed) {
        music_text(frame, MARGIN, 9, b"AUDIO ERROR", service);
        if browser.can_skip() {
            music_text(frame, MARGIN, FOOTER_Y, b"ROCKER SKIP", service);
        }
        frame.right_text(FOOTER_Y, b"BACK");
        return;
    } else if let Some(state) = ui.battery.filter(|state| state.low) {
        battery::low_warning(frame, state.percent);
        service();
    } else if ui.volume_ms != 0 {
        listening_volume(frame, ui, service);
    } else {
        peq::badge(frame, 2, 9, ui.peq.engine.signal);
        let meters = playing && browser.meters != [0, 0];
        let mut by = [0; 64];
        caption(
            frame,
            13,
            10,
            fold(visible_music_label(secondary), &mut by),
            if meters { 73 } else { 113 },
        );
        service();
        if meters {
            for (j, v) in browser.meters.into_iter().enumerate() {
                let y = 9 + j * 4;
                let level = usize::from(v).div_ceil(5);
                for i in 0..level {
                    frame.fill(91 + i * 3, y, 2, 3, true)
                }
                if level < 12 {
                    frame.fill(124, y + 1, 2, 1, true)
                }
                service();
            }
        }
    }
    let (elapsed, duration) = browser.progress.unwrap_or_default();
    if duration == 0 {
        for x in (2..126).step_by(4) {
            frame.set(x, 20, true)
        }
    } else {
        let p = super::music::progress_pixels(elapsed, duration, 119);
        frame.fill(2, 20, 124, 1, true);
        frame.fill(2, 19, p, 3, true);
        frame.fill(3 + p, 18, 3, 5, true);
        frame.fill(4 + p, 17, 1, 7, true);
    }
    service();
    music_clocks(frame, browser.progress, browser.format, service);
}

fn listening_volume(frame: &mut Framebuffer, ui: &Ui, service: &mut dyn FnMut()) {
    let vol = ui.music_volume();
    let cap = ui.volume_limit();
    symbol(
        frame,
        2,
        9,
        if vol == 0 { Icon::Mute } else { Icon::Volume },
        1,
    );
    frame.fill(14, 12, 68, 1, true);
    frame.fill(14, 10, (68 * usize::from(vol) + 50) / 100, 5, true);
    frame.fill(14 + 67 * usize::from(cap) / 100, 9, 1, 7, true);
    service();
    let mut buf = [0; 4];
    let label = if vol == 0 {
        &b"MUTE"[..]
    } else {
        volume_label(ui, &mut buf)
    };
    let x = 126 - measure(label, true);
    if vol != 0 && vol == cap {
        ink(frame, x - measure(b"MAX ", true) - 1, 10, b"MAX ", true, 1);
    }
    ink(frame, x, 10, label, true, 1);
}

fn fold<'a>(s: &str, b: &'a mut [u8]) -> &'a [u8] {
    let mut n = 0;
    for (dst, c) in b.iter_mut().zip(music_characters(s)) {
        *dst = c;
        n += 1;
    }
    &b[..n]
}

impl Ui {
    /// Allow a polled audio route to refill its FIFO while rendering.
    pub fn render_during_playback(&self, frame: &mut Framebuffer, service: &mut dyn FnMut()) {
        if self.asleep || external_screen(self) {
            self.render(frame);
            return;
        }
        if self.usb_dac_open() && self.usb.meters.is_some() {
            frame.bytes.fill(0);
            usb_dac(frame, self, service);
        } else if self.page == Page::Equalizer {
            frame.bytes.fill(0);
            if !EXTERNAL_SCREENS {
                peq::render(frame, self, service);
            }
        } else if self.page == Page::Home {
            frame.bytes.fill(0);
            home_serviced(frame, self, service);
        } else if matches!(
            self.page,
            Page::Settings | Page::DisplaySettings | Page::EditWheelPosition | Page::EditSetting
        ) {
            frame.bytes.fill(0);
            if !EXTERNAL_SCREENS {
                settings(frame, self, service);
            }
        } else {
            self.render(frame);
            return;
        }
        self.render_hold_preview_serviced(frame, service);
    }
}

const LIST_X: usize = 13;

#[derive(Clone, Copy)]
pub enum MusicRow {
    Track,
    Folder,
    Artist,
    Album,
}

pub struct MusicList<'a> {
    pub parent: &'a str,
    pub position: u32,
    /// Zero when the complete list size is unknown.
    pub total: u32,
    pub kinds: [MusicRow; 3],
    /// Active track's slot in the viewport, when visible.
    pub active: Option<u8>,
}

#[inline(never)]
fn music_rows(
    frame: &mut Framebuffer,
    ui: &Ui,
    rows: &[&str; 4],
    context: MusicList<'_>,
    service: &mut dyn FnMut(),
) {
    let browser = ui.music.standalone.as_ref().unwrap();
    let filename = ui.nano && browser.root_index == 0;
    let mut pager = [b'0'; 21];
    let mut start = pager.len();
    if context.position != 0 && context.total != 0 {
        start -= decimal(context.total, &mut pager).len().max(2) + 1;
        pager[start] = b'/';
        start -= decimal(context.position, &mut pager[..start]).len().max(2);
    }
    let playing = matches!(ui.transport(), Some(Transport::Playing | Transport::Paused));
    let marker = if ui.transport() == Some(Transport::Paused) {
        Icon::Pause
    } else {
        Icon::Play
    };
    let active = context.active.filter(|&i| i < 3);
    let mut parent = [0; 64];
    service();
    let parent = fold(context.parent, &mut parent);
    let counter = if start == pager.len() {
        b" "
    } else {
        &pager[start..]
    };
    let heading_marker = (playing && active.is_none()).then_some(marker);
    if let Some(state) = ui.battery {
        battery::list_heading(
            frame,
            state,
            parent,
            counter,
            (heading_marker, browser.progress),
            service,
        );
    } else {
        serviced_heading(
            frame,
            ui,
            (parent, counter),
            heading_marker,
            None,
            browser.progress,
            service,
        );
    }
    service();

    let selected = (ui.music_index() as i32 - ui.music_viewport_start()) as usize;
    let step = ui.music_scroll_step() as usize;
    let mut y = 7;
    for (row, (&name, kind)) in rows.iter().zip(context.kinds).enumerate() {
        let focused = row == selected;
        let text_y = y + usize::from(focused);
        if !name.is_empty() {
            let icon = if playing && active == Some(row as u8) {
                marker
            } else {
                match kind {
                    MusicRow::Folder => Icon::Folder,
                    MusicRow::Artist => Icon::Artist,
                    MusicRow::Album => Icon::Disc,
                    MusicRow::Track => Icon::Note,
                }
            };
            symbol(frame, 2, text_y, icon, 1);
            service();
            let label = if filename {
                name
            } else {
                list_label(name, !matches!(kind, MusicRow::Track))
            };
            music_marquee(
                frame,
                (LIST_X, 127),
                text_y,
                (label, filename),
                if focused { step } else { 0 },
                service,
            );
            if focused {
                invert_list_row(frame, y, service);
            }
        }
        y += if focused { 10 } else { 8 };
    }
}

fn music_marquee(
    frame: &mut Framebuffer,
    (x, right): (usize, usize),
    y: usize,
    (label, filename): (&str, bool),
    step: usize,
    service: &mut dyn FnMut(),
) {
    let tail = music_tail(label, filename, right - x);
    let offset = marquee_offset(step, tail);
    let mut chars = label_characters(label, filename);
    let mut suffix = [0; 15];
    let mut start = suffix.len();
    let mut limit = right;
    if tail != 0 && offset.is_none() {
        let mut used = 0;
        while let Some(c) = chars.next_back() {
            let next = used + pitch(c, false);
            if (next - 1) * 100 >= (right - x) * 37 {
                break;
            }
            start -= 1;
            suffix[start] = c;
            used = next;
        }
        limit = right + 1 - used - 6;
    }
    let mut cursor = x as isize - offset.unwrap_or(0) as isize;
    let mut end = x;
    for (i, c) in chars.enumerate() {
        if cursor >= right as isize {
            break;
        }
        let next = cursor + pitch(c, false) as isize;
        if start < suffix.len() && next > limit as isize {
            break;
        }
        if next > x as isize {
            pan(frame, cursor, y, c, right);
        }
        if c != b' ' {
            end = next as usize
        }
        cursor = next;
        if i % 2 == 1 {
            service();
        }
    }
    if start < suffix.len() {
        while suffix.get(start) == Some(&b' ') {
            start += 1
        }
        end = ink(frame, end, y, &[0x80], false, 1);
        for chunk in suffix[start..].chunks(2) {
            end = ink(frame, end, y, chunk, false, 1);
            service();
        }
    }
}

fn marquee_offset(step: usize, tail: usize) -> Option<usize> {
    let pixel = step.checked_sub(1)?;
    // Hold the aligned end for 24 ticks, then restore the compact label.
    (tail != 0 && pixel < tail + 24).then_some(pixel.min(tail))
}

fn music_tail(label: &str, filename: bool, width: usize) -> usize {
    label_characters(label, filename)
        .map(|c| pitch(c, false))
        .sum::<usize>()
        .saturating_sub(width + 1)
}

#[inline(never)]
fn music_clocks(
    frame: &mut Framebuffer,
    progress: Option<(u32, u32)>,
    format: Option<super::MusicFormat>,
    service: &mut dyn FnMut(),
) {
    use super::MusicFormat;

    let (mut left, mut right) = ([0; 8], [0; 8]);
    let elapsed = progress.map_or(&b"--:--"[..], |(ms, _)| music_time(ms, &mut left));
    let total = match progress {
        Some((_, ms)) if ms != 0 => music_time(ms, &mut right),
        _ => b"--:--",
    };
    let space = 115usize.saturating_sub(2 * measure(elapsed, false).max(measure(total, false)));
    let (long, short): (&[u8], &[u8]) = match format {
        Some(MusicFormat::Flac16) => (b"FLAC 16", b"FLAC"),
        Some(MusicFormat::Flac24) => (b"FLAC 24", b"FLAC"),
        Some(MusicFormat::Mp3) => (b"MP3", b"MP3"),
        Some(MusicFormat::WavPcm16Stereo48k) => (b"WAV 16", b"WAV"),
        None => (b"", b""),
    };
    ink(frame, 2, 25, elapsed, false, 1);
    service();
    ink(frame, 126 - measure(total, false), 25, total, false, 1);
    service();
    let fmt = if measure(long, true) <= space {
        long
    } else {
        short
    };
    if measure(fmt, true) <= space {
        ink(frame, (128 - measure(fmt, true)) / 2, 26, fmt, true, 1);
    }
    service();
}

// Use cumulative minutes so the two clocks keep their alignment on long tracks.
fn music_time(ms: u32, buffer: &mut [u8; 8]) -> &[u8] {
    let seconds = ms / 1000 % 60;
    let len = decimal(ms / 60_000, &mut buffer[..5]).len();
    buffer[5] = b':';
    buffer[6] = b'0' + (seconds / 10) as u8;
    buffer[7] = b'0' + (seconds % 10) as u8;
    &buffer[5 - len..]
}

fn card_message(directory: Directory) -> &'static [u8] {
    match directory {
        Directory::Missing => b"NO CARD",
        Directory::Unreadable => b"CANNOT READ",
        Directory::Reading => b"READING",
        Directory::Unavailable => b"SD UNAVAILABLE",
        Directory::TooDeep => b"MAX 8 FOLDER LEVELS",
        Directory::TooLarge => b"65536 DIR SLOT LIMIT",
        Directory::Loaded { .. } => b"EMPTY FOLDER",
    }
}

fn list_label(name: &str, folder: bool) -> &str {
    if !folder
        && let Some(dot) = name.as_bytes().iter().rposition(|&byte| byte == b'.')
        && dot != 0
        && let Some((stem, ext)) = name.split_at_checked(dot)
        && (ext.eq_ignore_ascii_case(".wav")
            || ext.eq_ignore_ascii_case(".flac")
            || ext.eq_ignore_ascii_case(".mp3"))
    {
        return visible_music_label(stem);
    }
    visible_music_label(name)
}

fn label(frame: &mut Framebuffer, x: usize, y: usize, text: &str, limit: usize) {
    music_label(frame, x, y, text, limit, &mut || {});
}

/// Compare the glyphs shown on the panel without changing catalog keys.
pub fn same_music_label(a: &str, b: &str) -> bool {
    music_characters(a).eq(music_characters(b))
}

/// Whether a tag has any usable letters, digits or punctuation.
pub fn readable_music_label(label: &str) -> bool {
    music_characters(label).any(|c| c > b' ' && c != 0x7f)
}

pub fn music_characters(label: &str) -> impl DoubleEndedIterator<Item = u8> + Clone + '_ {
    label_characters(label, false)
}

fn label_characters(
    label: &str,
    filename: bool,
) -> impl DoubleEndedIterator<Item = u8> + Clone + '_ {
    label.chars().filter_map(move |c| {
        Some(match c {
            ' '..='~' if filename => c as u8,
            'À'..='Å' | 'à'..='å' => b'A',
            'Ç' | 'ç' => b'C',
            'È'..='Ë' | 'è'..='ë' => b'E',
            'Ì'..='Ï' | 'ì'..='ï' => b'I',
            'Ñ' | 'ñ' => b'N',
            'Ò'..='Ö' | 'ò'..='ö' | 'Ø' | 'ø' => b'O',
            'Ù'..='Ü' | 'ù'..='ü' => b'U',
            'Ý' | 'ý' | 'ÿ' => b'Y',
            '\u{300}'..='\u{36f}' => return None,
            _ if c.is_ascii() => match music_character(c as u8) {
                0 => 0x7f,
                glyph => glyph,
            },
            _ => 0x7f,
        })
    })
}

#[inline(never)]
fn visible_music_label(label: &str) -> &str {
    if !label.is_empty() && !music_characters(label).any(|byte| byte > b' ') {
        "UNTITLED"
    } else {
        label
    }
}

fn music_label(
    frame: &mut Framebuffer,
    x: usize,
    y: usize,
    text: &str,
    limit: usize,
    service: &mut dyn FnMut(),
) {
    let mut chars = music_characters(visible_music_label(text));
    let mut bytes = [b' '; 20];
    for byte in bytes.iter_mut().take(limit) {
        let Some(c) = chars.next() else { break };
        *byte = c;
    }
    if chars.next().is_some() {
        bytes[limit - 3..limit].fill(b'.');
    }
    music_text(frame, x, y, &bytes[..limit], service);
}

fn tone(frame: &mut Framebuffer, ui: &Ui) {
    let right = ui.header_right(frame);
    let step_label: &[u8] = if ui.coarse && ui.battery.is_some() {
        b"STEP 100Hz"
    } else if ui.coarse {
        b"STEP 100 Hz"
    } else {
        b"STEP 1 Hz"
    };
    frame.header_value(right, step_label);
    let mut buffer = [0; 5];
    let digits = decimal(ui.hz, &mut buffer);
    let end = frame.text(MARGIN, 10, digits, 2, true);
    frame.text(end + 2, 16, b"Hz", 1, true);
    frame.icon(RIGHT - 17, 11, 16, signal_icon(ui.signal()));
    let hint: &[u8] = if ui.page == Page::Tool(Tool::Tone) && ui.live_tool != LiveTool::Idle {
        b"ROCKER VOL"
    } else if ui.live_tool != LiveTool::Idle && ui.page == Page::TuneWave && ui.coarse {
        b"CLICK WAVE"
    } else {
        b"CLICK STEP"
    };
    footer(frame, ui, hint);
}

fn notes(frame: &mut Framebuffer, ui: &Ui) {
    const NAMES: [[u8; 2]; 12] = [
        *b"C ", *b"C#", *b"D ", *b"D#", *b"E ", *b"F ", *b"F#", *b"G ", *b"G#", *b"A ", *b"A#",
        *b"B ",
    ];
    let midi = ui.note_index + 21;
    let [letter, accidental] = NAMES[midi % 12];
    let octave = b'0' + (midi / 12 - 1) as u8;
    let name = [letter, accidental, octave];
    let natural = [letter, octave];
    let label: &[u8] = if accidental == b'#' { &name } else { &natural };

    let mut buffer = [0; 5];
    frame.text(MARGIN, 10, label, 2, true);
    let hz = NOTES[ui.note_index];
    let digits = decimal(hz, &mut buffer);
    let x = RIGHT - text_width(digits, 2) - 16;
    frame.text(x, 10, digits, 2, true);
    frame.right_text(16, b"Hz");
    if hz == ui.hz {
        footer(frame, ui, b"TONE SET");
    } else {
        footer(frame, ui, b"CLICK SET");
    }
}

fn footer(frame: &mut Framebuffer, ui: &Ui, hint: &[u8]) {
    if ui.live_tool == LiveTool::Idle {
        frame.text(MARGIN, FOOTER_Y, hint, 1, true);
        frame.icon(RIGHT - 30, FOOTER_Y, 4, &PLAY);
        frame.right_text(FOOTER_Y, b"PLAY");
    } else {
        if !live_volume(frame, ui) {
            frame.text(MARGIN, FOOTER_Y, hint, 1, true);
        }
        live_status(frame, ui);
    }
}

fn live_status(frame: &mut Framebuffer, ui: &Ui) {
    let status: &[u8] = if ui.live_tool_paused() {
        b"PAUSED"
    } else {
        b"PLAYING"
    };
    frame.right_text(FOOTER_Y, status);
}

fn live_volume(frame: &mut Framebuffer, ui: &Ui) -> bool {
    if ui.volume_ms == 0 {
        return false;
    }
    let x = frame.text(MARGIN, FOOTER_Y, b"VOL ", 1, true);
    let mut buffer = [0; 4];
    frame.text(x, FOOTER_Y, volume_label(ui, &mut buffer), 1, true);
    true
}

fn volume_label<'a>(ui: &Ui, buffer: &'a mut [u8; 4]) -> &'a [u8] {
    percent_label(ui.music_volume(), buffer)
}

fn percent_label(value: u8, buffer: &mut [u8]) -> &[u8] {
    buffer[3] = b'%';
    let len = decimal(u32::from(value), &mut buffer[..3]).len();
    &buffer[3 - len..4]
}

fn decimal(mut value: u32, buffer: &mut [u8]) -> &[u8] {
    let mut start = buffer.len() - 1;
    buffer[start] = b'0' + (value % 10) as u8;
    value /= 10;
    while value > 0 {
        start -= 1;
        buffer[start] = b'0' + (value % 10) as u8;
        value /= 10;
    }
    &buffer[start..]
}

fn advance(character: u8, scale: usize) -> usize {
    if character == b' ' {
        4 * scale
    } else {
        6 * scale
    }
}

fn text_width(label: &[u8], scale: usize) -> usize {
    label
        .iter()
        .map(|&character| advance(character, scale))
        .sum::<usize>()
        .saturating_sub(scale)
}

const PLAY: [u16; 7] = [8, 12, 14, 15, 14, 12, 8];

fn signal_icon(signal: Signal) -> &'static [u16] {
    match signal {
        Signal::Square(_) => &[
            0, 0x7f00, 0x4100, 0x4100, 0x4100, 0xc103, 0x0102, 0x0102, 0x0102, 0x01fe,
        ],
        Signal::Triangle(_) => &[
            0, 0x0800, 0x1400, 0x2200, 0x4100, 0x8080, 0x0041, 0x0022, 0x0014, 0x0008,
        ],
        Signal::Saw(_) => &[
            0, 0x0003, 0x000d, 0x0031, 0x00c1, 0x0101, 0x0601, 0x1801, 0x6001, 0x8001,
        ],
        Signal::White | Signal::Pink | Signal::Brown => &[
            0, 0x1000, 0x1040, 0x1444, 0x5554, 0xffff, 0x2aa8, 0x0a88, 0x0280, 0x0200,
        ],
        Signal::Left | Signal::Right | Signal::InPhase | Signal::AntiPhase => &[
            0, 0x4078, 0x4044, 0x4044, 0x4078, 0x4050, 0x4048, 0x7c44, 0, 0xffff,
        ],
        _ => &WAVE,
    }
}

const WAVE: [u16; 11] = [
    0b0000_1100_0000_0000,
    0b0011_0011_0000_0000,
    0b0010_0001_0000_0000,
    0b0100_0000_1000_0000,
    0b0100_0000_1000_0000,
    0b1000_0000_1000_0001,
    0b0000_0000_0100_0010,
    0b0000_0000_0100_0010,
    0b0000_0000_0010_0100,
    0b0000_0000_0011_1100,
    0b0000_0000_0000_0000,
];

#[test]
fn music_status_and_large_track_counter_have_separate_pixels() {
    use super::{Event, MusicCommand};

    let mut ui = Ui::default();
    ui.open_music(Directory::Loaded {
        folders: u16::MAX,
        tracks: u16::MAX,
    });
    ui.input(Event::Rotate(i32::MAX));
    ui.input(Event::Play);
    assert_eq!(
        ui.take_music(),
        Some(MusicCommand::Start(2 * usize::from(u16::MAX) - 1))
    );

    for (status, title) in [
        (Transport::Playing, &b"PLAYING"[..]),
        (Transport::Failed, &b"ERROR"[..]),
        (Transport::Paused, &b"PAUSED"[..]),
    ] {
        ui.music_status(status);
        let mut actual = Framebuffer::default();
        ui.render_with_title(&mut actual, "track.wav");

        let mut expected = Framebuffer::default();
        header(&mut expected, title);
        expected.right_text(0, b"65535/65535");
        assert_eq!(
            actual.bytes[..8 * STRIDE],
            expected.bytes[..8 * STRIDE],
            "{status:?}"
        );
    }
}

#[test]
fn rotation_maps_every_pixel_to_its_opposite_and_back() {
    let original = Framebuffer::hello();
    let mut frame = original.clone();
    frame.rotate_180();
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            assert_eq!(
                frame.pixel(x, y),
                original.pixel(WIDTH - 1 - x, HEIGHT - 1 - y)
            );
        }
    }
    frame.rotate_180();
    assert_eq!(frame, original);
}

#[test]
fn standalone_track_labels_preserve_dots_in_metadata_titles() {
    assert_eq!(list_label("Mr. Blue Sky", false), "Mr. Blue Sky");
    assert_eq!(list_label("Mr. Blue Sky.WaV", false), "Mr. Blue Sky");
    assert_eq!(list_label("Mr. Blue Sky.WaV", true), "Mr. Blue Sky.WaV");
    assert_eq!(list_label(".flac", false), ".flac");
}

#[cfg(test)]
mod parity;
#[cfg(test)]
pub(super) use study::{
    Icon as StudyIcon, ink as study_ink, measure as study_width, symbol as study_symbol,
};

#[test]
fn byte_fills_match_clipped_pixel_writes() {
    for x in 0..=WIDTH {
        for width in 0..=WIDTH + 1 - x {
            for lit in [true, false] {
                let mut frame = Framebuffer::default();
                frame.bytes.fill(0xa5);
                let mut expected = frame.clone();
                for row in HEIGHT - 2..HEIGHT + 1 {
                    for column in x..x + width {
                        expected.set(column, row, lit);
                    }
                }
                frame.fill(x, HEIGHT - 2, width, 3, lit);
                assert_eq!(frame, expected, "x={x} width={width} lit={lit}");
            }
        }
    }
}

#[test]
fn compact_note_names_preserve_all_piano_keys() {
    let names = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    for index in 0..88 {
        let midi = index + 21;
        let name = names[midi % 12].as_bytes();
        let mut expected = [0; 3];
        expected[..name.len()].copy_from_slice(name);
        expected[name.len()] = b'0' + (midi / 12 - 1) as u8;
        assert_eq!(note_name(index, &mut [0; 3]), &expected[..name.len() + 1]);
    }
}
