//! Core B MPEG Layer III adapter. Core A probes the header and selects the
//! output rate before giving the worker ownership of the stream.

use crate::mp3::{Decoder as Mp3Decoder, Invalid, Workspace, first_header_rate};

use super::{DecodePoll, Decoder, Fault, PCM_FRAMES, Stereo};

const _: () = {
    assert!(core::mem::size_of::<Workspace>() <= 37 * 1024);
    assert!(core::mem::align_of::<Workspace>() <= 8);
};

pub struct HeaderProbe {
    offset: u32,
    size: u32,
    header: [u8; 4],
    filled: usize,
}

impl HeaderProbe {
    /// Pass the offset returned by `crate::mp3::audio_start`.
    pub const fn new(audio_offset: u32, size: u32) -> Self {
        Self {
            offset: audio_offset,
            size,
            header: [0; 4],
            filled: 0,
        }
    }

    /// Read at most once per poll. A pending read repeats the same request.
    pub fn poll(
        &mut self,
        mut read: impl FnMut(u32, &mut [u8]) -> Result<usize, Fault>,
    ) -> Result<Option<u32>, Fault> {
        let left = self.size.saturating_sub(self.offset);
        if left < self.header.len() as u32 {
            return Err(Fault::Decode);
        }
        let dst = &mut self.header[self.filled..];
        if !dst.is_empty() {
            let count = read(self.offset + self.filled as u32, dst)?;
            if count > dst.len() {
                return Err(Fault::Protocol);
            }
            self.filled += count;
        }
        if self.filled < self.header.len() {
            return Ok(None);
        }
        first_header_rate(&self.header, left)
            .map(Some)
            .ok_or(Fault::Decode)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputPolicy {
    Native,
    Convert48k,
}

pub struct CoreMp3<'a> {
    decoder: Mp3Decoder,
    work: &'a mut Workspace,
    size: u32,
    source_hz: u32,
    policy: OutputPolicy,
    decoded_native_frames: u64,
    expected_native_frames: Option<u64>,
}

impl<'a> CoreMp3<'a> {
    pub fn new(
        audio_offset: u32,
        size: u32,
        expected_source_hz: u32,
        policy: OutputPolicy,
        work: &'a mut Workspace,
    ) -> Result<Self, Fault> {
        let supported = match policy {
            OutputPolicy::Native => matches!(expected_source_hz, 44_100 | 48_000),
            OutputPolicy::Convert48k => matches!(
                expected_source_hz,
                8_000 | 11_025 | 12_000 | 16_000 | 22_050 | 24_000 | 32_000 | 44_100 | 48_000
            ),
        };
        if !supported || size.saturating_sub(audio_offset) < 4 {
            return Err(Fault::Decode);
        }
        Ok(Self {
            decoder: Mp3Decoder::at_rate(audio_offset, expected_source_hz),
            work,
            size,
            source_hz: expected_source_hz,
            policy,
            decoded_native_frames: 0,
            expected_native_frames: None,
        })
    }

    pub fn output_hz(&self) -> u32 {
        match self.policy {
            OutputPolicy::Native => self.source_hz,
            OutputPolicy::Convert48k => 48_000,
        }
    }

    /// Trimmed source frames decoded so far, including frames awaiting publication.
    pub fn decoded_native_frames(&self) -> u64 {
        self.decoded_native_frames
    }

    /// Trimmed source frames declared by a usable Xing/Info or VBRI count.
    /// Available after the first frame has been inspected.
    pub fn expected_native_frames(&self) -> Option<u64> {
        self.expected_native_frames
    }

    #[inline(never)]
    fn output_converted(&mut self, pcm: &mut [Stereo]) -> usize {
        // Use the legacy converter with one mailbox block of staging.
        let mut bytes = [0; PCM_FRAMES * 4];
        let count = self.decoder.output(self.work, &mut bytes[..pcm.len() * 4]);
        for (frame, data) in pcm.iter_mut().zip(bytes[..count].chunks_exact(4)) {
            *frame = [
                i32::from(i16::from_le_bytes([data[0], data[1]])) << 16,
                i32::from(i16::from_le_bytes([data[2], data[3]])) << 16,
            ];
        }
        count / 4
    }
}

impl Decoder for CoreMp3<'_> {
    fn poll(
        &mut self,
        mut read: impl FnMut(u32, &mut [u8]) -> Result<usize, Fault>,
        pcm: &mut [Stereo],
    ) -> Result<DecodePoll, Fault> {
        if self.decoder.finished() {
            return Ok(DecodePoll::End);
        }
        if self.decoder.needs_frame() {
            let mut read_fault = None;
            self.decoder
                .step(
                    self.work,
                    self.size,
                    |offset, dst| {
                        read(offset, dst)
                            .and_then(|count| {
                                if count <= dst.len() {
                                    Ok(count)
                                } else {
                                    Err(Fault::Protocol)
                                }
                            })
                            .map_err(|fault| {
                                read_fault = Some(fault);
                                Invalid
                            })
                    },
                    u32::MAX,
                    || {},
                )
                .map_err(|_| read_fault.unwrap_or(Fault::Decode))?;
            let (frames, remaining) = self.decoder.native_frame_counts();
            self.decoded_native_frames += frames as u64;
            self.expected_native_frames = remaining.map(|n| n + self.decoded_native_frames);
            return Ok(DecodePoll::Pending);
        }
        if pcm.is_empty() {
            return Err(Fault::Protocol);
        }
        let count = pcm.len().min(PCM_FRAMES);
        let pcm = &mut pcm[..count];
        let count = match self.policy {
            OutputPolicy::Native => self.decoder.output_native(self.work, pcm),
            OutputPolicy::Convert48k => self.output_converted(pcm),
        };
        if count == 0 {
            Ok(DecodePoll::Pending)
        } else {
            Ok(DecodePoll::Pcm(count))
        }
    }
}
