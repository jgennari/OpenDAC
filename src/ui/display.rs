#[cfg(not(feature = "usb-menu"))]
use super::TIMEOUTS;
use super::{Directory, NOTES, Page, Tool, Transport, Ui, nearest_note};
#[cfg(feature = "usb-menu")]
use super::{HomeItem, SETTINGS, UsbMode, UsbStatus};
use crate::signal::Signal;
#[cfg(any(feature = "bench-test", test))]
use crate::signal::{BENCH_DURATION_MS, bench_stage_label};

const WIDTH: usize = 128;
const HEIGHT: usize = 32;
const STRIDE: usize = WIDTH / 8;
const FOOTER_Y: usize = 25;
const MARGIN: usize = 2;
const RIGHT: usize = WIDTH - MARGIN;

/// A packed 128 × 32 monochrome framebuffer.
#[derive(Clone, Debug, PartialEq, Eq)]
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
        for row in y..y + height {
            for column in x..x + width {
                self.set(column, row, lit);
            }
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
                for (column, bits) in glyph(character).into_iter().enumerate() {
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

pub(super) fn render(ui: &Ui, frame: &mut Framebuffer) {
    frame.bytes.fill(0);
    if ui.asleep {
        return;
    }

    let tool = ui.tool();
    match ui.page {
        #[cfg(not(feature = "usb-menu"))]
        Page::Home => tool_card(frame, ui),
        #[cfg(feature = "usb-menu")]
        Page::Home => home(frame, ui),
        #[cfg(feature = "usb-menu")]
        Page::Tools => tool_card(frame, ui),
        #[cfg(feature = "usb-menu")]
        Page::Settings | Page::EditSetting => settings(frame, ui),
        #[cfg(feature = "usb-menu")]
        Page::Tool(Tool::Usb) | Page::UsbStatus => usb(frame, ui),
        Page::Tool(Tool::Notes) => {
            header(frame, b"NOTES");
            notes(frame, ui);
            active_tone(frame, ui.hz, true);
        }
        #[cfg(not(feature = "usb-menu"))]
        Page::Tool(Tool::Screen) => {
            header(frame, b"TIMEOUT");
            timeout(frame, ui);
        }
        Page::Tool(Tool::Tone) | Page::TuneWave => {
            header(frame, ui.choice().map_or(tool.title(), |(name, _)| name));
            tone(frame, ui);
        }
        #[cfg(any(feature = "bench-test", test))]
        Page::Tool(Tool::Bench) => bench(frame, ui),
        // Only the full board menu can open a standalone Library session.
        #[cfg(any(
            not(target_os = "none"),
            not(feature = "board-menu-render"),
            feature = "standalone-library"
        ))]
        Page::Tool(Tool::Music) if ui.music.standalone.is_some() => music(frame, ui, ""),
        Page::Tool(Tool::Music) if ui.nano => {
            header(frame, Tool::Music.title());
            frame.text(MARGIN, 10, b"SD OFFLINE", 2, true);
            frame.text(MARGIN, FOOTER_Y, b"BACK", 1, true);
        }
        Page::Tool(Tool::Music) => {
            header(frame, Tool::Music.title());
            frame.text(MARGIN, 12, b"NO LIBRARY", 1, true);
        }
        #[cfg(feature = "usb-menu")]
        Page::Tool(Tool::Screen) => unreachable!(),
        Page::Tool(_) => {
            let title = tool.title();
            #[cfg(feature = "usb-menu")]
            let title = if tool == Tool::Stereo {
                b"STEREO"
            } else {
                title
            };
            header(frame, title);
            details(frame, ui);
            let (name, _) = ui.choice().unwrap();
            frame.text(MARGIN, 10, name, 2, true);
            #[cfg(feature = "usb-menu")]
            menu_dots(frame, ui.options().len(), ui.choices[tool as usize]);
            footer(
                frame,
                if tool == Tool::Waveform {
                    b"CLICK TUNE"
                } else {
                    b"CLICK DONE"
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

#[cfg(any(feature = "bench-test", test))]
fn bench(frame: &mut Framebuffer, ui: &Ui) {
    header(frame, b"BENCH TEST");
    let Some(elapsed) = ui.bench_elapsed else {
        frame.right_text(0, b"30 SEC");
        frame.text(MARGIN, 10, b"READY", 2, true);
        footer(frame, b"BACK");
        return;
    };

    let mut buffer = [0; 2];
    let seconds = decimal(elapsed / 1000, &mut buffer);
    let x = RIGHT - text_width(b"/30S", 1) - 1 - text_width(seconds, 1);
    frame.text(x, 0, seconds, 1, true);
    frame.right_text(0, b"/30S");
    let action: &[u8] = if let Some(label) = bench_stage_label(elapsed) {
        frame.text(MARGIN, 10, label, 2, true);
        b"STOP"
    } else {
        frame.text(MARGIN, 10, b"COMPLETE", 2, true);
        b"REPLAY"
    };
    frame.icon(RIGHT - text_width(action, 1) - 7, FOOTER_Y, 4, &PLAY);
    frame.right_text(FOOTER_Y, action);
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

fn active_tone(frame: &mut Framebuffer, hz: u32, with_label: bool) {
    let mut buffer = [0; 5];
    let digits = decimal(hz, &mut buffer);
    let x = RIGHT - text_width(digits, 1) - 16;
    if with_label {
        frame.text(x - 28, 0, b"TONE", 1, true);
    }
    frame.text(x, 0, digits, 1, true);
    frame.right_text(0, b"Hz");
}

fn details(frame: &mut Framebuffer, ui: &Ui) {
    match ui.tool() {
        Tool::Noise => frame.right_text(0, b"2 SEC"),
        Tool::Sweep => frame.right_text(
            0,
            if cfg!(feature = "usb-menu") {
                b"20-20K 10S"
            } else {
                b"20 TO 20K 10S"
            },
        ),
        Tool::Stereo => frame.right_text(0, b"1K 2S"),
        _ => active_tone(frame, ui.hz, false),
    }
}

#[cfg(feature = "usb-menu")]
fn home(frame: &mut Framebuffer, ui: &Ui) {
    header(frame, b"OPENDAC");
    menu_dots(frame, ui.home_len(), ui.home_index);
    let (title, subtitle): (&[u8], &[u8]) = match ui.home_item() {
        HomeItem::Player => {
            frame.icon(3, 13, 14, &NOTE);
            (b"PLAYER", player_subtitle(ui))
        }
        HomeItem::Tools => {
            frame.icon(2, 13, 16, &WAVE);
            (b"TOOLS", b"AUDIO SIGNALS")
        }
        HomeItem::Usb => {
            usb_icon(frame);
            (b"USB", b"SELECT USB MODE")
        }
        HomeItem::Settings => {
            frame.icon(3, 13, 14, &SCREEN);
            (b"SETTINGS", b"PREFERENCES")
        }
    };
    card_labels(frame, title, subtitle);
}

#[cfg(feature = "usb-menu")]
fn settings(frame: &mut Framebuffer, ui: &Ui) {
    let (title, values) = SETTINGS[ui.setting];
    if ui.page == Page::Settings {
        header(frame, b"SETTINGS");
        menu_dots(frame, ui.settings_len(), ui.setting);
        frame.icon(3, 13, 14, &SCREEN);
        card_labels(frame, title, values[ui.setting_value()]);
    } else {
        let label: &[u8] = match ui.setting {
            0 => b"TIMEOUT",
            1 => b"ADVANCE",
            _ => b"LIMIT",
        };
        header(frame, label);
        frame.text(MARGIN, 10, values[ui.setting_edit], 2, true);
        frame.text(MARGIN, FOOTER_Y, b"CLICK SAVE", 1, true);
        menu_dots(frame, values.len(), ui.setting_edit);
    }
}

fn player_subtitle(ui: &Ui) -> &'static [u8] {
    if ui.nano && ui.music.standalone.is_none() {
        b"SD OFFLINE"
    } else {
        b"BROWSE LIBRARY"
    }
}

fn tool_card(frame: &mut Framebuffer, ui: &Ui) {
    #[cfg(feature = "usb-menu")]
    {
        header(frame, b"TOOLS");
        menu_dots(frame, Ui::TOOLS_LEN, ui.tools_index);
    }
    #[cfg(not(feature = "usb-menu"))]
    {
        header(frame, b"OPENDAC");
        menu_dots(frame, ui.home_len(), ui.home_index);
    }

    let tool = ui.tool();
    let subtitle: &[u8] = match tool {
        Tool::Tone => {
            frame.icon(2, 13, 16, &WAVE);
            b"ADJUST FREQUENCY"
        }
        Tool::Notes => {
            frame.icon(3, 13, 14, &NOTE);
            b"CHROMATIC TUNING"
        }
        Tool::Waveform | Tool::Noise | Tool::Sweep | Tool::Stereo => {
            frame.icon(2, 13, 16, signal_icon(ui.signal()));
            ui.choice().unwrap().0
        }
        #[cfg(any(feature = "bench-test", test))]
        Tool::Bench => {
            frame.icon(2, 13, 16, &WAVE);
            b"30 SEC SIGNAL TEST"
        }
        Tool::Music => {
            frame.icon(3, 13, 14, &NOTE);
            player_subtitle(ui)
        }
        Tool::Screen => {
            frame.icon(3, 13, 14, &SCREEN);
            b"OLED SETTINGS"
        }
        #[cfg(feature = "usb-menu")]
        Tool::Usb => {
            usb_icon(frame);
            b"SELECT USB MODE"
        }
    };

    match tool {
        #[cfg(any(feature = "bench-test", test))]
        Tool::Bench => (),
        Tool::Music | Tool::Screen => (),
        #[cfg(feature = "usb-menu")]
        Tool::Usb => (),
        Tool::Noise | Tool::Sweep | Tool::Stereo => frame.right_text(
            0,
            if tool == Tool::Sweep {
                b"10 SEC"
            } else {
                b"2 SEC"
            },
        ),
        Tool::Notes if ui.nano => active_tone(frame, NOTES[nearest_note(ui.hz)], false),
        _ => active_tone(frame, ui.hz, false),
    }
    card_labels(frame, tool.title(), subtitle);
}

fn card_labels(frame: &mut Framebuffer, title: &[u8], subtitle: &[u8]) {
    frame.text(25, 13, title, 1, true);
    frame.text(25, 24, subtitle, 1, true);
    frame.icon(RIGHT - 4, 14, 4, &CHEVRON);
}

#[cfg(feature = "usb-menu")]
fn usb(frame: &mut Framebuffer, ui: &Ui) {
    let (mode, subtitle): (UsbMode, &[u8]) = if ui.page == Page::UsbStatus {
        (
            ui.usb.mode,
            match ui.usb.status {
                UsbStatus::Active => b"ACTIVE",
                UsbStatus::Unavailable => b"UNAVAILABLE",
                UsbStatus::DeviceOnly => b"DEVICE ONLY",
                UsbStatus::Waiting => b"WAITING",
                UsbStatus::Connected => b"CONNECTED",
                UsbStatus::Error => b"USB ERROR",
            },
        )
    } else {
        let mode = UsbMode::ALL[ui.usb.index];
        let subtitle: &[u8] = match mode {
            UsbMode::LiveControl => b"REMOTE CONTROL",
            UsbMode::Dac => b"COMPUTER AUDIO",
            UsbMode::File => b"SD CARD ACCESS",
        };
        (mode, subtitle)
    };
    let (title, width, icon): (&[u8], usize, &[u16]) = match mode {
        UsbMode::LiveControl => (b"LIVE CONTROL", 14, &SCREEN),
        UsbMode::Dac => (b"USB DAC", 16, &WAVE),
        UsbMode::File => (b"USB FILE", 12, &FILE_ICON),
    };
    header(frame, b"USB");
    if ui.page == Page::UsbStatus {
        frame.right_text(FOOTER_Y, b"BACK");
    } else {
        menu_dots(frame, UsbMode::ALL.len(), ui.usb.index);
        frame.icon(RIGHT - 4, 14, 4, &CHEVRON);
    }
    frame.icon((22 - width) / 2, 13, width, icon);
    frame.text(25, 13, title, 1, true);
    frame.text(25, 24, subtitle, 1, true);
}

#[cfg(feature = "usb-menu")]
fn usb_icon(frame: &mut Framebuffer) {
    frame.icon(
        4,
        13,
        12,
        &[
            0x040, 0x0e0, 0x040, 0x04e, 0x844, 0xc48, 0x650, 0x2e0, 0x040, 0x040, 0x0e0, 0x0e0,
        ],
    );
}

fn menu_dots(frame: &mut Framebuffer, count: usize, selected: usize) {
    #[cfg(feature = "usb-menu")]
    dots(frame, count, selected, 54, 4);
    #[cfg(not(feature = "usb-menu"))]
    dots(frame, count, selected, 47, 4);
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
        header(frame, title);
        let message: &[u8] = match m.directory {
            Directory::Missing => b"NO LIBRARY",
            Directory::Unreadable => b"CANNOT OPEN",
            Directory::TooLarge => b"FOLDER TOO LARGE",
            Directory::Loaded { .. } => b"EMPTY FOLDER",
        };
        frame.text(MARGIN, 12, message, 1, true);
        frame.text(
            MARGIN,
            FOOTER_Y,
            if m.nested {
                b"HOLD TO GO BACK"
            } else {
                b"DROP MUSIC FOLDER"
            },
            1,
            true,
        );
        return;
    }
    let folders = m.directory.folders();
    let skip = if m.now.is_some() { folders } else { 0 };
    let (mut total_buffer, mut current_buffer) = ([0; 6], [0; 6]);
    let total = decimal((m.directory.len() - skip) as u32, &mut total_buffer);
    let current = decimal((m.index + 1 - skip) as u32, &mut current_buffer);
    let x = RIGHT - text_width(total, 1);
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

impl Ui {
    /// Render the active list or track, yielding between small groups of glyphs.
    pub fn render_music_serviced(
        &self,
        frame: &mut Framebuffer,
        name: &str,
        service: impl FnMut(),
    ) {
        let mut rows = [""; 4];
        rows[self.music_index() % 4] = name;
        self.render_music_rows_serviced(frame, rows, service);
    }

    /// Draw one aligned page of names, or the selected name on Now Playing.
    pub fn render_music_rows_serviced(
        &self,
        frame: &mut Framebuffer,
        rows: [&str; 4],
        mut service: impl FnMut(),
    ) {
        frame.bytes.fill(0);
        service();
        if !self.asleep
            && let Some(browser) = &self.music.standalone
        {
            standalone_music(frame, self, browser, rows, &mut service);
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
            self.render_music_rows_serviced(frame, [""; 4], service);
            return;
        }
        frame.bytes.fill(0);
        music_header(frame, &mut service);
        music_label(frame, MARGIN, 12, status, 20, &mut service);
    }

    /// Whether the selected raw name needs a marquee on the visible list.
    pub fn music_label_overflows(&self, name: &str) -> bool {
        self.music_list_visible()
            && music_tail(list_label(
                name,
                self.music_index() < self.music.directory.folders(),
            )) != 0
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

fn standalone_music(
    frame: &mut Framebuffer,
    ui: &Ui,
    browser: &super::music::Browser,
    rows: [&str; 4],
    service: &mut dyn FnMut(),
) {
    let music = &ui.music;
    if browser.now_playing {
        let title: &[u8] = match music.now {
            Some(Transport::Playing) => b"NOW PLAYING",
            Some(Transport::Paused) => b"PAUSED",
            Some(Transport::Failed) => b"AUDIO ERROR",
            _ => b"READY",
        };
        music_text(frame, MARGIN, 0, title, service);
        let (elapsed, duration) = browser.progress.unwrap_or_default();
        if music.now == Some(Transport::Playing) {
            let phase = (elapsed / 400 % 3) as usize;
            for (i, height) in [[2, 4, 6], [4, 6, 2], [6, 2, 4]][phase]
                .into_iter()
                .enumerate()
            {
                frame.fill(117 + i * 3, 7 - height, 2, height, true);
            }
        } else if music.now == Some(Transport::Paused) {
            frame.fill(118, 1, 2, 6, true);
            frame.fill(122, 1, 2, 6, true);
        }
        if browser.volume_ms != 0 {
            let mut buf = [0; 4];
            buf[3] = b'%';
            let len = decimal(u32::from(ui.music_volume()), &mut buf[..3]).len();
            let volume = &buf[3 - len..];
            music_text(frame, 108 - text_width(volume, 1), 0, volume, service);
        }
        let stem = list_label(rows[music.index % 4], false);
        music_label(frame, MARGIN, 12, stem, 20, service);

        let width = RIGHT - MARGIN;
        let filled = if duration == 0 {
            0
        } else {
            (u64::from(elapsed) * width as u64 / u64::from(duration)) as usize
        };
        frame.fill(MARGIN, 21, width, 1, true);
        service();
        for y in [20, 22] {
            frame.fill(MARGIN, y, filled, 1, true);
            service();
        }

        let mut time = [0; 8];
        let position = if browser.progress.is_some() {
            music_time(elapsed, &mut time)
        } else {
            b"--:--"
        };
        music_text(frame, MARGIN, FOOTER_Y, position, service);
        let total = if duration != 0 {
            music_time(duration, &mut time)
        } else {
            b"--:--"
        };
        music_text(
            frame,
            RIGHT - text_width(total, 1),
            FOOTER_Y,
            total,
            service,
        );
        return;
    }
    if browser.list_open() && music.directory.len() != 0 {
        music_rows(frame, ui, &rows, service);
        return;
    }
    music_header(frame, service);
    if browser.root {
        use super::LibraryView;
        let view = LibraryView::ALL[browser.root_index];
        let option = if browser.source {
            if ui.nano {
                &b"SD CARD"[..]
            } else {
                b"LOCAL FOLDER"
            }
        } else {
            menu_dots(frame, LibraryView::ALL.len(), browser.root_index);
            view.label()
        };
        match view {
            LibraryView::Folders => frame.icon(3, 13, 14, &FOLDER_ICON),
            LibraryView::Albums => frame.icon(3, 13, 14, &DISC_ICON),
            LibraryView::Artists => frame.icon(3, 13, 14, &NOTE),
            LibraryView::AllTracks => frame.icon(4, 13, 12, &FILE_ICON),
        }
        music_text(frame, 25, 13, option, service);
        frame.icon(RIGHT - 4, 14, 4, &CHEVRON);
        if !matches!(browser.card, Directory::Loaded { .. }) {
            let message = if !ui.nano && browser.card == Directory::Missing {
                &b"CHOOSE MUSIC FOLDER"[..]
            } else {
                if browser.source || view != LibraryView::Folders {
                    frame.right_text(FOOTER_Y, b"RETRY");
                }
                card_message(browser.card)
            };
            music_text(frame, MARGIN, FOOTER_Y, message, service);
        }
    } else {
        let message = match music.directory {
            Directory::Loaded { .. } => &b"EMPTY LIST"[..],
            directory => card_message(directory),
        };
        frame.text(MARGIN, 12, message, 1, true);
        frame.text(MARGIN, FOOTER_Y, b"CLICK RETRY", 1, true);
    }
}

fn music_header(frame: &mut Framebuffer, service: &mut dyn FnMut()) {
    music_text(frame, MARGIN, 0, b"LIBRARY", service);
    frame.bytes[8 * STRIDE..9 * STRIDE].fill(0xff);
    service();
}

const LIST_X: usize = 15;
// The last advance includes a spacer that can fall just past the panel.
const LIST_ADVANCE: usize = WIDTH - LIST_X + 1;

#[inline(never)]
fn music_rows(frame: &mut Framebuffer, ui: &Ui, rows: &[&str; 4], service: &mut dyn FnMut()) {
    let selected = ui.music_index() % 4;
    let base = ui.music_index() - selected;
    let folders = ui.music.directory.folders();
    let step = ui.music_scroll_step() as usize;
    for (row, &name) in rows.iter().enumerate() {
        if name.is_empty() {
            continue;
        }
        let y = row * 8;
        let folder = base + row < folders;
        frame.icon(
            6,
            y,
            7,
            if folder {
                &[0x38, 0x28, 0x7f, 0x41, 0x41, 0x41, 0x7f]
            } else {
                &[0x7c, 0x46, 0x5f, 0x51, 0x71, 0x41, 0x7f]
            },
        );
        let label = list_label(name, folder);
        let mut skip = 0;
        if row == selected {
            frame.text(0, y, b">", 1, true);
            if step != 0 {
                let tail = music_tail(label);
                skip = ((step + 3) % (tail + 8)).saturating_sub(3).min(tail);
            }
        }
        service();

        let mut x = LIST_X;
        let chars = label.bytes().filter(|&byte| music_leading_byte(byte));
        for (i, byte) in chars.skip(skip).map(music_character).enumerate() {
            if x + advance(byte, 1) > WIDTH + 1 {
                break;
            }
            x = frame.text(x, y, &[byte], 1, true);
            if i % 2 == 1 {
                service();
            }
        }
    }
}

fn music_tail(label: &str) -> usize {
    let mut width = 0;
    let mut chars = label.bytes().filter(|&byte| music_leading_byte(byte));
    while let Some(c) = chars.next_back() {
        width += advance(if c == b'_' { b' ' } else { c }, 1);
        if width > LIST_ADVANCE {
            return 1 + chars.count();
        }
    }
    0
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
        Directory::TooLarge => b"TOO LARGE",
        Directory::Loaded { .. } => b"EMPTY LIST",
    }
}

fn list_label(name: &str, folder: bool) -> &str {
    if !folder
        && let Some((stem, ext)) = name.rsplit_once('.')
        && !stem.is_empty()
        && ["wav", "flac", "mp3"]
            .iter()
            .any(|format| ext.eq_ignore_ascii_case(format))
    {
        return stem;
    }
    name
}

fn label(frame: &mut Framebuffer, x: usize, y: usize, text: &str, limit: usize) {
    music_label(frame, x, y, text, limit, &mut || {});
}

// Skip UTF-8 continuation bytes (0x80..=0xbf) so each scalar gets one glyph.
fn music_leading_byte(byte: u8) -> bool {
    byte as i8 >= -64
}

fn music_character(c: u8) -> u8 {
    match c.to_ascii_uppercase() {
        c @ (b'A'..=b'Z' | b'0'..=b'9' | b' ' | b'-' | b'.' | b'#') => c,
        b'_' => b' ',
        _ => b'?',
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
    let mut chars = text.bytes().filter(|&byte| music_leading_byte(byte));
    let mut bytes = [b' '; 20];
    for byte in bytes.iter_mut().take(limit) {
        let Some(c) = chars.next() else { break };
        *byte = music_character(c);
    }
    if chars.next().is_some() {
        bytes[limit - 3..limit].fill(b'.');
    }
    music_text(frame, x, y, &bytes[..limit], service);
}

fn tone(frame: &mut Framebuffer, ui: &Ui) {
    let step_label: &[u8] = if ui.coarse {
        b"STEP 100 Hz"
    } else {
        b"STEP 1 Hz"
    };
    frame.right_text(0, step_label);
    let mut buffer = [0; 5];
    let digits = decimal(ui.hz, &mut buffer);
    let end = frame.text(MARGIN, 10, digits, 2, true);
    frame.text(end + 2, 16, b"Hz", 1, true);
    frame.icon(RIGHT - 17, 11, 16, signal_icon(ui.signal()));
    footer(frame, b"CLICK STEP");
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
        footer(frame, b"TONE SET");
    } else {
        footer(frame, b"CLICK SET");
    }
}

#[cfg(not(feature = "usb-menu"))]
fn timeout(frame: &mut Framebuffer, ui: &Ui) {
    let seconds = TIMEOUTS[ui.timeout_index] / 1_000;
    if seconds == 0 {
        frame.text(MARGIN, 10, b"ALWAYS ON", 2, true);
    } else {
        let mut buffer = [0; 5];
        let end = frame.text(MARGIN, 10, decimal(seconds, &mut buffer), 2, true);
        frame.text(end + 2, 16, b"SEC", 1, true);
    }
    frame.text(MARGIN, FOOTER_Y, b"CLICK DONE", 1, true);
}

fn footer(frame: &mut Framebuffer, hint: &[u8]) {
    frame.text(MARGIN, FOOTER_Y, hint, 1, true);
    frame.icon(RIGHT - 30, FOOTER_Y, 4, &PLAY);
    frame.right_text(FOOTER_Y, b"PLAY");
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

const CHEVRON: [u16; 7] = [8, 4, 2, 1, 2, 4, 8];
const FOLDER_ICON: [u16; 10] = [
    0x3e00, 0x2200, 0x23ff, 0x2001, 0x2001, 0x2001, 0x2001, 0x2001, 0x2001, 0x3fff,
];
const DISC_ICON: [u16; 11] = [
    0x03f0, 0x0c0c, 0x1002, 0x2001, 0x20c1, 0x2121, 0x20c1, 0x2001, 0x1002, 0x0c0c, 0x03f0,
];
const FILE_ICON: [u16; 11] = [
    0x0ff0, 0x0818, 0x0814, 0x081e, 0x0802, 0x09fa, 0x0802, 0x09fa, 0x0802, 0x0802, 0x0ffe,
];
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

const NOTE: [u16; 15] = [
    0b00000011000000,
    0b00000011100000,
    0b00000010110000,
    0b00000010011000,
    0b00000010001100,
    0b00000010000100,
    0b00000010000100,
    0b00000010001000,
    0b00000010000000,
    0b00111110000000,
    0b01111110000000,
    0b11111110000000,
    0b11111100000000,
    0b01111000000000,
    0b00110000000000,
];

const SCREEN: [u16; 15] = [
    0b00000000000000,
    0b00000000000000,
    0b01111111111110,
    0b11000000000011,
    0b10000000000001,
    0b10010101010001,
    0b10000000000001,
    0b10010010100001,
    0b10000000000001,
    0b11000000000011,
    0b01111111111110,
    0b00000000000000,
    0b00000111100000,
    0b00011111111000,
    0b00000000000000,
];

// Five pixels per row, most significant pixel at the left.
// Keep one compact table in the RX image, shared by all OLED views.
fn glyph(character: u8) -> [u8; 5] {
    const EXTRA: &[u8] = b"!%#,-./z";
    const FIRST: u8 = b'0';
    const LAST: u8 = b'Z';
    const LEN: usize = (LAST - FIRST + 1) as usize;
    const FONT: [[u8; 5]; LEN + EXTRA.len()] = {
        let mut glyphs = [[0; 5]; LEN + EXTRA.len()];
        let mut i = 0;
        while i < glyphs.len() {
            let rows = glyph_rows(if i < LEN {
                i as u8 + FIRST
            } else {
                EXTRA[i - LEN]
            });
            let mut y = 0;
            while y < 7 {
                let mut x = 0;
                while x < 5 {
                    glyphs[i][x] |= ((rows[y] >> (4 - x)) & 1) << y;
                    x += 1;
                }
                y += 1;
            }
            i += 1;
        }
        glyphs
    };
    let index = if (FIRST..=LAST).contains(&character) {
        usize::from(character - FIRST)
    } else if let Some(i) = EXTRA.iter().position(|&c| c == character) {
        LEN + i
    } else {
        return [0; 5];
    };
    FONT[index]
}

const fn glyph_rows(character: u8) -> [u8; 7] {
    match character {
        b':' => [0, 0, 4, 0, 4, 0, 0],
        b'0' => [14, 17, 17, 17, 17, 17, 14],
        b'1' => [4, 12, 4, 4, 4, 4, 14],
        b'2' => [14, 17, 1, 2, 4, 8, 31],
        b'3' => [30, 1, 1, 14, 1, 1, 30],
        b'4' => [2, 6, 10, 18, 31, 2, 2],
        b'5' => [31, 16, 16, 30, 1, 1, 30],
        b'6' => [14, 16, 16, 30, 17, 17, 14],
        b'7' => [31, 1, 2, 4, 8, 8, 8],
        b'8' => [14, 17, 17, 14, 17, 17, 14],
        b'9' => [14, 17, 17, 15, 1, 1, 14],
        b'A' => [14, 17, 17, 31, 17, 17, 17],
        b'B' => [30, 17, 17, 30, 17, 17, 30],
        b'C' => [14, 17, 16, 16, 16, 17, 14],
        b'D' => [30, 17, 17, 17, 17, 17, 30],
        b'E' => [31, 16, 16, 30, 16, 16, 31],
        b'F' => [31, 16, 16, 30, 16, 16, 16],
        b'G' => [14, 17, 16, 23, 17, 17, 15],
        b'H' => [17, 17, 17, 31, 17, 17, 17],
        b'I' => [14, 4, 4, 4, 4, 4, 14],
        b'J' => [7, 2, 2, 2, 2, 18, 12],
        b'K' => [17, 18, 20, 24, 20, 18, 17],
        b'L' => [16, 16, 16, 16, 16, 16, 31],
        b'M' => [17, 27, 21, 21, 17, 17, 17],
        b'N' => [17, 25, 21, 19, 17, 17, 17],
        b'O' => [14, 17, 17, 17, 17, 17, 14],
        b'P' => [30, 17, 17, 30, 16, 16, 16],
        b'Q' => [14, 17, 17, 17, 21, 18, 13],
        b'R' => [30, 17, 17, 30, 20, 18, 17],
        b'S' => [15, 16, 16, 14, 1, 1, 30],
        b'T' => [31, 4, 4, 4, 4, 4, 4],
        b'U' => [17, 17, 17, 17, 17, 17, 14],
        b'V' => [17, 17, 17, 17, 17, 10, 4],
        b'W' => [17, 17, 17, 21, 21, 21, 10],
        b'X' => [17, 17, 10, 4, 10, 17, 17],
        b'>' => [16, 8, 4, 2, 4, 8, 16],
        b'/' => [1, 1, 2, 4, 8, 16, 16],
        b'-' => [0, 0, 0, 31, 0, 0, 0],
        b'.' => [0, 0, 0, 0, 0, 12, 12],
        b',' => [0, 0, 0, 0, 6, 4, 8],
        b'!' => [4, 4, 4, 4, 4, 0, 4],
        b'?' => [14, 17, 1, 2, 4, 0, 4],
        b'Y' => [17, 17, 10, 4, 4, 4, 4],
        b'Z' => [31, 1, 2, 4, 8, 16, 31],
        b'z' => [0, 0, 31, 2, 4, 8, 31],
        b'%' => [25, 26, 2, 4, 8, 11, 19],
        b'#' => [10, 10, 31, 10, 31, 10, 10],
        _ => [0; 7],
    }
}

#[test]
fn packed_font_preserves_every_glyph() {
    for byte in 0..=u8::MAX {
        for (x, column) in glyph(byte).into_iter().enumerate() {
            for (y, row) in glyph_rows(byte).into_iter().enumerate() {
                assert_eq!((column >> y) & 1, (row >> (4 - x)) & 1, "byte {byte}");
            }
        }
    }
}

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
