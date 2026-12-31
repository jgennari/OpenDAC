//! Core A read-ahead for the sequential compressed audio stream.
use opendac_board::decode_core::Client;

pub(super) const BYTES: usize = 8192;

pub(super) struct Source {
    bytes: &'static mut [u8; BYTES],
    size: u32,
    head: u32,
    next: u32,
    limit: u32,
    started: u32,
    pending: bool,
    fault: bool,
}

impl Source {
    pub(super) fn new(bytes: &'static mut [u8; BYTES], size: u32) -> Self {
        Self {
            bytes,
            size,
            head: 0,
            next: 0,
            limit: 0,
            started: 0,
            pending: false,
            fault: false,
        }
    }

    #[inline(never)]
    pub(super) fn deliver(&mut self, offset: u32, out: &mut [u8]) -> Result<usize, ()> {
        if self.fault {
            return Err(());
        }
        if offset < self.head || offset > self.next || self.limit == 0 {
            // Finish the current FAT/SD transaction before changing offsets.
            if self.pending {
                return Ok(0);
            }
            self.next = offset;
        }
        self.head = offset;
        // Four-byte metadata headers can jump past arbitrary padding or
        // seek tables. Start lookahead when the decoder asks for frame data.
        self.limit = if out.len() > 4 || self.limit == self.size {
            self.size
        } else {
            offset.saturating_add(out.len() as u32).min(self.size)
        };
        let head = offset as usize & (BYTES - 1);
        let count = out.len().min((self.next - offset) as usize);
        let first = count.min(BYTES - head);
        out[..first].copy_from_slice(&self.bytes[head..][..first]);
        out[first..count].copy_from_slice(&self.bytes[..count - first]);
        self.head += count as u32;
        Ok(count)
    }

    pub(super) fn publish(&mut self, client: &mut Client<'_>) -> bool {
        client.poll_input(|offset, out| self.deliver(offset, out))
    }

    pub(super) fn pump(
        &mut self,
        client: &mut Client<'_>,
        now: u32,
        read: impl FnOnce(u32, &mut [u8]) -> Result<usize, ()>,
    ) -> (bool, Option<u32>) {
        // Give CAL buffered bytes before touching FAT/SD. If it was waiting
        // for this read, publish the new bytes before yielding to foreground.
        let published = self.publish(client);
        let completed = self.poll(now, read);
        let published = published || (completed.is_some() && self.publish(client));
        (published, completed)
    }

    pub(super) fn prefilled(&self) -> Result<bool, ()> {
        if self.fault {
            return Err(());
        }
        Ok(self.next == self.size || self.next - self.head >= (BYTES - 1024) as u32)
    }

    pub(super) fn discovery_reserve(&self) -> bool {
        // The ring must already be in frame read-ahead mode. A metadata
        // window can be exhausted even though its last sector has arrived.
        self.limit == self.size && !self.pending && self.prefilled() == Ok(true)
    }

    pub(super) fn urgent(&self, now: u32) -> bool {
        // Low occupancy captures rising decoder demand or falling SD rate.
        // An unusually slow transaction gets priority before occupancy falls.
        self.next - self.head < (BYTES / 2) as u32
            || (self.pending && now.wrapping_sub(self.started) >= 750)
    }

    /// Return the start time of a completed read for latency telemetry.
    pub(super) fn poll(
        &mut self,
        now: u32,
        read: impl FnOnce(u32, &mut [u8]) -> Result<usize, ()>,
    ) -> Option<u32> {
        let tail = self.next as usize & (BYTES - 1);
        // File offsets and ring positions share sector alignment. Wait for
        // room for the whole sector remainder to avoid extra partial reads.
        let count = (self.limit.saturating_sub(self.next) as usize).min(512 - tail % 512);
        if self.fault || count == 0 || count > BYTES - (self.next - self.head) as usize {
            return None;
        }
        if !self.pending {
            self.started = now;
        }
        match read(self.next, &mut self.bytes[tail..][..count]) {
            Ok(0) => self.pending = true,
            Ok(n) if n <= count => {
                self.next += n as u32;
                self.pending = false;
                return Some(self.started);
            }
            _ => self.fault = true,
        }
        None
    }
}
