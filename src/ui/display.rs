use super::{Directory, NOTES, Page, Tool, Transport, Ui, nearest_note};
use super::{HomeItem, LiveTool, SETTINGS, UsbMode, UsbStatus};
use crate::signal::Signal;
use crate::signal::{BENCH_DURATION_MS, bench_stage_label};

mod font;

use font::{glyph, music_character};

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
        Page::Home => home(frame, ui),
        Page::Tools => tool_card(frame, ui),
        Page::Settings | Page::EditSetting => settings(frame, ui),
        Page::Tool(Tool::Usb) | Page::UsbStatus => usb(frame, ui),
        Page::Tool(Tool::Notes) => {
            header(frame, b"NOTES");
            notes(frame, ui);
            active_tone(frame, ui.hz, true, RIGHT);
        }
        Page::Tool(Tool::Tone) | Page::TuneWave => {
            header(frame, ui.choice().map_or(tool.title(), |(name, _)| name));
            tone(frame, ui);
        }
        Page::Tool(Tool::Bench) => bench(frame, ui),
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
        Page::Tool(Tool::Screen) => unreachable!(),
        Page::Tool(_) => {
            let title = tool.title();
            let title = if tool == Tool::Stereo {
                b"STEREO"
            } else {
                title
            };
            header(frame, title);
            details(frame, ui);
            let (name, _) = ui.choice().unwrap();
            frame.text(MARGIN, 10, name, 2, true);
            // Detail screens also have a right-aligned value.
            dots(frame, ui.options().len(), ui.choices[tool as usize], 54, 4);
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
    let Some(elapsed) = ui.bench_elapsed else {
        frame.right_text(0, b"30 SEC");
        frame.text(MARGIN, 10, b"READY", 2, true);
        footer(frame, ui, b"BACK");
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
    match ui.tool() {
        Tool::Noise => frame.right_text(0, b"2 SEC"),
        Tool::Sweep => frame.right_text(0, b"20-20K 10S"),
        Tool::Stereo if !ui.nano => frame.right_text(0, b"1K 2S"),
        Tool::Stereo => frame.right_text(0, b"1K Hz"),
        _ => active_tone(frame, ui.hz, false, RIGHT),
    }
}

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
    header(frame, b"TOOLS");
    menu_dots(frame, Ui::TOOLS_LEN, ui.tools_index);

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
        Tool::Usb => {
            usb_icon(frame);
            b"SELECT USB MODE"
        }
    };

    let right = RIGHT - Ui::TOOLS_LEN * 4 - 4;
    match tool {
        Tool::Bench => (),
        Tool::Music | Tool::Screen => (),
        Tool::Usb => (),
        Tool::Noise | Tool::Sweep | Tool::Stereo => {
            let value: &[u8] = match tool {
                Tool::Sweep => b"10 SEC",
                Tool::Stereo if ui.nano => b"1K Hz",
                _ => b"2 SEC",
            };
            frame.text(right - text_width(value, 1), 0, value, 1, true);
        }
        Tool::Notes if ui.nano => active_tone(frame, NOTES[nearest_note(ui.hz)], false, right),
        _ => active_tone(frame, ui.hz, false, right),
    }
    card_labels(frame, tool.title(), subtitle);
}

fn card_labels(frame: &mut Framebuffer, title: &[u8], subtitle: &[u8]) {
    frame.text(25, 13, title, 1, true);
    frame.text(25, 24, subtitle, 1, true);
    frame.icon(RIGHT - 4, 14, 4, &CHEVRON);
}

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
            UsbMode::Control => b"REMOTE CONTROL",
            UsbMode::Dac => b"COMPUTER AUDIO",
            UsbMode::File => b"SD CARD ACCESS",
        };
        (mode, subtitle)
    };
    let (title, width, icon): (&[u8], usize, &[u16]) = match mode {
        UsbMode::Control => (b"USB CONTROL", 14, &SCREEN),
        UsbMode::Dac => (b"USB DAC", 16, &WAVE),
        UsbMode::File => (b"USB FILE", 12, &FILE_ICON),
    };
    if ui.page == Page::UsbStatus && mode == UsbMode::File {
        header(frame, title);
        frame.right_text(0, subtitle);
        if ui.usb.status == UsbStatus::Connected {
            frame.text(MARGIN, 12, b"EJECT ON HOST", 1, true);
            frame.text(MARGIN, FOOTER_Y, b"THEN HOLD WHEEL", 1, true);
        } else {
            frame.right_text(FOOTER_Y, b"HOLD WHEEL");
        }
        return;
    }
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
    dots(frame, count, selected, RIGHT - count * 4, 4);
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
            Directory::TooDeep => b"FOLDER TOO DEEP",
            Directory::Reading => b"READING",
            Directory::Unavailable => b"UNAVAILABLE",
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
    /// Visible hold step, or zero when the current frame has no preview.
    pub fn hold_preview_step(&self) -> u8 {
        let step = self.wheel_preview;
        if self.asleep
            || step > 4
            || self.page == Page::Home
                && (self.music.standalone.is_none() || self.music_playing_index().is_none())
        {
            return 0;
        }
        step
    }

    /// Replace the top line in a previously rendered frame.
    pub fn render_hold_preview(&self, frame: &mut Framebuffer) {
        let step = self.hold_preview_step();
        if step == 0 {
            return;
        }
        let label: &[u8] = if self.page == Page::Home {
            b"NOW PLAYING"
        } else if self.page == Page::EditSetting {
            b"CANCEL"
        } else if self.music_now_playing() || self.live_tool != super::LiveTool::Idle {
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
        frame.bytes[..7 * STRIDE].fill(0);
        frame.text(MARGIN, 0, label, 1, true);
        for segment in 0..usize::from(step) {
            frame.fill(80 + 12 * segment, 5, 11, 1, true);
        }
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
        music_header(frame, &mut service);
        music_label(frame, MARGIN, 12, status, 20, &mut service);
        if self.wheel_preview != 0 {
            self.render_hold_preview(frame);
            service();
        }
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
        let x = if self.music_now_playing() && !self.asleep {
            0
        } else if self.music_list_visible() {
            LIST_X
        } else {
            return 0;
        };
        let folder = x != 0 && self.music_index() < self.music.directory.folders();
        music_tail(list_label(name, folder), x)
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
            parent: core::str::from_utf8(super::LibraryView::ALL[browser.root_index].label())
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
        if matches!(browser.card, Directory::Loaded { .. }) {
            frame.icon(RIGHT - 4, 14, 4, &CHEVRON);
        } else {
            let hint: &[u8] = match browser.card {
                Directory::Missing if !ui.nano => b"CHOOSE MUSIC FOLDER",
                Directory::Missing => b"INSERT SD THEN CLICK",
                Directory::Unreadable => b"READ ERR CLICK RETRY",
                status => card_message(status),
            };
            music_text(frame, MARGIN, FOOTER_Y, hint, service);
        }
    } else {
        let directory = music.directory;
        music_text(frame, MARGIN, 12, card_message(directory), service);
        if directory != Directory::Reading {
            let hint: &[u8] = if directory.can_retry() && ui.transport().is_none() {
                b"CLICK TO RETRY"
            } else {
                b"BACK"
            };
            music_text(frame, MARGIN, FOOTER_Y, hint, service);
        }
    }
}

fn now_playing(
    frame: &mut Framebuffer,
    ui: &Ui,
    browser: &super::music::Browser,
    title: &str,
    secondary: &str,
    service: &mut dyn FnMut(),
) {
    const PLAY: [u16; 7] = [0x20, 0x30, 0x3c, 0x3f, 0x3c, 0x30, 0x20];
    const PAUSE: [u16; 7] = [0x33; 7];
    music_marquee(
        frame,
        0,
        0,
        list_label(title, false),
        ui.music_scroll_step() as usize,
        service,
    );

    if let Some(icon) = match ui.music.now {
        Some(Transport::Playing) => Some(&PLAY),
        Some(Transport::Paused) => Some(&PAUSE),
        _ => None,
    } {
        frame.icon(119, 9, 6, icon);
    }
    if ui.music.now == Some(Transport::Failed) {
        music_text(frame, MARGIN, 9, b"AUDIO ERROR", service);
        if browser.can_skip() {
            music_text(frame, MARGIN, FOOTER_Y, b"ROCKER SKIP", service);
        }
        frame.right_text(FOOTER_Y, b"BACK");
        return;
    } else if ui.volume_ms != 0 {
        listening_volume(frame, ui, service);
    } else {
        let mut x = MARGIN;
        for (i, byte) in music_characters(visible_music_label(secondary)).enumerate() {
            if x + advance(byte, 1) > 117 {
                break;
            }
            x = frame.text(x, 9, &[byte], 1, true);
            if i % 2 != 0 {
                service();
            }
        }
    }

    // Two independent strips, separated at the center, above the timeline.
    if ui.music.now == Some(Transport::Playing) {
        for (x, width) in [MARGIN, 66].into_iter().zip(browser.meters) {
            frame.fill(x, 17, usize::from(width), 2, true);
            service();
        }
    }

    let (elapsed, duration) = browser.progress.unwrap_or_default();
    let filled = super::music::progress_pixels(elapsed, duration, RIGHT - MARGIN);
    frame.fill(MARGIN, 21, RIGHT - MARGIN, 1, true);
    service();
    for y in [20, 22] {
        frame.fill(MARGIN, y, filled, 1, true);
        service();
    }

    music_clocks(frame, browser.progress, browser.format, service);
}

fn listening_volume(frame: &mut Framebuffer, ui: &Ui, service: &mut dyn FnMut()) {
    const START: usize = 14;
    const BAR: usize = 70;
    const SPEAKER: [u16; 7] = [8, 26, 41, 105, 41, 26, 8];
    let volume = ui.music_volume();
    let cap = ui.volume_limit();
    let end = START + usize::from(cap) * BAR / 100;
    frame.icon(MARGIN, 9, 7, &SPEAKER);
    frame.fill(START, 12, BAR + 1, 1, true);
    frame.fill(START, 10, usize::from(volume) * BAR / 100, 5, true);
    frame.fill(end, 9, 1, 7, true);
    service();
    let mut buffer = [0; 4];
    let label: &[u8] = match volume {
        0 => b"MUTE",
        n if n == cap => b"MAX",
        _ => volume_label(ui, &mut buffer),
    };
    music_text(frame, 89, 9, label, service);
}

fn music_header(frame: &mut Framebuffer, service: &mut dyn FnMut()) {
    music_text(frame, MARGIN, 0, b"LIBRARY", service);
    frame.bytes[8 * STRIDE..9 * STRIDE].fill(0xff);
    service();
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
    let mut pager = [0; 21];
    let mut start = pager.len();
    if context.position != 0 {
        if context.total != 0 {
            start -= decimal(context.total, &mut pager).len() + 1;
            pager[start] = b'/';
        }
        start -= decimal(context.position, &mut pager[..start]).len();
    }
    let right = RIGHT - (pager.len() - start) * 5;
    let playing = matches!(ui.transport(), Some(Transport::Playing | Transport::Paused));
    let paused = ui.transport() == Some(Transport::Paused);
    let marker = if paused {
        &[5, 5, 5]
    } else {
        &[4, 6, 7, 6, 4][..]
    };
    let active = context.active.filter(|&i| i < 3);
    let offscreen = playing && active.is_none();
    browser_caption(
        frame,
        MARGIN,
        right - if offscreen { 6 } else { 1 },
        music_characters(context.parent),
        service,
    );
    if offscreen {
        frame.icon(right - 5, 0, 3, marker);
    }
    browser_caption(frame, right, WIDTH, pager[start..].iter().copied(), service);

    let (elapsed, duration) = browser.progress.unwrap_or_default();
    let playhead = super::music::progress_pixels(elapsed, duration, 128);
    frame.bytes[5 * STRIDE..6 * STRIDE].fill(0x55);
    let line = &mut frame.bytes[6 * STRIDE..7 * STRIDE];
    for (i, byte) in line.iter_mut().enumerate() {
        let bits = playhead.saturating_sub(i * 8).min(8);
        *byte = (0xff00u16 >> bits) as u8;
    }
    service();

    let selected = (ui.music_index() as i32 - ui.music_viewport_start()) as usize;
    let step = ui.music_scroll_step() as usize;
    let mut y = 7;
    for (row, (&name, kind)) in rows.iter().zip(context.kinds).enumerate() {
        let focused = row == selected;
        let text_y = y + usize::from(focused);
        if !name.is_empty() {
            let icon: &[u16] = match kind {
                MusicRow::Folder => &[0x38, 0x28, 0x7f, 0x41, 0x41, 0x41, 0x7f],
                MusicRow::Artist => &[0x1c, 0x14, 0x1c, 0, 0x3e, 0x22, 0x3e],
                MusicRow::Album => &[0x1c, 0x22, 0x49, 0x55, 0x49, 0x22, 0x1c],
                MusicRow::Track => &[0x06, 0x06, 0x0a, 0x08, 0x38, 0x78, 0x30],
            };
            if playing && active == Some(row as u8) {
                frame.icon(4, text_y + 1, 3, marker);
            } else {
                frame.icon(2, text_y, 7, icon);
            }
            service();
            music_marquee(
                frame,
                LIST_X,
                text_y,
                list_label(name, !matches!(kind, MusicRow::Track)),
                if focused { step } else { 0 },
                service,
            );
            if focused {
                for line in frame.bytes[y * STRIDE..(y + 9) * STRIDE].chunks_mut(STRIDE) {
                    for byte in line {
                        *byte = !*byte;
                    }
                    service();
                }
            }
        }
        y += if focused { 10 } else { 8 };
    }
}

fn browser_caption(
    frame: &mut Framebuffer,
    mut x: usize,
    right: usize,
    text: impl Iterator<Item = u8>,
    service: &mut dyn FnMut(),
) {
    for character in text {
        let width = if matches!(character, b'M' | b'W' | b'V') {
            5
        } else {
            4
        };
        if x + width > right {
            break;
        }
        for (y, bits) in font::caption(character).iter().enumerate() {
            for dx in 0..width {
                frame.set(x + dx, y, bits & (1 << (width - 1 - dx)) != 0);
            }
        }
        x += width + 1;
        service();
    }
}

#[inline(never)]
fn music_marquee(
    frame: &mut Framebuffer,
    mut x: usize,
    y: usize,
    label: &str,
    step: usize,
    service: &mut dyn FnMut(),
) {
    let tail = music_tail(label, x);
    if let Some(offset) = marquee_offset(step, tail) {
        let left = x;
        let mut cursor = x as isize - offset as isize;
        for (i, byte) in music_characters(label).enumerate() {
            if cursor >= WIDTH as isize {
                break;
            }
            let next = cursor + advance(byte, 1) as isize;
            if next > left as isize && byte != b' ' {
                if cursor >= left as isize && next <= WIDTH as isize + 1 {
                    frame.text(cursor as usize, y, &[byte], 1, true);
                } else {
                    // Clip the two edge glyphs without touching the row icon.
                    for (dx, &bits) in glyph(byte).iter().enumerate() {
                        let column = (cursor + dx as isize) as usize;
                        if (left..WIDTH).contains(&column) {
                            for dy in 0..7 {
                                frame.set(column, y + dy, bits & (1 << dy) != 0);
                            }
                        }
                    }
                }
            }
            cursor = next;
            if i % 2 == 1 {
                service();
            }
        }
        return;
    }
    let compact = tail != 0;
    let mut chars = music_characters(label);
    let mut suffix = [0; 7];
    let mut head_end = WIDTH + 1;
    if compact {
        for slot in suffix.iter_mut().rev() {
            *slot = chars.next_back().unwrap_or(b' ');
            head_end -= advance(*slot, 1);
        }
        head_end -= 6;
    }
    let mut pair = false;
    for byte in chars {
        if compact && x + advance(byte, 1) > head_end {
            for offset in [0, 2, 4] {
                frame.set(x + offset, y + 6, true);
            }
            music_text(frame, x + 6, y, &suffix, service);
            break;
        }
        if x + advance(byte, 1) > WIDTH + 1 {
            break;
        }
        x = frame.text(x, y, &[byte], 1, true);
        if pair {
            service();
        }
        pair = !pair;
    }
}

fn marquee_offset(step: usize, tail: usize) -> Option<usize> {
    let pixel = step.checked_sub(1)?;
    // Hold the aligned end for 24 ticks, then restore the compact label.
    (tail != 0 && pixel < tail + 24).then_some(pixel.min(tail))
}

fn music_tail(label: &str, x: usize) -> usize {
    let width: usize = music_characters(label).map(|c| advance(c, 1)).sum();
    width.saturating_sub(WIDTH + 1 - x)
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
    let total_x = RIGHT + 1 - 6 * total.len();
    let start = MARGIN + 6 * elapsed.len() + 1;
    let space = total_x - start - 1;
    let format: &[u8] = match format {
        Some(MusicFormat::Flac16) if space >= 42 => b"FLAC 16",
        Some(MusicFormat::Flac24) if space >= 42 => b"FLAC 24",
        Some(MusicFormat::Flac16 | MusicFormat::Flac24) => b"FLAC",
        Some(MusicFormat::Mp3) => b"MP3",
        Some(MusicFormat::WavPcm16Stereo48k) if space >= 36 => b"WAV 16",
        Some(MusicFormat::WavPcm16Stereo48k) => b"WAV",
        None => b"",
    };
    let format_x = (WIDTH / 2 - 3 * format.len())
        .max(start)
        .min(total_x - 1 - 6 * format.len());
    music_text(frame, MARGIN, FOOTER_Y, elapsed, service);
    music_text(frame, format_x, FOOTER_Y, format, service);
    music_text(frame, total_x, FOOTER_Y, total, service);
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

fn music_characters(label: &str) -> impl DoubleEndedIterator<Item = u8> + '_ {
    label.chars().filter_map(|c| {
        Some(match c {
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
    let step_label: &[u8] = if ui.coarse {
        b"STEP 100 Hz"
    } else {
        b"STEP 1 Hz"
    };
    if ui.page == Page::Tool(Tool::Tone) && ui.live_tool != LiveTool::Idle {
        frame.right_text(
            0,
            if ui.coarse {
                b"WHEEL 100HZ"
            } else {
                b"WHEEL 1HZ"
            },
        );
    } else {
        frame.right_text(0, step_label);
    }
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
    buffer[3] = b'%';
    let len = decimal(u32::from(ui.music_volume()), &mut buffer[..3]).len();
    &buffer[3 - len..]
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
