use super::*;

const MANIFEST: &[u8; 8] = b"ODPEQM01";
const PRESET: &[u8; 8] = b"ODPEQP01";
const CHECKSUM: usize = 508;

fn seal(out: &mut Sector) {
    let checksum = hash(&out[..CHECKSUM]);
    put32(out, CHECKSUM, checksum);
}

fn valid(data: &Sector, magic: &[u8; 8]) -> bool {
    &data[..8] == magic && dword(data, CHECKSUM) == hash(&data[..CHECKSUM])
}

fn encode_original(out: &mut [u8], original: Original) {
    out[0] = match original.medium {
        Medium::Internal => 1,
        Medium::Sd => 2,
        Medium::BuiltIn => 3,
    };
    for (offset, value) in [
        original.id,
        original.volume,
        original.path,
        original.length,
        original.content,
    ]
    .into_iter()
    .enumerate()
    {
        put32(out, 1 + offset * 4, value);
    }
}

fn original(data: &[u8]) -> Option<Option<Original>> {
    let medium = match data[0] {
        0 => return Some(None),
        1 => Medium::Internal,
        2 => Medium::Sd,
        3 => Medium::BuiltIn,
        _ => return None,
    };
    let original = Original {
        medium,
        id: dword(data, 1),
        volume: dword(data, 5),
        path: dword(data, 9),
        length: dword(data, 13),
        content: dword(data, 17),
    };
    if medium == Medium::BuiltIn
        && (original.id as usize >= NAMES.len()
            || original.volume != 0
            || original.path != 0
            || original.length != 0
            || original.content != 0)
    {
        return None;
    }
    Some(Some(original))
}

pub(super) fn encode_manifest(out: &mut Sector, manifest: &Manifest) {
    out[..8].copy_from_slice(MANIFEST);
    put32(out, 8, manifest.generation);
    let selection = manifest.selection;
    out[12] = u8::from(selection.enabled);
    out[13] = match selection.policy {
        Policy::Manual => 0,
        Policy::Auto => 1,
        Policy::Once => 2,
    };
    out[14] = match selection.source {
        Selected::None => 0,
        Selected::BuiltIn(index) => {
            out[15] = index;
            1
        }
        Selected::User(id) => {
            put32(out, 15, id);
            2
        }
        Selected::Imported(original) => {
            encode_original(&mut out[15..36], original);
            3
        }
    };
    for (slot, reference) in manifest.refs.iter().enumerate() {
        put32(out, 36 + slot * 4, *reference);
    }
    if let Some(preamp) = manifest.preamp {
        out[100] = 1;
        out[101..103].copy_from_slice(&preamp.to_le_bytes());
    }
    seal(out);
}

pub(super) fn manifest(data: &Sector) -> Option<Manifest> {
    if !valid(data, MANIFEST) {
        return None;
    }
    let generation = dword(data, 8);
    if generation == 0 || generation > u32::MAX >> 1 {
        return None;
    }
    let mut refs = [0; CAPACITY];
    for (slot, reference) in refs.iter_mut().enumerate() {
        *reference = dword(data, 36 + slot * 4);
        if *reference == 1 || *reference >> 1 > generation {
            return None;
        }
    }
    let selection = Selection {
        enabled: match data[12] {
            0 => false,
            1 => true,
            _ => return None,
        },
        policy: match data[13] {
            0 => Policy::Manual,
            1 => Policy::Auto,
            2 => Policy::Once,
            _ => return None,
        },
        source: match data[14] {
            0 => Selected::None,
            1 => Selected::BuiltIn(data[15]),
            2 => Selected::User(dword(data, 15)),
            3 => Selected::Imported(original(&data[15..36])??),
            _ => return None,
        },
    };
    let preamp = match data[100] {
        0 => None,
        1 => Some(word(data, 101) as i16)
            .filter(|value| (-240..=120).contains(value))
            .map(Some)?,
        _ => return None,
    };
    valid_selection(selection).then_some(Manifest {
        generation,
        refs,
        selection,
        preamp,
    })
}

pub(super) fn encode_preset(out: &mut Sector, generation: u32, preset: Preset) {
    out[..8].copy_from_slice(PRESET);
    put32(out, 8, generation);
    put32(out, 12, preset.id);
    if let Some(original) = preset.original {
        encode_original(&mut out[16..37], original);
    }
    out[37..69].copy_from_slice(&preset.name);
    out[69..71].copy_from_slice(&preset.profile.preamp.to_le_bytes());
    for (band, data) in preset
        .profile
        .bands
        .iter()
        .zip(out[71..131].chunks_exact_mut(6))
    {
        let kind = match band.kind {
            Kind::Peak => 0,
            Kind::LowShelf => 2,
            Kind::HighShelf => 4,
        };
        data[0] = kind | u8::from(band.enabled);
        data[1] = band.gain as i8 as u8;
        data[2..4].copy_from_slice(&band.hz.to_le_bytes());
        data[4..6].copy_from_slice(&band.q.to_le_bytes());
    }
    seal(out);
}

pub(super) fn preset(data: &Sector, generation: u32) -> Option<Preset> {
    if !valid(data, PRESET) || dword(data, 8) != generation {
        return None;
    }
    let id = dword(data, 12);
    let name = data[37..69].try_into().ok()?;
    if id == 0 || id > generation || !valid_name(&name) {
        return None;
    }
    let mut profile = Profile {
        bands: [Band::NEUTRAL; 10],
        preamp: word(data, 69) as i16,
    };
    for (band, data) in profile.bands.iter_mut().zip(data[71..131].chunks_exact(6)) {
        *band = Band {
            enabled: data[0] & 1 != 0,
            kind: match data[0] >> 1 {
                0 => Kind::Peak,
                1 => Kind::LowShelf,
                2 => Kind::HighShelf,
                _ => return None,
            },
            gain: i16::from(data[1] as i8),
            hz: word(data, 2),
            q: word(data, 4),
        };
    }
    profile.valid(40_001).then_some(Preset {
        id,
        original: original(&data[16..37])?,
        name,
        profile,
    })
}
