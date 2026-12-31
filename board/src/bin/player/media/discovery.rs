//! Foreground adapter for the shared FAT PEQ worker.

use super::{DiskError, Volume};
pub(crate) use opendac_board::fat::peq::{Mount, Name, Original, Row, Source};
use opendac_board::fat::{
    Error,
    peq::{Discovery, Failure, MAX_BYTES, Step},
};
use opendac_board::sd::StreamingError;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Event {
    Waiting,
    Started(Mount),
    Row(Row),
    Finished(Mount),
    Imported(opendac::peq::import::Import),
    Failed(Failure<DiskError>),
}

#[derive(Clone, Copy)]
struct Request {
    mount: Mount,
    original: Original,
    rate: u32,
}

/// One foreground worker for both sources. The scheduler supplies the next
/// requested mount, preserves the live audio mount and manages transport
/// ownership. All methods run outside IRQs.
pub(crate) struct Reader {
    work: Discovery,
    scans: u8,
    selected: Option<Request>,
    pending: bool,
    importing: bool,
}

impl Reader {
    pub(crate) const fn new() -> Self {
        Self {
            work: Discovery::new(),
            scans: 0,
            selected: None,
            pending: false,
            importing: false,
        }
    }

    pub(crate) fn rescan(&mut self, source: Source) {
        self.scans |= flag(source);
    }

    /// Queue a selected import ahead of background validation. A file row is
    /// valid for the mount on which it was found. To restore a saved Original,
    /// explicitly construct this request with the current mount.
    pub(crate) fn select(&mut self, mount: Mount, original: Original, rate: u32) {
        if let Some(previous) = self.work.job_mount()
            && !self.importing
        {
            self.rescan(previous.source);
        }
        self.selected = Some(Request {
            mount,
            original,
            rate,
        });
    }

    pub(crate) fn next_source(&self) -> Option<Source> {
        let active = self.work.job_mount().map(|mount| mount.source);
        if self.pending {
            return active;
        }
        self.selected
            .map(|request| request.mount.source)
            .or(active)
            .or_else(|| {
                [Source::Internal, Source::Sd]
                    .into_iter()
                    .find(|&source| self.scans & flag(source) != 0)
            })
    }

    pub(crate) fn name(&self) -> Name<'_> {
        self.work.name()
    }

    /// The transport scheduler owns this transfer until another poll
    /// completes it or retirement has been confirmed.
    pub(crate) fn pending(&self) -> bool {
        self.pending
    }

    /// Notify after successful retirement or release. The cursor keeps its
    /// position so the next poll can request the same sector again.
    pub(crate) fn retired(&mut self) {
        self.pending = false;
    }

    /// Invalidate only the affected volume, after retiring its transfer.
    pub(crate) fn invalidate(&mut self, source: Source) {
        if self
            .work
            .job_mount()
            .is_some_and(|mount| mount.source == source)
        {
            self.work.cancel();
            self.pending = false;
        }
        if self
            .selected
            .is_some_and(|request| request.mount.source == source)
        {
            self.selected = None;
        }
        self.scans &= !flag(source);
    }

    /// Call for the source from next_source, with audio reserve admission
    /// and SD ownership already checked. While playing, grant this only to
    /// a reader whose transport is safe to poll in the playback loop.
    pub(super) fn poll(
        &mut self,
        mount: Mount,
        volume: &mut Volume,
        bytes: &mut [u8; MAX_BYTES],
    ) -> Event {
        let free = self.work.job_mount().is_none() && self.selected.is_none();
        if (free && self.scans & flag(mount.source) == 0)
            || (!free && self.next_source() != Some(mount.source))
        {
            return Event::Waiting;
        }
        if !self.pending
            && let Some(request) = self.selected.take()
        {
            self.work.cancel();
            if mount != request.mount {
                return Event::Failed(Failure::StaleMount);
            }
            self.importing = true;
            return match self
                .work
                .import(mount, volume, request.original, request.rate)
            {
                Ok(()) => Event::Waiting,
                Err(error) => Event::Failed(error),
            };
        }
        if self.work.job_mount().is_none() {
            self.scans &= !flag(mount.source);
            self.importing = false;
            return match self.work.scan(mount, volume) {
                Ok(()) => Event::Started(mount),
                Err(error) => Event::Failed(error),
            };
        }

        // Eligibility must already be checked against any audio-owned read.
        // Browsing mode gives the SD transport its cooperative budget.
        let browsing = volume.device().browsing.replace(true);
        let result = self.work.poll(mount, volume, bytes);
        volume.device().browsing.set(browsing);
        self.pending = matches!(
            result,
            Err(Failure::Fat(Error::Device(StreamingError::Pending)))
        );
        if self.selected.is_some() && !self.pending {
            self.work.cancel();
            return Event::Waiting;
        }
        match result {
            Ok(Step::Pending) => Event::Waiting,
            Ok(Step::Row(row)) => Event::Row(row),
            Ok(Step::Done) => Event::Finished(mount),
            Ok(Step::Imported(profile)) => Event::Imported(profile),
            Err(_) if self.pending => Event::Waiting,
            Err(error) => {
                self.work.cancel();
                Event::Failed(error)
            }
        }
    }
}

const fn flag(source: Source) -> u8 {
    match source {
        Source::Internal => 1,
        Source::Sd => 2,
    }
}
