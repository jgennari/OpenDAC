//! Single foreground PCM queue. SD polling can drain published samples while
//! the reader owns a separate 512-byte staging buffer.
use super::ack;
use core::cell::RefCell;
use echolab_board::stream::music::Gain;
pub type Shared = &'static RefCell<Pcm>;
pub const CAP: usize = 8192;
pub struct Pcm {
    pub usb: super::usb::Usb,
    data: &'static mut [u8; CAP],
    head: usize,
    pub len: usize,
    pub sent: u32,
    pub active: bool,
    pub end: bool,
    pub paused: bool,
    pub error: u8,
    pub min_words: u32,
    gain: Gain,
    last: [i16; 2],
    fade: i32,
    silence: u32,
    stalled: u32,
}
impl Pcm {
    pub fn new(data: &'static mut [u8; CAP]) -> Self {
        Self {
            usb: super::usb::Usb::idle(),
            data,
            head: 0,
            len: 0,
            sent: 0,
            active: false,
            end: false,
            paused: false,
            error: 0,
            min_words: 32,
            gain: Gain::new(15),
            last: [0; 2],
            fade: 0,
            silence: 0,
            stalled: 0,
        }
    }
    pub fn reset(&mut self, vol: u8) {
        self.head = 0;
        self.len = 0;
        self.sent = 0;
        self.active = false;
        self.end = false;
        self.paused = false;
        self.error = 0;
        self.min_words = 32;
        self.gain = Gain::new(vol);
        self.last = [0; 2];
        self.fade = 0;
        self.silence = 0;
        self.stalled = 0;
    }
    pub fn publish(&mut self, src: &[u8]) {
        let at = (self.head + self.len) % CAP;
        let n = src.len().min(CAP - at);
        self.data[at..at + n].copy_from_slice(&src[..n]);
        self.data[..src.len() - n].copy_from_slice(&src[n..]);
        self.len += src.len();
    }
    pub fn controls(&mut self, vol: u8, paused: bool) {
        self.gain.set(vol);
        if paused && !self.paused {
            self.fade = 64;
            self.gain.restart();
        }
        self.paused = paused;
    }
    pub fn drain(&mut self) {
        self.len = 0;
        self.end = true;
        self.paused = false;
    }
    fn frame(&mut self) -> [i16; 2] {
        if self.fade == 0 && !self.paused && self.len >= 4 {
            let i = self.head;
            self.head = (i + 4) % CAP;
            self.len -= 4;
            self.sent += 1;
            self.last = self.gain.apply([
                i16::from_le_bytes([self.data[i], self.data[i + 1]]),
                i16::from_le_bytes([self.data[i + 2], self.data[i + 3]]),
            ]);
            return self.last;
        }
        if self.fade == 0 && !self.paused && !self.end {
            self.error = 41;
        }
        if self.fade == 0 && self.last != [0; 2] {
            self.fade = 64;
        }
        if self.fade > 0 {
            self.fade -= 1;
            if self.fade == 0 {
                self.last = [0; 2];
            }
            return self.last.map(|s| (i32::from(s) * self.fade / 64) as i16);
        }
        if !self.paused {
            self.silence += 1;
        }
        [0; 2]
    }
    #[inline(never)]
    pub fn pump(&mut self) -> bool {
        if !self.active {
            return false;
        }
        if self.error == 0 {
            match ack::feed_music(|| self.frame()) {
                Err(e) => self.error = e,
                Ok(n) => {
                    self.min_words = self.min_words.min(n);
                    self.stalled = if n >= 31 { self.stalled + 1 } else { 0 };
                    if self.stalled >= 20000 {
                        self.error = 34;
                    }
                }
            }
        }
        self.error != 0 || self.silence >= 16
    }
}
