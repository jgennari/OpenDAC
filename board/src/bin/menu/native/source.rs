//! Core A read-ahead for the sequential compressed audio stream.
pub(super) const BYTES: usize = 2048;

pub(super) struct Source {
    bytes: &'static mut [u8; BYTES],
    size: u32,
    offset: u32,
    end: usize,
    head: usize,
    limit: u32,
    pending: bool,
    fault: bool,
}

impl Source {
    pub(super) fn new(bytes: &'static mut [u8; BYTES], size: u32) -> Self {
        Self {
            bytes,
            size,
            offset: 0,
            end: 0,
            head: 0,
            limit: 0,
            pending: false,
            fault: false,
        }
    }

    pub(super) fn deliver(&mut self, offset: u32, out: &mut [u8]) -> Result<usize, ()> {
        if self.fault {
            return Err(());
        }
        let next = self.offset + self.end as u32;
        if offset < self.offset + self.head as u32 || offset > next || self.limit == 0 {
            // A FAT cursor must finish any outstanding asynchronous sector
            // transaction before accepting a different file offset.
            if self.pending {
                return Ok(0);
            }
            self.offset = offset;
            self.head = 0;
            self.end = 0;
        } else {
            self.head = (offset - self.offset) as usize;
        }
        // Four-byte metadata headers can jump past arbitrary padding or
        // seek tables. Start lookahead when the decoder asks for frame data.
        self.limit = if out.len() > 4 || self.limit == self.size {
            self.size
        } else {
            offset.saturating_add(out.len() as u32).min(self.size)
        };
        let count = out.len().min(self.end - self.head);
        out[..count].copy_from_slice(&self.bytes[self.head..][..count]);
        self.head += count;
        Ok(count)
    }

    pub(super) fn poll(&mut self, read: impl FnOnce(u32, &mut [u8]) -> Result<usize, ()>) {
        if self.fault {
            return;
        }
        if !self.pending && self.head == self.end {
            self.offset += self.end as u32;
            self.head = 0;
            self.end = 0;
        }
        let next = self.offset + self.end as u32;
        let count = (self.limit.saturating_sub(next) as usize).min(BYTES - self.end);
        if count == 0 {
            return;
        }
        match read(next, &mut self.bytes[self.end..][..count]) {
            Ok(0) => self.pending = true,
            Ok(n) if n <= count => {
                self.end += n;
                self.pending = false;
            }
            _ => self.fault = true,
        }
    }
}
