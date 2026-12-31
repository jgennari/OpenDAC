//! Recoverable PEQ records on the checked Internal FAT32 volume.

use super::{EOC, File, Sector, Storage, Volume, data_lba, dword, hash, put32, word};
use opendac::peq::{Band, Kind, NAMES, Profile};

mod wire;

pub const CAPACITY: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Storage,
    Corrupt,
    Full,
    NameTaken,
    Invalid,
    Missing,
    DisableFirst,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Medium {
    Internal,
    Sd,
    BuiltIn,
}

/// Persistent import reference. The discovery layer supplies the fingerprints
/// from the volume identity, full canonical path and exact original bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Original {
    pub id: u32,
    pub medium: Medium,
    pub volume: u32,
    pub path: u32,
    pub length: u32,
    pub content: u32,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Selected {
    #[default]
    None,
    BuiltIn(u8),
    Imported(Original),
    User(u32),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Policy {
    #[default]
    Manual,
    Auto,
    Once,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Selection {
    pub source: Selected,
    pub enabled: bool,
    pub policy: Policy,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Preset {
    pub id: u32,
    pub original: Option<Original>,
    pub name: [u8; 32],
    pub profile: Profile,
}

#[derive(Clone, Copy, Default)]
struct Manifest {
    generation: u32,
    refs: [u32; CAPACITY],
    selection: Selection,
    preamp: Option<i16>,
}

/// Distinct sectors for FAT traversal/readback and an immutable pending record.
pub struct Scratch {
    io: Sector,
    record: Sector,
}

impl Default for Scratch {
    fn default() -> Self {
        Self {
            io: [0; 512],
            record: [0; 512],
        }
    }
}

impl Scratch {
    pub fn sector(&mut self) -> &mut Sector {
        &mut self.io
    }
}

/// A short-lived exclusive session. Reopen after any failed mutating operation.
pub struct Store<'a, D> {
    volume: Volume<'a, D>,
    manifest: Manifest,
    record: &'a mut Sector,
    copy: bool,
}

impl<'a, D: Storage> Store<'a, D> {
    pub fn open(device: &'a mut D, scratch: &'a mut Scratch) -> Result<Self, Error> {
        let mut volume = Volume::open(device, &mut scratch.io).ok_or(Error::Storage)?;
        let (a, a_present) = read_manifest(&mut volume, false)?;
        let (b, b_present) = read_manifest(&mut volume, true)?;
        let (manifest, copy) = match (a, b) {
            (Some(a), Some(b)) if a.generation == b.generation => return Err(Error::Corrupt),
            (Some(a), Some(b)) if b.generation > a.generation => (b, true),
            (Some(a), _) => (a, false),
            (_, Some(b)) => (b, true),
            (None, None) if a_present || b_present => return Err(Error::Corrupt),
            (None, None) => (Manifest::default(), true),
        };
        Ok(Self {
            volume,
            manifest,
            record: &mut scratch.record,
            copy,
        })
    }

    pub fn selection(&self) -> Selection {
        self.manifest.selection
    }

    /// Enumerate physical slots from 0 through CAPACITY - 1. Empty slots
    /// may be skipped or reused. Use Preset::id for list focus and selection.
    pub fn preset_at(&mut self, slot: usize) -> Result<Option<Preset>, Error> {
        let reference = *self.manifest.refs.get(slot).ok_or(Error::Invalid)?;
        if reference == 0 {
            return Ok(None);
        }
        let bytes = read(&mut self.volume, slot + 1, reference & 1 != 0)?.ok_or(Error::Corrupt)?;
        wire::preset(bytes, reference >> 1)
            .map(Some)
            .ok_or(Error::Corrupt)
    }

    pub fn preset(&mut self, id: u32) -> Result<Preset, Error> {
        Ok(self.find(id)?.1)
    }

    fn find(&mut self, id: u32) -> Result<(usize, Preset), Error> {
        for slot in 0..CAPACITY {
            if let Some(preset) = self.preset_at(slot)?
                && preset.id == id
            {
                return Ok((slot, preset));
            }
        }
        Err(Error::Missing)
    }

    pub fn selection_preamp(&self) -> Option<i16> {
        self.manifest.preamp
    }

    pub fn select(&mut self, selection: Selection) -> Result<(), Error> {
        self.select_with_preamp(selection, None)
    }

    pub fn select_with_preamp(
        &mut self,
        selection: Selection,
        preamp: Option<i16>,
    ) -> Result<(), Error> {
        if preamp.is_some_and(|value| !(-240..=120).contains(&value)) {
            return Err(Error::Invalid);
        }
        if !valid_selection(selection) {
            return Err(Error::Invalid);
        }
        if let Selected::User(id) = selection.source {
            self.find(id)?;
        }
        if selection == self.manifest.selection && preamp == self.manifest.preamp {
            return Ok(());
        }
        let next = Manifest {
            generation: self.next()?,
            selection,
            preamp,
            ..self.manifest
        };
        self.commit(next)
    }

    /// Save an existing preset or allocate a new immutable ID. Pass a
    /// confirmed activation to commit the preset and its selection together.
    pub fn save(
        &mut self,
        id: Option<u32>,
        original: Option<Original>,
        name: [u8; 32],
        profile: Profile,
        activate: Option<(bool, Policy)>,
    ) -> Result<Preset, Error> {
        if !valid_name(&name) || !profile.valid(40_001) {
            return Err(Error::Invalid);
        }
        let mut free = None;
        let mut existing = None;
        for slot in 0..CAPACITY {
            if let Some(preset) = self.preset_at(slot)? {
                if Some(preset.id) == id {
                    existing = Some((slot, preset.original));
                } else if name.eq_ignore_ascii_case(&preset.name) {
                    return Err(Error::NameTaken);
                }
            } else if free.is_none() {
                free = Some(slot);
            }
        }
        let (slot, original) = match id {
            Some(_) => existing.ok_or(Error::Missing)?,
            None => (free.ok_or(Error::Full)?, original),
        };
        let generation = self.next()?;
        let preset = Preset {
            id: id.unwrap_or(generation),
            original,
            name,
            profile,
        };
        let copy = self.manifest.refs[slot] & 1 == 0;
        self.record.fill(0);
        wire::encode_preset(self.record, generation, preset);
        write(&mut self.volume, slot + 1, copy, self.record)?;
        let mut next = Manifest {
            generation,
            ..self.manifest
        };
        next.refs[slot] = generation << 1 | u32::from(copy);
        if let Some((enabled, policy)) = activate {
            next.preamp = None;
            next.selection = Selection {
                source: Selected::User(preset.id),
                enabled,
                policy,
            };
        }
        self.commit(next)?;
        Ok(preset)
    }

    pub fn rename(&mut self, id: u32, name: [u8; 32]) -> Result<Preset, Error> {
        let preset = self.preset(id)?;
        self.save(Some(id), preset.original, name, preset.profile, None)
    }

    pub fn delete(&mut self, id: u32) -> Result<(), Error> {
        let active = self.manifest.selection.source == Selected::User(id);
        if active && self.manifest.selection.enabled {
            return Err(Error::DisableFirst);
        }
        let (slot, _) = self.find(id)?;
        let mut next = Manifest {
            generation: self.next()?,
            ..self.manifest
        };
        next.refs[slot] = 0;
        if active {
            next.selection = Selection::default();
            next.preamp = None;
        }
        self.commit(next)
    }

    fn next(&self) -> Result<u32, Error> {
        (self.manifest.generation < u32::MAX >> 1)
            .then(|| self.manifest.generation + 1)
            .ok_or(Error::Full)
    }

    fn commit(&mut self, manifest: Manifest) -> Result<(), Error> {
        self.record.fill(0);
        wire::encode_manifest(self.record, &manifest);
        let copy = !self.copy;
        write(&mut self.volume, 0, copy, self.record)?;
        self.manifest = manifest;
        self.copy = copy;
        Ok(())
    }
}

fn valid_name(name: &[u8; 32]) -> bool {
    let length = name
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(name.len());
    let Ok(text) = core::str::from_utf8(&name[..length]) else {
        return false;
    };
    !text.is_empty()
        && !text.starts_with(' ')
        && !text.ends_with(' ')
        && name[..length].iter().all(|&b| b >= 32 && b != 127)
        && name[length..].iter().all(|&b| b == 0)
}

fn valid_selection(selection: Selection) -> bool {
    match selection.source {
        Selected::None => !selection.enabled,
        Selected::BuiltIn(index) => usize::from(index) < NAMES.len(),
        Selected::Imported(original) => original.medium != Medium::BuiltIn,
        Selected::User(id) => id != 0,
    }
}

fn file(slot: usize, copy: bool) -> File {
    let mut name = *b"ODPEQ00ABIN";
    name[5] += (slot / 10) as u8;
    name[6] += (slot % 10) as u8;
    name[7] += u8::from(copy);
    File {
        name,
        size: 512,
        tagged: true,
    }
}

fn read_manifest<D: Storage>(
    volume: &mut Volume<'_, D>,
    copy: bool,
) -> Result<(Option<Manifest>, bool), Error> {
    match read(volume, 0, copy) {
        Ok(Some(bytes)) => Ok((wire::manifest(bytes), true)),
        Ok(None) => Ok((None, false)),
        Err(Error::Corrupt) => Ok((None, true)),
        Err(error) => Err(error),
    }
}

fn metadata_error<D>(volume: &Volume<'_, D>) -> Error {
    if volume.read_failed {
        Error::Storage
    } else {
        Error::Corrupt
    }
}

fn read<'a, D: Storage>(
    volume: &'a mut Volume<'_, D>,
    slot: usize,
    copy: bool,
) -> Result<Option<&'a Sector>, Error> {
    let file = file(slot, copy);
    let root = volume
        .root(file, None)
        .ok_or_else(|| metadata_error(volume))?;
    let Some(cluster) = root.file else {
        return Ok(None);
    };
    let lba = checked_lba(volume, file, cluster)?;
    volume.read(lba).ok_or(Error::Storage)?;
    Ok(Some(volume.sector))
}

fn checked_lba<D: Storage>(
    volume: &mut Volume<'_, D>,
    file: File,
    cluster: u32,
) -> Result<u32, Error> {
    if volume.link(cluster).ok_or_else(|| metadata_error(volume))? < EOC {
        return Err(Error::Corrupt);
    }
    volume
        .root(file, Some(cluster))
        .ok_or_else(|| metadata_error(volume))?;
    Ok(data_lba(cluster))
}

fn write<D: Storage>(
    volume: &mut Volume<'_, D>,
    slot: usize,
    copy: bool,
    record: &Sector,
) -> Result<(), Error> {
    fn program<D: Storage>(volume: &mut Volume<'_, D>, lba: u32, record: &Sector) -> Option<()> {
        volume.device.write_sector(lba, record).then_some(())?;
        volume.read(lba)?;
        (volume.sector == record).then_some(())
    }
    let file = file(slot, copy);
    let root = volume
        .root(file, None)
        .ok_or_else(|| metadata_error(volume))?;
    if let Some(cluster) = root.file {
        let lba = checked_lba(volume, file, cluster)?;
        program(volume, lba, record).ok_or(Error::Storage)?;
    } else {
        if root.vacant.is_none() {
            return Err(Error::Full);
        }
        let cluster = volume
            .free()
            .ok_or_else(|| metadata_error(volume))?
            .ok_or(Error::Full)?;
        volume
            .create(file, root, cluster, |volume, cluster| {
                program(volume, data_lba(cluster), record)
            })
            .ok_or(Error::Storage)?;
    }
    Ok(())
}
