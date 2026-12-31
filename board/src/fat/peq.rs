//! Read-only discovery and revalidation of direct /EQ/*.txt entries.

use super::{BlockDevice, DirectoryCursor, DirectoryStep, Entry, Error, FileCursor, FileStep};
use super::{OwnedFat32, ShortName};
use opendac::peq::import::{self, Import, Reason};

pub const MAX_BYTES: usize = 2048;
const VALIDATION_RATE: u32 = 48_000;
const HASH_START: u64 = 0xcbf2_9ce4_8422_2325;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    Internal,
    Sd,
}

/// Supplied by the scheduler. Change generation on media loss, replacement
/// or any exclusive session that can modify the FAT.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Mount {
    pub source: Source,
    pub generation: u32,
}

/// Persistent locator. Fingerprints identify ordinary media changes and
/// are independent of short aliases, FAT cluster positions and scan order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Location {
    pub source: Source,
    pub serial: u32,
    pub card_id: Option<[u32; 4]>,
    pub path: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Original {
    pub location: Location,
    pub bytes: u32,
    pub content: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rejection {
    Empty,
    TooLarge,
    Chain,
    Text {
        line: Option<usize>,
        slot: Option<usize>,
        reason: Reason,
    },
}

#[derive(Debug, Eq, PartialEq)]
pub enum Failure<E> {
    Fat(Error<E>),
    StaleMount,
    AmbiguousPath,
    Missing,
    Changed,
    Rejected(Rejection),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Row {
    pub location: Location,
    pub result: Result<Original, Rejection>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    Pending,
    Row(Row),
    Done,
    Imported(Import),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Name<'a> {
    Long(&'a str),
    Short(ShortName),
}

impl core::fmt::Display for Name<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Long(name) => f.write_str(name),
            Self::Short(name) => name.fmt(f),
        }
    }
}

impl Name<'_> {
    fn is_eq(self) -> bool {
        match self {
            Self::Long(name) => name.eq_ignore_ascii_case("EQ"),
            Self::Short(name) => name.as_bytes() == b"EQ         ",
        }
    }

    fn is_text(self) -> bool {
        match self {
            Self::Long(name) => {
                let bytes = name.as_bytes();
                !bytes.starts_with(b"._")
                    && bytes
                        .get(bytes.len().saturating_sub(4)..)
                        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(b".txt"))
            }
            Self::Short(name) => {
                let bytes = name.as_bytes();
                !bytes.starts_with(b"._") && &bytes[8..] == b"TXT"
            }
        }
    }

    fn path(self) -> u64 {
        let hash = hash(HASH_START, b"/eq/".iter().copied());
        match self {
            Self::Long(name) => hash_bytes_lower(hash, name.as_bytes()),
            Self::Short(name) => {
                let raw = name.as_bytes();
                let base = raw[..8].trim_ascii_end();
                hash_bytes_lower(hash_bytes_lower(hash, base), b".txt")
            }
        }
    }
}

fn hash(start: u64, bytes: impl Iterator<Item = u8>) -> u64 {
    bytes.fold(start, |state, byte| {
        (state ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn hash_bytes_lower(start: u64, bytes: &[u8]) -> u64 {
    hash(start, bytes.iter().map(u8::to_ascii_lowercase))
}

enum Phase {
    Root(Option<u32>),
    Files,
    Read(FileCursor),
    Done,
}

#[derive(Clone, Copy)]
struct Selection {
    original: Original,
    rate: u32,
    file: Option<(u32, u32)>,
}

/// A single job slot, shareable by idle SD and Internal readers. Use the same
/// reader and mount token until a job finishes or the transport drains it.
/// The caller supplies one reusable text buffer for this slot.
pub struct Discovery {
    dir: Option<DirectoryCursor>,
    phase: Phase,
    mount: Mount,
    serial: u32,
    card_id: Option<[u32; 4]>,
    selection: Option<Selection>,
    alias: ShortName,
    path: u64,
    used: usize,
}

impl Discovery {
    pub const fn new() -> Self {
        Self {
            dir: None,
            phase: Phase::Done,
            mount: Mount {
                source: Source::Internal,
                generation: 0,
            },
            serial: 0,
            card_id: None,
            selection: None,
            alias: ShortName(*b"           "),
            path: 0,
            used: 0,
        }
    }

    pub fn job_mount(&self) -> Option<Mount> {
        (!matches!(self.phase, Phase::Done)).then_some(self.mount)
    }

    /// Only use after the transport has retired any outstanding read.
    pub fn cancel(&mut self) {
        self.phase = Phase::Done;
    }

    /// Use immediately after a row event, before polling or restarting.
    pub fn name(&self) -> Name<'_> {
        self.dir
            .as_ref()
            .and_then(DirectoryCursor::long_name)
            .map_or(Name::Short(self.alias), Name::Long)
    }

    pub fn scan<D: BlockDevice>(
        &mut self,
        mount: Mount,
        volume: &mut OwnedFat32<D>,
    ) -> Result<(), Failure<D::Error>> {
        self.begin(mount, volume, None)
    }

    /// Finds the original from scratch. Can also check a saved reference on
    /// a new mount without trusting its old clusters or directory offsets.
    pub fn import<D: BlockDevice>(
        &mut self,
        mount: Mount,
        volume: &mut OwnedFat32<D>,
        original: Original,
        rate: u32,
    ) -> Result<(), Failure<D::Error>> {
        self.begin(
            mount,
            volume,
            Some(Selection {
                original,
                rate,
                file: None,
            }),
        )
    }

    fn begin<D: BlockDevice>(
        &mut self,
        mount: Mount,
        volume: &mut OwnedFat32<D>,
        selection: Option<Selection>,
    ) -> Result<(), Failure<D::Error>> {
        self.cancel();
        volume.check_media().map_err(Failure::Fat)?;
        volume.invalidate_cache();
        self.mount = mount;
        self.serial = volume.layout.serial;
        self.card_id = volume.disk.cache_id();
        if let Some(selected) = selection {
            let expected = selected.original.location;
            if expected.source != mount.source
                || expected.serial != self.serial
                || expected.card_id != self.card_id
            {
                return Err(Failure::Missing);
            }
        }
        volume
            .begin_directory(&mut self.dir, None)
            .map_err(Failure::Fat)?;
        self.selection = selection;
        self.phase = Phase::Root(None);
        Ok(())
    }

    /// One FAT/directory/data step or one bounded in-RAM parse. Device errors
    /// leave the job intact so a cooperative transport can retry Pending.
    /// Cancel on any terminal device error after retiring the transport.
    pub fn poll<D: BlockDevice>(
        &mut self,
        mount: Mount,
        volume: &mut OwnedFat32<D>,
        text: &mut [u8; MAX_BYTES],
    ) -> Result<Step, Failure<D::Error>> {
        let result = self.poll_step(mount, volume, text);
        if let Err(error) = &result
            && !matches!(error, Failure::Fat(Error::Device(_)))
        {
            self.cancel();
        }
        result
    }

    fn poll_step<D: BlockDevice>(
        &mut self,
        mount: Mount,
        volume: &mut OwnedFat32<D>,
        text: &mut [u8; MAX_BYTES],
    ) -> Result<Step, Failure<D::Error>> {
        if matches!(self.phase, Phase::Done) {
            return Ok(Step::Done);
        }
        if self.mount != mount
            || self.serial != volume.layout.serial
            || self.card_id != volume.disk.cache_id()
        {
            return Err(Failure::StaleMount);
        }

        if let Phase::Read(cursor) = &mut self.phase {
            if self.used as u64 != cursor.byte_len() {
                return match volume.poll_file(cursor, self.used as u64, &mut text[self.used..]) {
                    Ok(FileStep::Read(n)) => {
                        self.used += n;
                        Ok(Step::Pending)
                    }
                    Ok(FileStep::Pending) => Ok(Step::Pending),
                    Err(error @ Error::Device(_)) => Err(Failure::Fat(error)),
                    Err(_) => self.rejected(Rejection::Chain),
                };
            }
            // The card can disappear between the last data sector and parse.
            volume.check_media().map_err(Failure::Fat)?;
            let bytes = &text[..self.used];
            let original = Original {
                location: self.location(),
                bytes: self.used as u32,
                content: hash(HASH_START, bytes.iter().copied()),
            };
            if let Some(selected) = self.selection
                && original != selected.original
            {
                return Err(Failure::Changed);
            }
            let rate = self
                .selection
                .map_or(VALIDATION_RATE, |selected| selected.rate);
            let parsed = import::parse("", bytes, rate).map_err(|error| Rejection::Text {
                line: error.line,
                slot: error.slot,
                reason: error.reason,
            });
            return match parsed {
                Err(error) => self.rejected(error),
                Ok(import) if self.selection.is_some() => {
                    self.phase = Phase::Done;
                    Ok(Step::Imported(import))
                }
                Ok(_) => {
                    self.phase = Phase::Files;
                    Ok(Step::Row(Row {
                        location: original.location,
                        result: Ok(original),
                    }))
                }
            };
        }

        let step = volume
            .poll_dir(self.dir.as_mut().ok_or(Failure::StaleMount)?)
            .map_err(Failure::Fat)?;
        match step {
            DirectoryStep::Pending => Ok(Step::Pending),
            DirectoryStep::Entry(entry) => {
                self.alias = entry.name;
                let name = self.name();
                if let Phase::Root(found) = self.phase {
                    if name.is_eq() {
                        if found.is_some() {
                            return Err(Failure::AmbiguousPath);
                        }
                        if !entry.is_dir() {
                            return Err(Failure::Fat(Error::NotDirectory));
                        }
                        let first = entry.first_cluster();
                        if first == volume.layout.root {
                            return Err(Failure::Fat(Error::Cycle));
                        }
                        self.phase = Phase::Root(Some(first));
                    }
                } else if name.is_text() {
                    self.path = name.path();
                    if let Some(selected) = &mut self.selection {
                        if self.path == selected.original.location.path {
                            if selected.file.is_some() || entry.is_dir() {
                                return Err(Failure::AmbiguousPath);
                            }
                            selected.file = Some((entry.first_cluster(), entry.size));
                        }
                    } else if !entry.is_dir() {
                        return self.begin_read(volume, entry);
                    }
                }
                Ok(Step::Pending)
            }
            DirectoryStep::End => {
                if let Phase::Root(Some(first)) = self.phase {
                    volume
                        .begin_directory(&mut self.dir, Some(Entry::from_directory(first)))
                        .map_err(Failure::Fat)?;
                    self.phase = Phase::Files;
                    Ok(Step::Pending)
                } else if let Some(selected) = self.selection {
                    let (first, size) = selected.file.ok_or(Failure::Missing)?;
                    if size != selected.original.bytes {
                        return Err(Failure::Changed);
                    }
                    self.path = selected.original.location.path;
                    self.begin_read(volume, Entry::from_file(first, size))
                } else {
                    self.phase = Phase::Done;
                    Ok(Step::Done)
                }
            }
        }
    }

    fn begin_read<D: BlockDevice>(
        &mut self,
        volume: &OwnedFat32<D>,
        entry: Entry,
    ) -> Result<Step, Failure<D::Error>> {
        if entry.size == 0 {
            return self.rejected(Rejection::Empty);
        }
        if entry.size > MAX_BYTES as u32 {
            return self.rejected(Rejection::TooLarge);
        }
        match volume.file_cursor(entry) {
            Ok(cursor) => {
                self.used = 0;
                self.phase = Phase::Read(cursor);
                Ok(Step::Pending)
            }
            Err(_) => self.rejected(Rejection::Chain),
        }
    }

    fn rejected<E>(&mut self, reason: Rejection) -> Result<Step, Failure<E>> {
        if self.selection.is_some() {
            return Err(Failure::Rejected(reason));
        }
        self.phase = Phase::Files;
        Ok(Step::Row(Row {
            location: self.location(),
            result: Err(reason),
        }))
    }

    fn location(&self) -> Location {
        Location {
            source: self.mount.source,
            serial: self.serial,
            card_id: self.card_id,
            path: self.path,
        }
    }
}

impl Default for Discovery {
    fn default() -> Self {
        Self::new()
    }
}
