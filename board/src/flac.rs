//! Bounded stereo FLAC decoder with native I²S and 48 kHz PCM16 output.
use opendac::metadata::Tags;

pub const BLOCK: usize = 4608;
const MAX_LPC_ORDER: usize = 32;
const LOOKAHEAD: usize = 80;
// Subframe header, 25-bit side samples, 15-bit coefficients, precision and
// shift, and the first residual partition's method, order and escape width.
const CHANNEL_LOOKAHEAD: usize = (8usize + MAX_LPC_ORDER * (25 + 15) + 9 + 6 + 10).div_ceil(8);
// Keep the 37 KiB arena fixed. Retain 31 samples before each channel
// for FIR windows crossing a frame, plus room to extend the last frame.
const HALF: usize = 16;
const HISTORY: usize = 2 * HALF - 1;
const PLANE: usize = HISTORY + BLOCK + HALF;
const INPUT_BYTES: usize = 1024 - 8 * (HISTORY + HALF);
const FRAME_BYTES: u32 = 48 * 1024;
const STEP_SAMPLES: usize = 32;
const PREDICT_SAMPLES: usize = 16;
const FAST_PREDICT_SAMPLES: usize = 48;
const STEP_INPUT_BYTES: u32 = 48;
// Core B has no foreground audio servicing between polls.
const NATIVE_STEP_SAMPLES: usize = 128;
const NATIVE_STEP_INPUT_BYTES: usize = 256;

#[repr(C)]
pub struct Workspace {
    pcm: [[i32; PLANE]; 2],
    input: [u8; INPUT_BYTES],
}

impl Workspace {
    pub const ZERO: Self = Self {
        pcm: [[0; PLANE]; 2],
        input: [0; INPUT_BYTES],
    };
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Header,
    Channel,
    Constant,
    Verbatim,
    Predict,
    Footer,
    Convert,
    Output,
    Done,
}

#[derive(Default)]
struct Predictor {
    coeff: [i32; MAX_LPC_ORDER],
    order: usize,
    per: usize,
    end: usize,
    shift: u32,
    rice_bits: u32,
    rice: u32,
    raw: u32,
    zeros: u32,
    wide: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Invalid;

type Result<T> = core::result::Result<T, Invalid>;

#[derive(Clone, Copy)]
pub struct StreamInfo {
    pub rate: u32,
    bits: u32,
    min_block: usize,
    max_block: usize,
    samples: u64,
}

impl StreamInfo {
    pub fn parse(prefix: &[u8]) -> Option<Self> {
        if prefix.get(..4)? != b"fLaC"
            || *prefix.get(4)? & 127 != 0
            || prefix.get(5..8)? != [0, 0, 34]
        {
            return None;
        }
        let data = prefix.get(8..42)?;
        let min_block = u16::from_be_bytes([data[0], data[1]]) as usize;
        let max_block = u16::from_be_bytes([data[2], data[3]]) as usize;
        let config = u64::from_be_bytes(data[10..18].try_into().ok()?);
        let rate = (config >> 44) as u32;
        let bits = ((config >> 36) as u32 & 31) + 1;
        (min_block >= 16
            && (min_block..=BLOCK).contains(&max_block)
            && matches!(rate, 44100 | 48000 | 88200 | 96000)
            && (config >> 41) & 7 == 1
            && matches!(bits, 16 | 24))
        .then_some(Self {
            rate,
            bits,
            min_block,
            max_block,
            samples: config & 0xf_ffff_ffff,
        })
    }

    /// PCM frame count for the legacy 48 kHz output.
    pub fn output_frames(self) -> u32 {
        let frames = (self.samples * 48000).div_ceil(u64::from(self.rate));
        frames.min(u64::from(u32::MAX)) as u32
    }

    pub fn bits_per_sample(self) -> u32 {
        self.bits
    }

    pub const fn music_format(self) -> opendac::ui::MusicFormat {
        use opendac::ui::MusicFormat;
        if self.bits == 24 {
            MusicFormat::Flac24
        } else {
            MusicFormat::Flac16
        }
    }

    /// Native stereo frame count when STREAMINFO declares one.
    pub fn source_frames(self) -> Option<u64> {
        (self.samples != 0).then_some(self.samples)
    }
}

fn metadata_len(header: &[u8]) -> usize {
    u32::from_be_bytes([0, header[1], header[2], header[3]]) as usize
}

/// Like the WAV catalog, accept complete tags in the initial sector and fall
/// back to the filename for missing fields.
pub fn index_prefix(prefix: &[u8], size: u32) -> Option<Tags<'_>> {
    StreamInfo::parse(prefix)?;
    if size <= 42 {
        return None;
    }
    let mut offset = 4;
    let mut tags = Tags::default();
    loop {
        let Some(header) = prefix.get(offset..offset + 4) else {
            return Some(tags);
        };
        let kind = header[0] & 127;
        let end = offset + 4 + metadata_len(header);
        if end >= size as usize || kind == 127 {
            return None;
        }
        if kind == 4 {
            tags = comments(&prefix[offset + 4..prefix.len().min(end)]);
        }
        if header[0] & 128 != 0 || end > prefix.len() {
            return Some(tags);
        }
        offset = end;
    }
}

fn comments(mut data: &[u8]) -> Tags<'_> {
    fn word(data: &mut &[u8]) -> Option<usize> {
        let (bytes, rest) = data.split_first_chunk::<4>()?;
        *data = rest;
        Some(u32::from_le_bytes(*bytes) as usize)
    }
    let mut tags = Tags::default();
    let Some(vendor) = word(&mut data).and_then(|n| data.get(n..)) else {
        return tags;
    };
    data = vendor;
    let Some(count) = word(&mut data) else {
        return tags;
    };
    for _ in 0..count {
        let Some((field, rest)) = word(&mut data).and_then(|n| data.split_at_checked(n)) else {
            break;
        };
        data = rest;
        let Some((key, value)) = core::str::from_utf8(field)
            .ok()
            .and_then(|s| s.split_once('='))
        else {
            continue;
        };
        let Some(value) = opendac::metadata::clean_text_tag(value) else {
            continue;
        };
        for (name, dest) in [
            ("TITLE", &mut tags.title),
            ("ARTIST", &mut tags.artist),
            ("ALBUM", &mut tags.album),
            ("ALBUMARTIST", &mut tags.album_artist),
        ] {
            if dest.is_empty() && key.eq_ignore_ascii_case(name) {
                *dest = value;
                break;
            }
        }
        for (name, dest) in [
            ("TRACKNUMBER", &mut tags.track),
            ("DISCNUMBER", &mut tags.disc),
        ] {
            if dest.is_none() && key.eq_ignore_ascii_case(name) {
                *dest = opendac::metadata::track_number(value).filter(|&n| n > 0);
                break;
            }
        }
    }
    tags
}

pub struct Decoder<const NATIVE: bool = false> {
    pub info: StreamInfo,
    core: DecoderCore,
}

// Native and converted output share the frame and predictor state machine.
struct DecoderCore {
    input: Input,
    samples: u64,
    frame: u32,
    strategy: Option<bool>,
    block: usize,
    phase: i32,
    previous: [i16; 2],
    final_block: bool,
    state: State,
    predictor: Predictor,
    mode: u32,
    channel: usize,
    i: usize,
    depth: u32,
    wasted: [u32; 2],
    constant: i32,
}

impl Decoder<false> {
    pub fn new(info: StreamInfo) -> Self {
        Self::with_info(info)
    }
}

impl Decoder<true> {
    /// Decode at the source rate and bit depth. Drain frames with
    /// [Self::output_i2s32] between calls to [Self::step].
    pub fn new_native(info: StreamInfo) -> Self {
        Self::with_info(info)
    }

    /// Write complete stereo frames in left, right order and return the frame
    /// count. Signed samples occupy bits 31:8 for 24-bit input or 31:16 for
    /// 16-bit input. Remaining low bits are zero. These are word values for
    /// 32-bit I²S slots at `info.rate`, with no gain or sample-rate conversion.
    /// A short destination can be drained across calls. The unwritten
    /// destination tail stays intact.
    pub fn output_i2s32(&mut self, work: &Workspace, dst: &mut [[i32; 2]]) -> usize {
        if self.core.state != State::Output {
            return 0;
        }
        let [left, right] = &work.pcm;
        let start = HISTORY + self.core.i;
        let n = dst.len().min(self.core.block - self.core.i);
        let shift = 32 - self.info.bits;
        for (frame, (&l, &r)) in dst
            .iter_mut()
            .zip(left[start..start + n].iter().zip(&right[start..start + n]))
        {
            *frame = [l << shift, r << shift];
        }
        self.core.i += n;
        if self.core.i == self.core.block {
            self.core.state = if self.core.final_block {
                State::Done
            } else {
                State::Header
            };
        }
        n
    }
}

impl<const NATIVE: bool> Decoder<NATIVE> {
    fn with_info(info: StreamInfo) -> Self {
        Self {
            info,
            core: DecoderCore::new(),
        }
    }

    /// Skip one metadata block per call. The caller can suspend between FAT
    /// links while reading the next four-byte header.
    pub fn offset(&self) -> u32 {
        self.core.input.position()
    }

    pub fn advance_metadata(&mut self, header: &[u8; 4], size: u32) -> Result<bool> {
        let kind = header[0] & 127;
        if kind == 127 || (kind == 0) != (self.core.input.offset == 4) {
            return Err(Invalid);
        }
        self.core.input.offset = self
            .core
            .input
            .offset
            .checked_add(4 + metadata_len(header) as u32)
            .ok_or(Invalid)?;
        if self.core.input.offset >= size {
            return Err(Invalid);
        }
        Ok(header[0] & 128 != 0)
    }

    /// Advance by one source poll or a bounded amount of CPU work. A source
    /// poll may report zero progress while the FAT cursor traverses its chain.
    /// Only an entirely validated frame becomes available to the output queue.
    #[inline(never)]
    pub fn step(
        &mut self,
        work: &mut Workspace,
        size: u32,
        mut read: impl FnMut(u32, &mut [u8]) -> Result<usize>,
    ) -> Result<()> {
        if !self.needs_frame() {
            return Ok(());
        }
        let lookahead = match self.core.state {
            State::Channel => CHANNEL_LOOKAHEAD,
            State::Convert | State::Constant => 0,
            _ => LOOKAHEAD,
        };
        if lookahead != 0
            && self
                .core
                .input
                .fill(&mut work.input, size, lookahead, &mut read)?
        {
            return Ok(());
        }
        self.core.decode_step(&self.info, work, size, NATIVE)
    }

    pub fn needs_frame(&self) -> bool {
        !matches!(self.core.state, State::Output | State::Done)
    }

    pub fn finished(&self) -> bool {
        self.core.state == State::Done
    }
}

impl DecoderCore {
    fn new() -> Self {
        Self {
            input: Input::new(),
            samples: 0,
            frame: 0,
            strategy: None,
            block: 0,
            phase: 0,
            previous: [0; 2],
            final_block: false,
            state: State::Header,
            predictor: Predictor::default(),
            mode: 0,
            channel: 0,
            i: 0,
            depth: 0,
            wasted: [0; 2],
            constant: 0,
        }
    }

    // Keep decode scratch off the stack while the source callback polls SD.
    #[inline(never)]
    fn decode_step(
        &mut self,
        info: &StreamInfo,
        work: &mut Workspace,
        size: u32,
        native: bool,
    ) -> Result<()> {
        let mut bits = Bits {
            input: &mut self.input,
            buf: &work.input,
        };
        let start = bits.input.at;
        match self.state {
            State::Header => {
                bits.input.frame_end = bits.input.position().saturating_add(FRAME_BYTES);
                bits.input.limit_frame();
                bits.input.crc = 0;
                // The header shares the stream/configuration checks with every frame.
                let (block, mode, variable) =
                    header(&mut bits, *info, self.strategy, self.samples, self.frame)?;
                if !native && info.rate > 48000 && self.frame != 0 {
                    for plane in &mut work.pcm {
                        plane.copy_within(self.block..self.block + HISTORY, 0);
                    }
                }
                self.block = block;
                self.mode = mode;
                self.strategy = Some(variable);
                self.channel = 0;
                self.state = State::Channel;
            }
            State::Channel => {
                let bits_per_sample = info.bits
                    + u32::from(match self.channel {
                        0 => self.mode == 9,
                        _ => matches!(self.mode, 8 | 10),
                    });
                let pcm = &mut work.pcm[self.channel][HISTORY..][..self.block];
                self.begin_channel(bits_per_sample, pcm, &work.input)?;
            }
            State::Constant | State::Verbatim | State::Predict => {
                let pcm = &mut work.pcm[self.channel][HISTORY..][..self.block];
                let end = (self.i
                    + if native {
                        NATIVE_STEP_SAMPLES
                    } else {
                        STEP_SAMPLES
                    })
                .min(self.block);
                // Bound both predictor work (including zero-bit residuals)
                // and byte-at-a-time CRC work between audio service points.
                let stop_at = bits.input.at
                    + if native {
                        NATIVE_STEP_INPUT_BYTES
                    } else {
                        STEP_INPUT_BYTES as usize
                    };
                match self.state {
                    State::Constant => {
                        pcm[self.i..end].fill(self.constant);
                        self.i = end;
                    }
                    State::Verbatim => {
                        while self.i < end && bits.input.at < stop_at && bits.lookahead() {
                            pcm[self.i] = bits.signed(self.depth)?;
                            self.i += 1;
                        }
                    }
                    _ => {
                        // Stop at partition boundaries. Only use the scalar
                        // fallback when the fast path could not consume a code.
                        let fast_end = if native {
                            end
                        } else {
                            (self.i + FAST_PREDICT_SAMPLES).min(self.block)
                        };
                        if self.i == self.predictor.end {
                            self.predictor.partition(&mut bits)?;
                        }
                        let next = self
                            .predictor
                            .fast_samples(&mut bits, pcm, self.i, fast_end, stop_at, self.depth)?;
                        if next != self.i {
                            self.i = next;
                        } else {
                            bits.rewind_prefetch();
                            let slow_end = (self.i + PREDICT_SAMPLES).min(self.predictor.end);
                            while self.i < slow_end && bits.input.at < stop_at && bits.lookahead() {
                                if !self.predictor.sample(&mut bits, pcm, self.i, self.depth)? {
                                    break;
                                }
                                self.i += 1;
                            }
                        }
                        bits.rewind_prefetch();
                    }
                }
                if self.i == self.block {
                    self.channel += 1;
                    self.state = if self.channel == 2 {
                        State::Footer
                    } else {
                        State::Channel
                    };
                }
            }
            State::Footer => {
                if bits.get(bits.input.available)? != 0 {
                    return Err(Invalid);
                }
                bits.get(16)?;
                bits.checksum(start);
                if bits.input.crc != 0 {
                    return Err(Invalid);
                }
                self.samples += self.block as u64;
                self.frame += 1;
                self.final_block = self.input.position() == size;
                if info.samples != 0
                    && (self.samples > info.samples
                        || self.final_block != (self.samples == info.samples))
                    || !self.final_block && self.block < info.min_block
                {
                    return Err(Invalid);
                }
                self.i = 0;
                self.state = if (native || info.rate <= 48000 && info.bits == 16)
                    && self.mode == 1
                    && self.wasted == [0; 2]
                {
                    // Independent samples already have the output range.
                    State::Output
                } else {
                    State::Convert
                };
                return Ok(());
            }
            State::Convert => self.convert(info, &mut work.pcm, native)?,
            State::Output | State::Done => unreachable!(),
        }
        Bits {
            input: &mut self.input,
            buf: &work.input,
        }
        .checksum(start);
        Ok(())
    }

    fn begin_channel(&mut self, bits: u32, pcm: &mut [i32], input: &[u8]) -> Result<()> {
        let mut input = Bits {
            input: &mut self.input,
            buf: input,
        };
        let header = input.get(8)?;
        let kind = header >> 1;
        let wasted = if header & 1 != 0 {
            let mut zeros = 0;
            1 + input.unary(bits - 2, &mut zeros, 4)?.ok_or(Invalid)?
        } else {
            0
        };
        self.depth = bits - wasted;
        self.wasted[self.channel] = wasted;
        self.i = 0;
        self.state = match kind {
            0 => {
                self.constant = input.signed(self.depth)?;
                State::Constant
            }
            1 => State::Verbatim,
            _ => {
                self.predictor.start(&mut input, pcm, kind, self.depth)?;
                self.i = self.predictor.order;
                State::Predict
            }
        };
        Ok(())
    }

    fn convert(
        &mut self,
        info: &StreamInfo,
        pcm: &mut [[i32; PLANE]; 2],
        native: bool,
    ) -> Result<()> {
        let [left, right] = pcm.each_mut().map(|plane| &mut plane[HISTORY..]);
        let shift = if native { 0 } else { info.bits - 16 };
        let limit = 1 << (info.bits - 1);
        let end = (self.i
            + if native {
                NATIVE_STEP_SAMPLES
            } else {
                STEP_SAMPLES
            })
        .min(self.block);
        for (l, r) in left[self.i..end].iter_mut().zip(&mut right[self.i..end]) {
            let l0 = *l << self.wasted[0];
            let r0 = *r << self.wasted[1];
            let (a, b) = match self.mode {
                8 => (l0, l0 - r0),
                9 => (l0 + r0, r0),
                10 => {
                    let a = l0 + (r0 >> 1) + (r0 & 1);
                    (a, a - r0)
                }
                _ => (l0, r0),
            };
            if !(-limit..limit).contains(&a) || !(-limit..limit).contains(&b) {
                return Err(Invalid);
            }
            *l = a >> shift;
            *r = b >> shift;
        }
        self.i = end;
        if end == self.block {
            if native {
                self.i = 0;
            } else if info.rate > 48000 {
                for plane in pcm {
                    if self.frame == 1 {
                        let first = plane[HISTORY];
                        plane[..HISTORY].fill(first);
                    }
                    if self.final_block {
                        let last = plane[HISTORY + end - 1];
                        plane[HISTORY + end..][..HALF].fill(last);
                    }
                }
            }
            self.state = State::Output;
        }
        Ok(())
    }
}

impl Decoder<false> {
    /// Emit little-endian PCM16 at 48 kHz. 44.1 kHz interpolation carries the
    /// fractional phase and the previous sample across FLAC frame boundaries.
    /// High rates emit at most 16 frames per call to bound FIR work between
    /// FIFO services. Continue until needs_frame() or finished().
    #[inline(never)]
    pub fn output(&mut self, work: &Workspace, dst: &mut [u8]) -> usize {
        if self.core.state != State::Output {
            return 0;
        }
        let [left, right] = work.pcm.each_ref().map(|plane| &plane[HISTORY..]);
        let span = self.core.block as i32 * 160;
        let high = self.info.rate > 48000;
        let limit = if self.core.final_block {
            span
        } else if high {
            span - HALF as i32 * 160
        } else {
            span - 159
        };
        let frames = if high {
            // Units of 1/160 source sample. Defer windows needing future
            // input until that frame has also passed CRC and range checks.
            let step = if self.info.rate == 88200 { 294 } else { 320 };
            let mut n = 0;
            for frame in dst.chunks_exact_mut(4).take(16) {
                if self.core.phase >= limit {
                    break;
                }
                let pos = (self.core.phase + HALF as i32 * 160) as usize;
                write_stereo(
                    frame,
                    filtered(&work.pcm[0], pos),
                    filtered(&work.pcm[1], pos),
                );
                self.core.phase += step;
                n += 1;
            }
            n
        } else if self.info.rate == 48000 {
            let i = (self.core.phase / 160) as usize;
            let n = (dst.len() / 4).min(self.core.block - i);
            for ((&l, &r), frame) in left[i..i + n]
                .iter()
                .zip(&right[i..i + n])
                .zip(dst.chunks_exact_mut(4))
            {
                write_stereo(frame, l, r);
            }
            self.core.phase += n as i32 * 160;
            n
        } else {
            let last = self.core.block as i32 - 1;
            let mut i = self.core.phase.div_euclid(160);
            let mut fraction = self.core.phase - i * 160;
            let mut n = 0;
            for frame in dst.chunks_exact_mut(4) {
                if i > last || !self.core.final_block && i == last && fraction != 0 {
                    break;
                }
                let (l, r) = if i < 0 {
                    (
                        i32::from(self.core.previous[0]),
                        i32::from(self.core.previous[1]),
                    )
                } else {
                    (left[i as usize], right[i as usize])
                };
                let (l, r) = if fraction == 0 || i == last {
                    (l, r)
                } else {
                    let next = (i + 1) as usize;
                    (
                        l + (left[next] - l) * fraction / 160,
                        r + (right[next] - r) * fraction / 160,
                    )
                };
                write_stereo(frame, l, r);
                n += 1;
                fraction += 147;
                if fraction >= 160 {
                    fraction -= 160;
                    i += 1;
                }
            }
            self.core.phase = i * 160 + fraction;
            n
        };
        if self.core.phase >= limit {
            if self.info.rate == 44100 {
                self.core.previous = [
                    left[self.core.block - 1] as i16,
                    right[self.core.block - 1] as i16,
                ];
            }
            self.core.phase -= span;
            self.core.state = if self.core.final_block {
                State::Done
            } else {
                State::Header
            };
        }
        frames * 4
    }
}

// Sparse symmetric half-band FIR (Blackman-windowed sinc, Fc = Fs/4).
// Adjacent filtered values interpolate at the exact 88.2 kHz phase.
// The Q14 absolute coefficient sum stays below 32768 for PCM16 input.
#[inline(never)]
fn filtered(plane: &[i32; PLANE], pos: usize) -> i32 {
    let x = &plane[pos / 160..][..2 * HALF];
    let dot = |i: usize| {
        let pair = |k: usize| x[i - k] + x[i + k];
        let sum = x[i] * 8190 + pair(1) * 5133 - pair(3) * 1506 + pair(5) * 696 - pair(7) * 330
            + pair(9) * 144
            - pair(11) * 53
            + pair(13) * 14
            - pair(15);
        (sum + 8192) >> 14
    };
    let mut y = dot(HALF - 1);
    let rem = (pos % 160) as i32;
    if rem != 0 {
        y += (dot(HALF) - y) * rem / 160;
    }
    y.clamp(-32768, 32767)
}

#[inline(always)]
fn write_stereo(frame: &mut [u8], left: i32, right: i32) {
    let packed = u32::from(left as u16) | (u32::from(right as u16) << 16);
    frame.copy_from_slice(&packed.to_le_bytes());
}

fn header(
    input: &mut Bits<'_>,
    info: StreamInfo,
    strategy: Option<bool>,
    samples: u64,
    frame: u32,
) -> Result<(usize, u32, bool)> {
    let start = input.input.at;
    let sync = input.get(16)?;
    if sync & !1 != 0xfff8 {
        return Err(Invalid);
    }
    let variable = sync & 1 != 0;
    if strategy.is_some_and(|old| old != variable) {
        return Err(Invalid);
    }
    let block_code = input.get(4)?;
    let rate_code = input.get(4)?;
    let mode = input.get(4)?;
    let bits = input.get(4)?;
    if !matches!(mode, 1 | 8..=10)
        || !(bits == 0 || bits == 8 && info.bits == 16 || bits == 12 && info.bits == 24)
    {
        return Err(Invalid);
    }
    if frame_number(input)? != if variable { samples } else { u64::from(frame) } {
        return Err(Invalid);
    }
    let block = match block_code {
        0 => return Err(Invalid),
        1 => 192,
        2..=5 => 576 << (block_code - 2),
        6 => input.get(8)? + 1,
        7 => input.get(16)? + 1,
        _ => 256 << (block_code - 8),
    } as usize;
    let rate = match rate_code {
        0 => info.rate,
        1 => 88200,
        9 => 44100,
        10 => 48000,
        11 => 96000,
        12 => input.get(8)? * 1000,
        13 => input.get(16)?,
        14 => input.get(16)? * 10,
        _ => return Err(Invalid),
    };
    if block > info.max_block || rate != info.rate {
        return Err(Invalid);
    }
    input.get(8)?;
    let mut crc = 0u8;
    for &byte in &input.buf[start..input.input.at] {
        crc ^= byte;
        for _ in 0..8 {
            crc = (crc << 1) ^ if crc & 128 != 0 { 7 } else { 0 };
        }
    }
    if crc != 0 {
        return Err(Invalid);
    }
    Ok((block, mode, variable))
}

struct Input {
    offset: u32,
    at: usize,
    len: usize,
    eof: bool,
    frame_end: u32,
    readable: usize,
    cache: u32,
    available: u32,
    crc: u16,
}

impl Input {
    const fn new() -> Self {
        Self {
            offset: 4,
            at: 0,
            len: 0,
            eof: false,
            frame_end: u32::MAX,
            readable: 0,
            cache: 0,
            available: 0,
            crc: 0,
        }
    }

    fn position(&self) -> u32 {
        self.offset + self.at as u32
    }

    fn limit_frame(&mut self) {
        self.readable = self.len.min((self.frame_end - self.offset) as usize);
    }

    fn fill(
        &mut self,
        buf: &mut [u8; INPUT_BYTES],
        size: u32,
        lookahead: usize,
        read: &mut impl FnMut(u32, &mut [u8]) -> Result<usize>,
    ) -> Result<bool> {
        let buffered = self.len - self.at;
        let next = self.offset.checked_add(self.len as u32).ok_or(Invalid)?;
        self.eof = next == size;
        if buffered >= lookahead || self.eof {
            return Ok(false);
        }
        buf.copy_within(self.at..self.len, 0);
        self.offset = self.position();
        self.at = 0;
        self.len = buffered;
        let n = read(next, &mut buf[buffered..])?;
        if n > buf.len() - buffered || n as u32 > size.checked_sub(next).ok_or(Invalid)? {
            return Err(Invalid);
        }
        self.len += n;
        self.limit_frame();
        Ok(true)
    }
}

struct Bits<'a> {
    input: &'a mut Input,
    buf: &'a [u8],
}

impl Bits<'_> {
    // Only count bytes containing consumed bits toward lookahead and CRC.
    #[inline(always)]
    fn rewind_prefetch(&mut self) {
        let input = &mut self.input;
        input.at -= (input.available / 8) as usize;
        input.cache >>= input.available & !7;
        input.available &= 7;
    }

    fn lookahead(&self) -> bool {
        self.input.len - self.input.at >= LOOKAHEAD || self.input.eof
    }

    #[inline(always)]
    fn byte(&mut self) -> Result<u32> {
        let input = &mut self.input;
        if input.at == input.readable {
            return Err(Invalid);
        }
        let byte = self.buf[input.at];
        input.at += 1;
        Ok(u32::from(byte))
    }

    fn checksum(&mut self, start: usize) {
        const CRC: [u16; 256] = {
            let mut table = [0; 256];
            let mut i = 0;
            while i < table.len() {
                let mut crc = (i as u16) << 8;
                let mut bit = 0;
                while bit < 8 {
                    crc = (crc << 1) ^ if crc & 0x8000 != 0 { 0x8005 } else { 0 };
                    bit += 1;
                }
                table[i] = crc;
                i += 1;
            }
            table
        };
        let mut crc = self.input.crc;
        for &byte in &self.buf[start..self.input.at] {
            crc = (crc << 8) ^ CRC[usize::from((crc >> 8) as u8 ^ byte)];
        }
        self.input.crc = crc;
    }

    // Share refill code across the many header fields and raw sample paths.
    #[inline(never)]
    fn get(&mut self, n: u32) -> Result<u32> {
        while self.input.available < n {
            self.input.cache = (self.input.cache << 8) | self.byte()?;
            self.input.available += 8;
        }
        self.input.available -= n;
        Ok((self.input.cache >> self.input.available) & ((1 << n) - 1))
    }

    fn signed(&mut self, n: u32) -> Result<i32> {
        if n == 0 {
            return Ok(0);
        }
        // Wide raw residuals are rare. Split them so refilling the bit
        // reservoir never needs more than 32 bits.
        let bits = if n > 25 {
            (self.get(16)? << (n - 16)) | self.get(n - 16)?
        } else {
            self.get(n)?
        };
        Ok(((bits << (32 - n)) as i32) >> (32 - n))
    }

    fn rice(&mut self, k: u32, zeros: &mut u32) -> Result<Option<i32>> {
        let input = &mut self.input;
        if *zeros == 0 {
            // Load two bytes at a time and keep unused bits for the next
            // residual. Leave the slow path to resume long unary codes.
            if input.available < 16 && input.readable - input.at >= 2 {
                let pair = [self.buf[input.at], self.buf[input.at + 1]];
                input.cache = (input.cache << 16) | u32::from(u16::from_be_bytes(pair));
                input.available += 16;
                input.at += 2;
            }
            if input.available != 0 {
                let window = input.cache << (32 - input.available);
                let quotient = window.leading_zeros();
                let width = quotient + 1 + k;
                if width <= input.available {
                    input.available -= width;
                    let remainder = (input.cache >> input.available) & ((1 << k) - 1);
                    return Ok(Some(Self::unfold((quotient << k) | remainder)));
                }
            }
        }
        Ok(self.rice_slow(k, zeros)?.map(Self::unfold))
    }

    fn rice_slow(&mut self, k: u32, zeros: &mut u32) -> Result<Option<u32>> {
        let Some(quotient) = self.unary(u32::MAX >> k, zeros, 16)? else {
            return Ok(None);
        };
        Ok(Some((quotient << k) | self.get(k)?))
    }

    fn unfold(folded: u32) -> i32 {
        ((folded >> 1) as i32) ^ -((folded & 1) as i32)
    }

    #[inline(always)]
    fn unary(&mut self, limit: u32, zeros: &mut u32, bytes: usize) -> Result<Option<u32>> {
        for _ in 0..bytes {
            if self.input.available == 0 {
                self.input.cache = self.byte()?;
                self.input.available = 8;
            }
            let window = self.input.cache << (32 - self.input.available);
            let count = window.leading_zeros().min(self.input.available);
            *zeros = zeros
                .checked_add(count)
                .filter(|&n| n <= limit)
                .ok_or(Invalid)?;
            if count < self.input.available {
                self.input.available -= count + 1;
                return Ok(Some(core::mem::take(zeros)));
            }
            self.input.available = 0;
        }
        Ok(None)
    }
}

fn frame_number(input: &mut Bits<'_>) -> Result<u64> {
    let lead = input.get(8)? as u8;
    let n = (!lead).leading_zeros();
    if n == 0 {
        return Ok(u64::from(lead));
    }
    if !(2..=7).contains(&n) {
        return Err(Invalid);
    }
    let mut value = u64::from(lead & ((1 << (7 - n)) - 1));
    for _ in 1..n {
        let byte = input.get(8)?;
        if byte >> 6 != 2 {
            return Err(Invalid);
        }
        value = (value << 6) | u64::from(byte & 63);
    }
    let minimum = if n == 2 { 7 } else { 5 * n - 4 };
    if value < 1 << minimum {
        return Err(Invalid);
    }
    Ok(value)
}

impl Predictor {
    // Decode a bounded run from one Rice partition. Keep the next bit at the
    // top of the local reservoir so counting unary zeros needs no realignment.
    // The ordinary sample path handles escapes, long codes and partition starts.
    #[inline(never)]
    fn fast_samples(
        &self,
        bits: &mut Bits<'_>,
        pcm: &mut [i32],
        mut i: usize,
        end: usize,
        stop_at: usize,
        depth: u32,
    ) -> Result<usize> {
        let history_len = if self.order > 12 {
            self.order
        } else if self.order > 8 {
            12
        } else if self.order > 4 {
            8
        } else {
            4
        };
        if i < history_len || self.rice == (1 << self.rice_bits) - 1 || self.zeros != 0 {
            return Ok(i);
        }
        let input = &mut *bits.input;
        let read_end = stop_at.min(input.readable);
        let mut bytes = &bits.buf[input.at..read_end];
        let k = self.rice;
        let mask = (1 << k) - 1;
        let end = end.min(self.end);
        if i >= end {
            return Ok(i);
        }
        let start = i;
        let mut available = input.available;
        let mut cache = if available == 0 {
            0
        } else {
            input.cache << (32 - available)
        };
        'samples: for dst in &mut pcm[start..end] {
            if available < 16 {
                let Some((pair, rest)) = bytes.split_first_chunk::<2>() else {
                    break;
                };
                cache |= u32::from(u16::from_be_bytes(*pair)) << (16 - available);
                bytes = rest;
                available += 16;
            }
            let quotient = loop {
                let quotient = cache.leading_zeros();
                if quotient + 1 + k <= available {
                    break quotient;
                }
                // One extra byte can complete a Rice2 code without growing
                // the reservoir past 31 bits. Longer codes use the fallback.
                if available >= 24 {
                    break 'samples;
                }
                let Some((&byte, rest)) = bytes.split_first() else {
                    break 'samples;
                };
                available += 8;
                cache |= u32::from(byte) << (32 - available);
                bytes = rest;
            };
            let width = quotient + 1 + k;
            let remainder = (cache >> (32 - width)) & mask;
            *dst = Bits::unfold((quotient << k) | remainder);
            i += 1;
            cache <<= width;
            available -= width;
        }
        input.at = read_end - bytes.len();
        input.available = available;
        input.cache = if available == 0 {
            0
        } else {
            cache >> (32 - available)
        };
        // Separating Rice expansion and reconstruction lets Thumb keep
        // the reservoir and the predictor history in registers in turn.
        let run = &mut pcm[start - history_len..i];
        match history_len {
            4 => self.reconstruct::<4>(run, depth)?,
            8 => self.reconstruct::<8>(run, depth)?,
            12 => self.reconstruct::<12>(run, depth)?,
            _ => self.reconstruct::<0>(run, depth)?,
        }
        Ok(i)
    }

    #[inline(never)]
    fn reconstruct<const N: usize>(&self, mut run: &mut [i32], depth: u32) -> Result<()> {
        let limit = 1i32 << (depth - 1);
        // Common orders use fixed windows padded by zero coefficients. High
        // orders share one loop with a window matching the encoded order.
        let n = if N == 0 { self.order } else { N };
        let coeff = &self.coeff[..n];
        while run.len() > n {
            let (history, rest) = run.split_at_mut(n);
            let residual = rest[0];
            let taps = history.iter().rev().zip(coeff);
            let sample = if self.wide {
                let sum: i64 = taps.map(|(&x, &c)| i64::from(x) * i64::from(c)).sum();
                i32::try_from((sum >> self.shift) + i64::from(residual)).map_err(|_| Invalid)?
            } else {
                let sum: i32 = taps.map(|(&x, &c)| x * c).sum();
                (sum >> self.shift).wrapping_add(residual)
            };
            if sample.wrapping_add(limit) as u32 >= (2 * limit) as u32 {
                return Err(Invalid);
            }
            rest[0] = sample;
            run = &mut run[1..];
        }
        Ok(())
    }

    fn start(
        &mut self,
        input: &mut Bits<'_>,
        pcm: &mut [i32],
        kind: u32,
        depth: u32,
    ) -> Result<()> {
        let order = match kind {
            8..=12 => kind - 8,
            32..=63 => kind - 31,
            _ => return Err(Invalid),
        } as usize;
        for sample in pcm.get_mut(..order).ok_or(Invalid)? {
            *sample = input.signed(depth)?;
        }
        let shift = if kind >= 32 {
            let precision = input.get(4)? + 1;
            let shift = input.signed(5)?;
            if precision == 16 || shift < 0 {
                return Err(Invalid);
            }
            for c in &mut self.coeff[..order] {
                *c = input.signed(precision)?;
            }
            shift as u32
        } else {
            const FIXED: [[i32; 4]; 5] = [
                [0, 0, 0, 0],
                [1, 0, 0, 0],
                [2, -1, 0, 0],
                [3, -3, 1, 0],
                [4, -6, 4, -1],
            ];
            self.coeff[..4].copy_from_slice(&FIXED[order]);
            0
        };
        if order < 12 {
            self.coeff[order..12].fill(0);
        }
        let method = input.get(2)?;
        if method > 1 {
            return Err(Invalid);
        }
        let partitions = 1 << input.get(4)?;
        let per = pcm.len() / partitions;
        if !pcm.len().is_multiple_of(partitions) || per <= order {
            return Err(Invalid);
        }
        // The absolute coefficient sum bounds every partial i32 sum. At
        // most 32 signed 15-bit taps on signed 25-bit samples fit in i64.
        self.wide = self.coeff[..order]
            .iter()
            .map(|c| c.unsigned_abs())
            .sum::<u32>()
            > (i32::MAX as u32 >> (depth - 1));
        self.order = order;
        self.per = per;
        self.shift = shift;
        self.rice_bits = method + 4;
        self.end = 0;
        self.zeros = 0;
        self.partition(input)
    }

    fn partition(&mut self, input: &mut Bits<'_>) -> Result<()> {
        self.end += self.per;
        self.rice = input.get(self.rice_bits)?;
        self.raw = if self.rice == (1 << self.rice_bits) - 1 {
            input.get(5)?
        } else {
            0
        };
        Ok(())
    }

    #[inline(never)]
    fn wide_sample(&self, history: &[i32], residual: i32) -> Result<i32> {
        // The fast window may include older samples with zero coefficients.
        let prediction = history
            .iter()
            .rev()
            .zip(&self.coeff)
            .map(|(&s, &c)| i64::from(s) * i64::from(c))
            .sum::<i64>()
            >> self.shift;
        i32::try_from(prediction + i64::from(residual)).map_err(|_| Invalid)
    }

    #[inline(always)]
    fn sample(
        &mut self,
        input: &mut Bits<'_>,
        pcm: &mut [i32],
        i: usize,
        depth: u32,
    ) -> Result<bool> {
        let escape = (1 << self.rice_bits) - 1;
        while i >= self.end {
            self.partition(input)?;
        }
        let residual = if self.rice == escape {
            input.signed(self.raw)?
        } else {
            let Some(residual) = input.rice(self.rice, &mut self.zeros)? else {
                return Ok(false);
            };
            residual
        };
        let coeff = &self.coeff[..self.order];
        let history = pcm[i - self.order..i].iter().rev();
        let limit = 1i32 << (depth - 1);
        let sample = if self.wide {
            self.wide_sample(&pcm[i - self.order..i], residual)?
        } else {
            let sum: i32 = history.zip(coeff).map(|(&s, &c)| s * c).sum();
            let prediction = sum >> self.shift;
            prediction.checked_add(residual).ok_or(Invalid)?
        };
        if !(-limit..limit).contains(&sample) {
            return Err(Invalid);
        }
        pcm[i] = sample;
        Ok(true)
    }
}
