//! Single foreground PCM queue. SD polling can drain published samples while
//! the reader owns a separate 512-byte staging buffer.
use super::ack;
use core::cell::RefCell;
use echolab_board::stream::music::Gain;
pub type Shared = &'static RefCell<Pcm>;
#[cfg(not(feature = "live-native"))]
pub const CAP: usize = 8192;
// Leave room in the proven 16 KiB scratch for the native player and
// streaming SD state. Compressed fallback still uses its dedicated ring.
#[cfg(feature = "live-native")]
pub const CAP: usize = 4096;
#[cfg(feature = "live-flac")]
pub const COMPRESSED_CAP: usize = 32768;
pub struct Pcm {
    pub usb: super::usb::Usb,
    data: &'static mut [u8; CAP],
    #[cfg(feature = "live-flac")]
    compressed_data: Option<&'static mut [u8; COMPRESSED_CAP]>,
    head: usize,
    pub len: usize,
    pub sent: u32,
    pub active: bool,
    pub end: bool,
    pub paused: bool,
    pub error: u8,
    pub min_words: u32,
    #[cfg(feature = "live-player")]
    pub min_reserve: u16,
    #[cfg(feature = "live-player")]
    pub flac_decode_us: u32,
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
            #[cfg(feature = "live-flac")]
            compressed_data: None,
            head: 0,
            len: 0,
            sent: 0,
            active: false,
            end: false,
            paused: false,
            error: 0,
            min_words: 32,
            #[cfg(feature = "live-player")]
            min_reserve: u16::MAX,
            #[cfg(feature = "live-player")]
            flac_decode_us: 0,
            gain: Gain::new(15),
            last: [0; 2],
            fade: 0,
            silence: 0,
            stalled: 0,
        }
    }
    pub fn reset(&mut self, vol: u8) {
        #[cfg(feature = "live-flac")]
        {
            self.compressed_data = None;
        }
        self.head = 0;
        self.len = 0;
        self.sent = 0;
        self.active = false;
        self.end = false;
        self.paused = false;
        self.error = 0;
        self.min_words = 32;
        #[cfg(feature = "live-player")]
        {
            self.min_reserve = u16::MAX;
            self.flac_decode_us = 0;
        }
        self.gain = Gain::new(vol);
        self.last = [0; 2];
        self.fade = 0;
        self.silence = 0;
        self.stalled = 0;
    }
    #[cfg(all(feature = "live-flac", not(feature = "audio-engine")))]
    pub fn enable_compressed(&mut self) {
        if self.compressed_data.is_none() {
            unsafe extern "C" {
                static mut __flac_ring: [u8; COMPRESSED_CAP];
            }
            // SAFETY: the linker reserves this array exclusively for the one
            // foreground PCM instance in the opt-in compressed playback profile.
            let ring = &raw mut __flac_ring;
            self.compressed_data = Some(unsafe { &mut *ring });
        }
    }

    pub fn capacity(&self) -> usize {
        #[cfg(feature = "live-flac")]
        if self.compressed_data.is_some() {
            return COMPRESSED_CAP;
        }
        CAP
    }

    fn data(&mut self) -> &mut [u8] {
        #[cfg(feature = "live-flac")]
        if let Some(data) = &mut self.compressed_data {
            return &mut data[..];
        }
        &mut self.data[..]
    }

    #[cfg(not(feature = "audio-engine"))]
    pub fn publish(&mut self, src: &[u8]) {
        let cap = self.capacity();
        let at = (self.head + self.len) & (cap - 1);
        let n = src.len().min(cap - at);
        let data = self.data();
        data[at..at + n].copy_from_slice(&src[..n]);
        data[..src.len() - n].copy_from_slice(&src[n..]);
        self.len += src.len();
    }
    #[cfg(all(feature = "live-flac", not(feature = "audio-engine")))]
    pub fn produce(&mut self, max: usize, output: impl FnOnce(&mut [u8]) -> usize) -> usize {
        let cap = self.capacity();
        let tail = (self.head + self.len) & (cap - 1);
        let space = max.min(cap - self.len).min(cap - tail);
        let n = output(&mut self.data()[tail..tail + space]);
        self.len += n;
        n
    }

    #[cfg(not(feature = "audio-engine"))]
    pub fn controls(&mut self, vol: u8, paused: bool) {
        self.gain.set(vol);
        if paused && !self.paused {
            self.fade = 64;
            self.gain.restart();
        }
        self.paused = paused;
    }
    #[cfg(not(feature = "audio-engine"))]
    pub fn drain(&mut self) {
        self.len = 0;
        self.end = true;
        self.paused = false;
    }
    fn frame(&mut self) -> [i16; 2] {
        if self.fade == 0 && !self.paused && self.len >= 4 {
            let i = self.head;
            let data = self.data();
            let &[l0, l1, r0, r1] = data[i..].first_chunk().unwrap();
            self.head = (i + 4) & (data.len() - 1);
            self.len -= 4;
            self.sent += 1;
            let frame = [i16::from_le_bytes([l0, l1]), i16::from_le_bytes([r0, r1])];
            self.last = self.gain.apply(frame);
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
    #[cfg(all(feature = "live-flac", not(feature = "audio-engine")))]
    pub fn service_refill(&mut self) -> Result<(), ()> {
        self.pump();
        if self.error == 0 { Ok(()) } else { Err(()) }
    }

    #[cfg(feature = "live-player")]
    fn feed(&mut self) -> Result<u32, u8> {
        if self.paused || self.fade != 0 || self.len < 64 {
            return ack::feed_music(|| self.frame());
        }
        let data = if let Some(data) = &self.compressed_data {
            &data[..]
        } else {
            &self.data[..]
        };
        let mask = data.len() - 1;
        let mut head = self.head;
        let gain = &mut self.gain;
        let mut last = self.last;
        let result = ack::feed_music(|| {
            // SAFETY: both linker-owned rings are word-aligned, and both
            // the head and the queued frames are always multiples of four.
            // At least 16 frames were queued, enough to fill the entire FIFO.
            let packed = unsafe { data.as_ptr().add(head).cast::<u32>().read() };
            head = (head + 4) & mask;
            let frame = [packed as i16, (packed >> 16) as i16];
            last = gain.apply(frame);
            last
        });
        if head != self.head {
            let consumed = head.wrapping_sub(self.head) & mask;
            self.head = head;
            self.len -= consumed;
            self.sent += (consumed / 4) as u32;
            self.last = last;
        }
        result
    }

    #[inline(never)]
    pub fn pump(&mut self) -> bool {
        if !self.active {
            return false;
        }
        if self.error == 0 {
            #[cfg(feature = "live-player")]
            let service = self.feed();
            #[cfg(not(feature = "live-player"))]
            let service = ack::feed_music(|| self.frame());
            match service {
                Err(e) => self.error = e,
                Ok(n) => {
                    self.min_words = self.min_words.min(n);
                    self.stalled = if n >= 31 { self.stalled + 1 } else { 0 };
                    if self.stalled >= 20000 {
                        self.error = 34;
                    }
                }
            }
            #[cfg(feature = "live-player")]
            if !self.paused && !self.end {
                let reserve = (self.len / 4) as u16;
                if reserve < self.min_reserve {
                    self.min_reserve = reserve;
                }
            }
        }
        self.error != 0 || self.silence >= 16
    }
}
