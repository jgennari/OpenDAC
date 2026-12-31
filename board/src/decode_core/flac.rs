//! Core B adapter for FLAC16 and FLAC24. The mailbox carries signed stereo
//! PCM left-justified in 32 bits, regardless of the source depth.

use crate::flac::{Decoder as FlacDecoder, Invalid, StreamInfo, Workspace};

use super::{DecodePoll, Decoder, Fault, Stereo};

pub struct NativeFlac<'a> {
    decoder: FlacDecoder<true>,
    work: &'a mut Workspace,
    size: u32,
    metadata: [u8; 4],
    metadata_len: usize,
    metadata_done: bool,
}

impl<'a> NativeFlac<'a> {
    /// Core A obtains STREAMINFO with StreamInfo::parse. The worker walks
    /// the metadata headers and reads the frames through the mailbox.
    pub fn new(info: StreamInfo, size: u32, work: &'a mut Workspace) -> Self {
        Self {
            decoder: FlacDecoder::new_native(info),
            work,
            size,
            metadata: [0; 4],
            metadata_len: 0,
            metadata_done: false,
        }
    }
}

impl Decoder for NativeFlac<'_> {
    fn sequential_input(&self) -> bool {
        self.metadata_done
    }

    fn poll(
        &mut self,
        mut read: impl FnMut(u32, &mut [u8]) -> Result<usize, Fault>,
        pcm: &mut [Stereo],
    ) -> Result<DecodePoll, Fault> {
        if !self.metadata_done {
            let offset = self.decoder.offset() + self.metadata_len as u32;
            let tail = &mut self.metadata[self.metadata_len..];
            let len = read(offset, tail)?;
            if len > tail.len() {
                return Err(Fault::Protocol);
            }
            self.metadata_len += len;
            if self.metadata_len == self.metadata.len() {
                self.metadata_done = self
                    .decoder
                    .advance_metadata(&self.metadata, self.size)
                    .map_err(|_| Fault::Decode)?;
                self.metadata_len = 0;
            }
            return Ok(DecodePoll::Pending);
        }
        if self.decoder.finished() {
            return Ok(DecodePoll::End);
        }
        if self.decoder.needs_frame() {
            let mut read_fault = None;
            self.decoder
                .step(self.work, self.size, |offset, dst| {
                    read(offset, dst).map_err(|fault| {
                        read_fault = Some(fault);
                        Invalid
                    })
                })
                .map_err(|_| read_fault.unwrap_or(Fault::Decode))?;
            return Ok(DecodePoll::Pending);
        }
        Ok(DecodePoll::Pcm(self.decoder.output_i2s32(self.work, pcm)))
    }

    #[cfg(all(
        feature = "audio-engine-output-irq",
        any(test, all(target_arch = "arm", not(feature = "split-player")))
    ))]
    fn at_pcm_boundary(&self) -> bool {
        self.decoder.needs_frame()
    }
}
