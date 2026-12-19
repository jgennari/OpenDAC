//! Single foreground PCM queue. SD polling can drain published samples while
//! the reader owns a separate 512-byte staging buffer.
use super::ack;
use core::cell::RefCell;
use echolab_board::stream::music::Gain;
pub type Shared = &'static RefCell<Pcm>;
pub const CAP: usize = 8192;
#[cfg(feature = "live-flac")]
pub const COMPRESSED_CAP: usize = 32768;
pub struct Pcm {
    pub usb: super::usb::Usb,
    data: &'static mut [u8; CAP],
    #[cfg(feature = "live-flac")]
    compressed_data: Option<&'static mut [u8; COMPRESSED_CAP]>,
    #[cfg(feature = "live-flac")]
    compressed: bool,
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
            #[cfg(feature = "live-flac")]
            compressed_data: None,
            #[cfg(feature = "live-flac")]
            compressed: false,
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
        #[cfg(feature = "live-flac")]
        {
            self.compressed = false;
        }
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
    #[cfg(feature = "live-flac")]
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
        self.compressed = true;
    }

    pub fn capacity(&self) -> usize {
        #[cfg(feature = "live-flac")]
        if self.compressed {
            return COMPRESSED_CAP;
        }
        CAP
    }

    fn data(&mut self) -> &mut [u8] {
        #[cfg(feature = "live-flac")]
        if self.compressed {
            return &mut self.compressed_data.as_mut().unwrap()[..];
        }
        &mut self.data[..]
    }

    pub fn publish(&mut self, src: &[u8]) {
        let cap = self.capacity();
        let at = (self.head + self.len) & (cap - 1);
        let n = src.len().min(cap - at);
        let data = self.data();
        data[at..at + n].copy_from_slice(&src[..n]);
        data[..src.len() - n].copy_from_slice(&src[n..]);
        self.len += src.len();
    }
    #[cfg(feature = "live-player")]
    pub fn produce(&mut self, max: usize, output: impl FnOnce(&mut [u8]) -> usize) -> usize {
        let cap = self.capacity();
        let tail = (self.head + self.len) & (cap - 1);
        let space = max.min(cap - self.len).min(cap - tail);
        let n = output(&mut self.data()[tail..tail + space]);
        self.len += n;
        n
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
    #[cfg(feature = "live-flac")]
    pub fn service_refill(&mut self) -> Result<(), ()> {
        self.pump();
        if self.error == 0 { Ok(()) } else { Err(()) }
    }

    #[cfg(feature = "live-player")]
    fn feed(&mut self) -> Result<u32, u8> {
        if self.paused || self.fade != 0 || self.len < 64 {
            return ack::feed_music(|| self.frame());
        }
        let data = if self.compressed {
            &self.compressed_data.as_ref().unwrap()[..]
        } else {
            &self.data[..]
        };
        let mask = data.len() - 1;
        ack::feed_music(|| {
            let i = self.head;
            // SAFETY: both linker-owned rings are word-aligned, and both
            // the head and the queued frames are always multiples of four.
            let packed = unsafe { data.as_ptr().add(i).cast::<u32>().read() };
            self.head = (i + 4) & mask;
            self.len -= 4;
            self.sent += 1;
            let frame = [packed as i16, (packed >> 16) as i16];
            self.last = self.gain.apply(frame);
            self.last
        })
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
        }
        self.error != 0 || self.silence >= 16
    }
}
