//! Bounded MPEG Layer III streaming with native and legacy 48 kHz PCM output.

use echolab::metadata::Tags;

const NATIVE_SAMPLES: usize = 1152 * 2;
const MAX_FRAME: usize = 1441;
const STATE_BYTES: usize = 24000;
const SCALE: i32 = 1920; // 48 kHz / 25. All MPEG rates are multiples of 25.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Invalid;

#[derive(Clone, Copy)]
struct Header {
    bytes: usize,
    channels: usize,
    rate: u32,
    samples: u32,
    kbps: u32,
    side: usize,
    crc: usize,
}

impl Header {
    fn parse(buf: &[u8]) -> Option<Self> {
        let &[a, b, c, d] = buf.first_chunk::<4>()?;
        let version = (b >> 3) & 3;
        if a != 255 || b & 0xe6 != 0xe2 || version == 1 {
            return None;
        }
        let mpeg1 = version == 3;
        let rates = [44100, 48000, 32000];
        let rate = *rates.get(usize::from((c >> 2) & 3))? >> (3 - version).min(2);
        const MPEG1: [u32; 14] = [
            32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ];
        const MPEG2: [u32; 14] = [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
        let kbps =
            *if mpeg1 { &MPEG1 } else { &MPEG2 }.get(usize::from((c >> 4).checked_sub(1)?))?;
        let mono = d >> 6 == 3;
        let side = match (mpeg1, mono) {
            (true, false) => 32,
            (true, true) | (false, false) => 17,
            (false, true) => 9,
        };
        let crc = if b & 1 == 0 { 2 } else { 0 };
        let samples = if mpeg1 { 1152 } else { 576 };
        let bytes = (125 * kbps * samples / rate + u32::from((c >> 1) & 1)) as usize;
        (bytes >= 4 + side + crc && bytes <= MAX_FRAME).then_some(Self {
            bytes,
            channels: if mono { 1 } else { 2 },
            rate,
            samples,
            kbps,
            side,
            crc,
        })
    }

    fn stream_info(self, frame: &[u8]) -> Option<StreamInfo> {
        // LAME writes the VBR tag at the unprotected position even
        // when an ordinary audio frame carries CRC before its side info.
        let xing = [4 + self.side, 4 + self.side + self.crc]
            .into_iter()
            .filter_map(|offset| frame.get(offset..))
            .find(|tag| tag.starts_with(b"Xing") || tag.starts_with(b"Info"));
        if let Some(xing) = xing {
            let flags = word(xing, 4).unwrap_or(0);
            let count = if flags & 1 != 0 { word(xing, 8) } else { None };
            let at = 8
                + usize::from(flags & 1 != 0) * 4
                + usize::from(flags & 2 != 0) * 4
                + usize::from(flags & 4 != 0) * 100
                + usize::from(flags & 8 != 0) * 4;
            let (delay, padding) = xing
                .get(at..at + 24)
                .filter(|tag| {
                    tag.starts_with(b"LAME") || tag.starts_with(b"Lavc") || tag.starts_with(b"Lavf")
                })
                .map_or((0, 0), |tag| {
                    let delay = (u32::from(tag[21]) << 4) | u32::from(tag[22] >> 4);
                    let padding = (u32::from(tag[22] & 15) << 8) | u32::from(tag[23]);
                    if padding >= 529 {
                        (delay + 529, padding - 529)
                    } else {
                        (0, 0)
                    }
                });
            return Some(StreamInfo {
                count,
                delay,
                padding,
                skip_header: true,
            });
        }
        if frame.get(36..40) == Some(b"VBRI") {
            return Some(StreamInfo {
                count: word(frame, 50),
                delay: 0,
                padding: 0,
                skip_header: false,
            });
        }
        None
    }
}

struct StreamInfo {
    count: Option<u32>,
    delay: u32,
    padding: u32,
    skip_header: bool,
}

impl StreamInfo {
    fn playable_frames(&self, samples: u32) -> Option<u64> {
        let total = u64::from(self.count?) * u64::from(samples);
        let playable = total.saturating_sub(u64::from(self.delay + self.padding));
        (playable != 0).then_some(playable)
    }
}

#[cfg(feature = "audio-engine-output-irq")]
/// First frame prefix through the longest Xing/LAME gapless fields.
pub const DURATION_PREFIX: usize = 182;

#[cfg(feature = "audio-engine-output-irq")]
/// Source rate and total output frames. Untagged CBR uses the first frame's
/// bitrate and rounds the byte count to the nearest complete MPEG frame.
pub fn playback_duration(prefix: &[u8], bytes_left: u32) -> Option<(u32, u32)> {
    let header = Header::parse(prefix)?;
    if bytes_left < header.bytes as u32 {
        return None;
    }
    let prefix = &prefix[..prefix.len().min(header.bytes)];
    let info = header.stream_info(prefix);
    let frames = info
        .as_ref()
        .and_then(|info| info.playable_frames(header.samples))
        .unwrap_or_else(|| {
            let bytes = bytes_left
                - if info.as_ref().is_some_and(|info| info.skip_header) {
                    header.bytes as u32
                } else {
                    0
                };
            let numerator = u64::from(bytes) * u64::from(header.rate);
            let denominator = u64::from(125 * header.kbps * header.samples);
            ((numerator + denominator / 2) / denominator) * u64::from(header.samples)
        });
    let output = if matches!(header.rate, 44_100 | 48_000) {
        frames
    } else {
        (frames * 48_000).div_ceil(u64::from(header.rate))
    };
    Some((header.rate, output.min(u64::from(u32::MAX)) as u32))
}

fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(*data.get(at..)?.first_chunk()?))
}

fn synchsafe(data: [u8; 4]) -> Option<u32> {
    data.into_iter().try_fold(0, |value, byte| {
        (byte < 128).then_some((value << 7) | u32::from(byte))
    })
}

/// Identify the first audio offset from an initial sector or playback probe.
pub fn audio_start(prefix: &[u8], size: u32) -> Option<u32> {
    if prefix.starts_with(b"ID3") {
        let h = prefix.first_chunk::<10>()?;
        if !(2..=4).contains(&h[3]) || h[4] == 255 {
            return None;
        }
        let start = 10
            + synchsafe(h[6..10].try_into().ok()?)?
            + if h[3] == 4 && h[5] & 16 != 0 { 10 } else { 0 };
        (size >= start + 4).then_some(start)
    } else {
        let header = Header::parse(prefix)?;
        (size >= header.bytes as u32).then_some(0)
    }
}

pub(crate) fn first_header_rate(header: &[u8; 4], bytes_left: u32) -> Option<u32> {
    let header = Header::parse(header)?;
    (header.bytes as u32 <= bytes_left).then_some(header.rate)
}

/// Read complete ID3v2.3/2.4 text frames in the catalog's first sector.
pub fn index_prefix(prefix: &[u8], size: u32) -> Option<Tags<'_>> {
    let start = audio_start(prefix, size)? as usize;
    let mut tags = Tags::default();
    if start == 0 {
        return Some(tags);
    }
    let version = prefix[3];
    // Unsynchronized, extended-header and v2.2 tags still permit playback.
    if version < 3 || prefix[5] & 0xc0 != 0 {
        return Some(tags);
    }
    let tag_end = start
        - if version == 4 && prefix[5] & 16 != 0 {
            10
        } else {
            0
        };
    let mut frames = &prefix[10..tag_end.min(prefix.len())];
    while let Some((header, rest)) = frames.split_first_chunk::<10>() {
        let bytes = header[4..8].try_into().unwrap();
        let count = if version == 4 {
            synchsafe(bytes)
        } else {
            Some(u32::from_be_bytes(bytes))
        };
        let Some((data, tail)) = count.and_then(|n| rest.split_at_checked(n as usize)) else {
            break;
        };
        if data.is_empty() {
            break;
        }
        frames = tail;
        if header[9] != 0 {
            continue;
        }
        let text = match data[0] {
            0 if data[1..].is_ascii() => &data[1..],
            3 => &data[1..],
            _ => continue,
        };
        let mut text = text;
        while let Some(rest) = text.strip_prefix(&[0]) {
            text = rest;
        }
        while let Some(rest) = text.strip_suffix(&[0]) {
            text = rest;
        }
        let Ok(value) = core::str::from_utf8(text) else {
            continue;
        };
        let value = value.trim();
        match &header[..4] {
            b"TIT2" => tags.title = value,
            b"TPE1" => tags.artist = value,
            b"TALB" => tags.album = value,
            b"TPE2" => tags.album_artist = value,
            b"TRCK" => tags.track = id3_number(value),
            b"TPOS" => tags.disc = id3_number(value),
            _ => {}
        }
    }
    Some(tags)
}

#[inline(never)]
fn id3_number(value: &str) -> Option<u16> {
    value
        .split_once('/')
        .map_or(value, |(first, _)| first)
        .parse()
        .ok()
}

#[repr(C, align(8))]
pub struct Workspace {
    state: [u8; STATE_BYTES],
    pcm: [i16; NATIVE_SAMPLES],
    input: [u8; MAX_FRAME],
}

impl Workspace {
    pub const EMPTY: Self = Self {
        state: [0; STATE_BYTES],
        pcm: [0; NATIVE_SAMPLES],
        input: [0; MAX_FRAME],
    };
}

#[allow(unsafe_code)]
mod native {
    use super::Workspace;
    use core::ffi::c_void;

    unsafe extern "C" {
        fn nano_mp3_reset(state: *mut u8);
        fn nano_mp3_decode(
            state: *mut u8,
            input: *const u8,
            bytes: u32,
            pcm: *mut i16,
            service: extern "C" fn(*mut c_void),
            context: *mut c_void,
            period: u32,
        ) -> u32;
    }

    pub(super) fn write_pcm(input: &[i16], output: &mut [u8]) {
        #[cfg(target_endian = "little")]
        {
            // SAFETY: any i16 may be viewed as its two initialized bytes.
            let bytes = unsafe {
                core::slice::from_raw_parts(
                    input.as_ptr().cast::<u8>(),
                    core::mem::size_of_val(input),
                )
            };
            output.copy_from_slice(bytes);
        }
        #[cfg(target_endian = "big")]
        for (sample, bytes) in input.iter().zip(output.chunks_exact_mut(2)) {
            bytes.copy_from_slice(&sample.to_le_bytes());
        }
    }

    pub(super) fn reset(work: &mut Workspace) {
        // SAFETY: the C++ bridge checks the state size and alignment at compile time.
        unsafe { nano_mp3_reset(work.state.as_mut_ptr()) };
    }

    pub(super) fn decode<F: FnMut()>(
        work: &mut Workspace,
        bytes: usize,
        period: u32,
        service: &mut F,
    ) -> u32 {
        extern "C" fn checkpoint<F: FnMut()>(context: *mut c_void) {
            // SAFETY: decode lends the closure for these synchronous calls only.
            unsafe { (&mut *context.cast::<F>())() };
        }
        // SAFETY: the complete checked Layer III frame, decoder state and full
        // 2x1152 output buffer are distinct fields in the caller-owned workspace.
        unsafe {
            nano_mp3_decode(
                work.state.as_mut_ptr(),
                work.input.as_ptr(),
                bytes as u32,
                work.pcm.as_mut_ptr(),
                checkpoint::<F>,
                core::ptr::from_mut(service).cast(),
                period,
            )
        }
    }
}

pub struct Decoder {
    offset: u32,
    filled: usize,
    rate: u32,
    expected_rate: u32,
    duration: u32,
    block: usize,
    start: usize,
    channels: usize,
    phase: i32,
    previous: [i32; 2],
    delay: u32,
    remaining: Option<u64>,
    final_block: bool,
    done: bool,
}

impl Decoder {
    pub const fn new(offset: u32) -> Self {
        Self {
            offset,
            filled: 0,
            rate: 0,
            expected_rate: 0,
            duration: 0,
            block: 0,
            start: 0,
            channels: 0,
            phase: 0,
            previous: [0; 2],
            delay: 0,
            remaining: None,
            final_block: false,
            done: false,
        }
    }

    pub(crate) const fn at_rate(offset: u32, expected_rate: u32) -> Self {
        Self {
            expected_rate,
            ..Self::new(offset)
        }
    }

    pub fn duration(&self) -> Option<u32> {
        (self.duration != 0).then_some(self.duration)
    }

    pub fn finished(&self) -> bool {
        self.done
    }

    pub fn needs_frame(&self) -> bool {
        self.block == 0 && !self.done
    }

    /// At most one source poll or one frame decode per visit. A pending
    /// source returns zero and can be polled again at the same offset.
    #[inline(never)]
    pub fn step(
        &mut self,
        work: &mut Workspace,
        size: u32,
        mut read: impl FnMut(u32, &mut [u8]) -> Result<usize, Invalid>,
        service_period: u32,
        mut service: impl FnMut(),
    ) -> Result<(), Invalid> {
        if !self.needs_frame() {
            return Ok(());
        }
        let left = size.checked_sub(self.offset).ok_or(Invalid)?;
        if left == 0 || left == 128 && self.filled >= 4 && work.input[..3] == *b"TAG" {
            if self.rate == 0 {
                return Err(Invalid);
            }
            self.done = true;
            return Ok(());
        }

        let want = if self.filled < 4 {
            4
        } else {
            Header::parse(&work.input).ok_or(Invalid)?.bytes
        };
        if left < want as u32 {
            return Err(Invalid);
        }
        if self.filled < want {
            let dst = &mut work.input[self.filled..want];
            let count = read(self.offset + self.filled as u32, dst)?;
            if count > dst.len() {
                return Err(Invalid);
            }
            self.filled += count;
            return Ok(());
        }
        let header = Header::parse(&work.input).ok_or(Invalid)?;
        if self.rate == 0 {
            if self.expected_rate != 0 && self.expected_rate != header.rate {
                return Err(Invalid);
            }
            native::reset(work);
            self.rate = header.rate;
            self.duration = ((u64::from(size - self.offset) * 384) / u64::from(header.kbps))
                .min(u64::from(u32::MAX)) as u32;
            if let Some(info) = header.stream_info(&work.input[..want]) {
                if let Some(playable) = info.playable_frames(header.samples) {
                    self.delay = info.delay;
                    self.remaining = Some(playable);
                    self.duration = (playable * 48000)
                        .div_ceil(u64::from(self.rate))
                        .min(u64::from(u32::MAX)) as u32;
                }
                if info.skip_header {
                    self.consume(want);
                    return Ok(());
                }
            }
        } else if self.rate != header.rate {
            return Err(Invalid);
        }
        let decoded = native::decode(work, want, service_period, &mut service);
        self.consume(want);
        if decoded != header.samples {
            return Err(Invalid);
        }
        self.channels = header.channels;
        let skip = self.delay.min(decoded);
        self.delay -= skip;
        let mut block = decoded - skip;
        self.final_block = self.offset == size;
        if let Some(remaining) = &mut self.remaining {
            block = u64::from(block).min(*remaining) as u32;
            *remaining -= u64::from(block);
            self.final_block |= *remaining == 0;
        }
        self.block = block as usize;
        self.start = skip as usize;
        self.done = self.final_block && block == 0;
        Ok(())
    }

    fn consume(&mut self, bytes: usize) {
        self.offset += bytes as u32;
        self.filled = 0;
    }

    /// Query immediately after a frame step, before draining any of its PCM.
    pub(crate) fn native_frame_counts(&self) -> (usize, Option<u64>) {
        (self.block, self.remaining)
    }

    pub(crate) fn output_native(&mut self, work: &Workspace, dst: &mut [[i32; 2]]) -> usize {
        let count = dst.len().min(self.block);
        if count == 0 {
            return 0;
        }
        let first = self.start * self.channels;
        let end = first + count * self.channels;
        for (samples, frame) in work.pcm[first..end]
            .chunks_exact(self.channels)
            .zip(&mut dst[..count])
        {
            *frame = [
                i32::from(samples[0]) << 16,
                i32::from(samples[self.channels - 1]) << 16,
            ];
        }
        self.start += count;
        self.block -= count;
        self.done = self.final_block && self.block == 0;
        count
    }

    #[inline(never)]
    pub fn output(&mut self, work: &Workspace, dst: &mut [u8]) -> usize {
        if self.block == 0 {
            return 0;
        }
        if self.rate == 48000 && self.channels == 2 {
            let at = self.phase as usize / SCALE as usize;
            let n = (dst.len() / 4).min(self.block - at);
            let start = 2 * (self.start + at);
            let words = &work.pcm[start..start + 2 * n];
            native::write_pcm(words, &mut dst[..4 * n]);
            self.phase += n as i32 * SCALE;
            if at + n == self.block {
                self.block = 0;
                self.done = self.final_block;
                self.phase = 0;
            }
            return n * 4;
        }
        let start = self.start * self.channels;
        let data = &work.pcm[start..start + self.block * self.channels];
        match (self.rate, self.channels) {
            (44100, 2) => self.interpolate::<160, 2>(data, dst, 147),
            (44100, _) => self.interpolate::<160, 1>(data, dst, 147),
            (_, 2) => self.interpolate::<SCALE, 2>(data, dst, (self.rate / 25) as i32),
            (_, _) => self.interpolate::<SCALE, 1>(data, dst, (self.rate / 25) as i32),
        }
    }

    fn interpolate<const DEN: i32, const CHANNELS: usize>(
        &mut self,
        data: &[i16],
        dst: &mut [u8],
        step: i32,
    ) -> usize {
        let last = self.block as i32 - 1;
        let at = |i: i32| {
            let base = i as usize * CHANNELS;
            [i32::from(data[base]), i32::from(data[base + CHANNELS - 1])]
        };
        let mut count = 0;
        let mut i = self.phase.div_euclid(DEN);
        let mut fraction = self.phase - i * DEN;
        for frame in dst.chunks_exact_mut(4) {
            if i > last || !self.final_block && i == last && fraction != 0 {
                break;
            }
            let a = if i < 0 { self.previous } else { at(i) };
            let [left, right] = if fraction == 0 || i == last {
                a
            } else {
                let b = at(i + 1);
                [
                    a[0] + (b[0] - a[0]) * fraction / DEN,
                    a[1] + (b[1] - a[1]) * fraction / DEN,
                ]
            };
            let packed = u32::from(left as u16) | (u32::from(right as u16) << 16);
            frame.copy_from_slice(&packed.to_le_bytes());
            fraction += step;
            if fraction >= DEN {
                fraction -= DEN;
                i += 1;
            }
            count += 4;
        }
        self.phase = i * DEN + fraction;
        if i > last || !self.final_block && i == last && fraction != 0 {
            self.previous = at(last);
            self.phase -= self.block as i32 * DEN;
            self.block = 0;
            self.done = self.final_block;
        }
        count
    }
}
