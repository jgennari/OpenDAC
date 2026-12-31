use super::peq::{Error, Medium, Original, Policy, Scratch, Selected, Selection, Store};
use super::{DATA, EOC, FAT_SIZE, RESERVED, fat_entry, put32, tests::Disk};
use opendac::peq::{Profile, builtin};

const ORIGINAL: Original = Original {
    id: 617,
    medium: Medium::Sd,
    volume: 83,
    path: 991,
    length: 821,
    content: 2611,
};

fn name(text: &[u8]) -> [u8; 32] {
    let mut name = [0; 32];
    name[..text.len()].copy_from_slice(text);
    name
}

fn open<'a>(disk: &'a mut Disk, scratch: &'a mut Scratch) -> Store<'a, Disk> {
    Store::open(disk, scratch).unwrap()
}

#[test]
fn round_trips_presets_and_selection_with_stock_settings() {
    let mut disk = Disk::new();
    let mut scratch = Scratch::default();
    assert!(super::save(&mut disk, *b"settings"));
    let mut store = open(&mut disk, &mut scratch);
    let mut profile = builtin(6);
    profile.bands[9].hz = 20_000;
    profile.bands[9].gain = -120;
    profile.bands[9].q = 1000;
    profile.preamp = -240;
    let preset = store
        .save(
            None,
            Some(ORIGINAL),
            name(b"Desk"),
            profile,
            Some((true, Policy::Auto)),
        )
        .unwrap();

    let mut store = open(&mut disk, &mut scratch);
    assert_eq!(
        store.selection(),
        Selection {
            source: Selected::User(preset.id),
            enabled: true,
            policy: Policy::Auto
        }
    );
    assert_eq!(store.preset(preset.id), Ok(preset));
    assert_eq!(store.preset_at(0), Ok(Some(preset)));
    assert_eq!(
        store.save(None, None, name(b"desk"), profile, None),
        Err(Error::NameTaken)
    );
    let renamed = store.rename(preset.id, name(b"Desk 2")).unwrap();
    assert_eq!(renamed.original, Some(ORIGINAL));
    assert_eq!(renamed.profile, profile);
    assert_eq!(renamed.id, preset.id);
    let imported = Selection {
        source: Selected::Imported(ORIGINAL),
        enabled: true,
        policy: Policy::Once,
    };
    store.select(imported).unwrap();

    let mut store = open(&mut disk, &mut scratch);
    assert_eq!(store.selection(), imported);
    assert_eq!(store.preset(preset.id), Ok(renamed));
    assert_eq!(super::load(&mut disk), Some(*b"settings"));
}

#[test]
fn every_stopped_write_preserves_the_previous_commit_and_allows_retry() {
    let mut disk = Disk::new();
    let mut scratch = Scratch::default();
    let saved = open(&mut disk, &mut scratch)
        .save(
            None,
            None,
            name(b"First"),
            builtin(1),
            Some((true, Policy::Manual)),
        )
        .unwrap();
    let baseline = disk.writes.len();
    let mut updated = disk.clone();
    open(&mut updated, &mut scratch)
        .save(
            Some(saved.id),
            None,
            name(b"Second"),
            builtin(2),
            Some((false, Policy::Once)),
        )
        .unwrap();
    for stop in baseline..updated.writes.len() {
        let mut cut = disk.clone();
        cut.fail_write = stop;
        assert!(
            open(&mut cut, &mut scratch)
                .save(
                    Some(saved.id),
                    None,
                    name(b"Second"),
                    builtin(2),
                    Some((false, Policy::Once))
                )
                .is_err()
        );
        cut.fail_write = usize::MAX;
        let mut store = open(&mut cut, &mut scratch);
        assert_eq!(store.preset(saved.id), Ok(saved), "write {stop}");
        assert!(store.selection().enabled);
        assert!(store.rename(saved.id, name(b"Retry")).is_ok());
    }
}

#[test]
fn acknowledged_short_writes_fail_independent_readback() {
    let mut disk = Disk::new();
    let mut scratch = Scratch::default();
    let saved = open(&mut disk, &mut scratch)
        .save(
            None,
            None,
            name(b"Old"),
            builtin(1),
            Some((true, Policy::Manual)),
        )
        .unwrap();
    let changed = open(&mut disk, &mut scratch)
        .rename(saved.id, name(b"Latest"))
        .unwrap();
    // Both copies now exist. The next save only touches two data sectors.
    for offset in 0..2 {
        let mut cut = disk.clone();
        cut.short_write = Some((cut.writes.len() + offset, 16));
        assert_eq!(
            open(&mut cut, &mut scratch).rename(saved.id, name(b"Torn")),
            Err(Error::Storage)
        );
        let mut store = open(&mut cut, &mut scratch);
        assert_eq!(store.preset(saved.id), Ok(changed));
        assert!(store.selection().enabled);
    }
}

#[test]
fn deleting_requires_disable_and_slot_reuse_gets_a_new_id() {
    let mut disk = Disk::new();
    let mut scratch = Scratch::default();
    let mut store = open(&mut disk, &mut scratch);
    let saved = store
        .save(
            None,
            None,
            name(b"First"),
            Profile::FLAT,
            Some((true, Policy::Manual)),
        )
        .unwrap();
    assert_eq!(store.delete(saved.id), Err(Error::DisableFirst));
    store
        .select(Selection {
            enabled: false,
            ..store.selection()
        })
        .unwrap();
    store.delete(saved.id).unwrap();

    let mut store = open(&mut disk, &mut scratch);
    assert_eq!(store.selection(), Selection::default());
    assert_eq!(store.preset(saved.id), Err(Error::Missing));
    assert_eq!(store.preset_at(0), Ok(None));
    let other = store
        .save(None, None, saved.name, saved.profile, None)
        .unwrap();
    assert_ne!(other.id, saved.id);
    let mut store = open(&mut disk, &mut scratch);
    assert_eq!(store.preset(saved.id), Err(Error::Missing));
    assert_eq!(store.preset_at(0), Ok(Some(other)));
}

#[test]
fn full_fat_allows_updates_to_provisioned_pairs() {
    let mut disk = Disk::new();
    let mut scratch = Scratch::default();
    let mut store = open(&mut disk, &mut scratch);
    let saved = store
        .save(None, None, name(b"First"), Profile::FLAT, None)
        .unwrap();
    store.rename(saved.id, name(b"Second")).unwrap();

    for page in 0..FAT_SIZE {
        for lba in [RESERVED + page, RESERVED + FAT_SIZE + page] {
            disk.at(lba).fill(0xff);
        }
    }
    let mut store = open(&mut disk, &mut scratch);
    assert_eq!(
        store.save(None, None, name(b"No room"), Profile::FLAT, None),
        Err(Error::Full)
    );
    assert!(store.rename(saved.id, name(b"Third")).is_ok());
}

#[test]
fn rejects_foreign_names_and_recovers_when_inactive_metadata_is_damaged() {
    let mut disk = Disk::new();
    let mut scratch = Scratch::default();
    let entry = &mut disk.at(DATA)[32..64];
    entry[..11].copy_from_slice(b"ODPEQ00ABIN");
    entry[11] = 0x22;
    put32(entry, 28, 512);
    assert!(matches!(
        Store::open(&mut disk, &mut scratch),
        Err(Error::Corrupt)
    ));
    assert!(disk.writes.is_empty());

    let mut disk = Disk::new();
    let mut store = open(&mut disk, &mut scratch);
    let saved = store
        .save(None, None, name(b"First"), Profile::FLAT, None)
        .unwrap();
    store.rename(saved.id, name(b"Second")).unwrap();
    // Mark only the older (A) manifest chain as ambiguous.
    let (lba, offset) = fat_entry(4);
    put32(disk.at(lba + FAT_SIZE), offset, EOC);
    let mut store = open(&mut disk, &mut scratch);
    assert_eq!(store.preset(saved.id).unwrap().name, name(b"Second"));
    assert_eq!(store.rename(saved.id, name(b"Third")), Err(Error::Corrupt));
}

#[test]
fn selection_restores_only_the_confirmed_preamp() {
    let mut disk = Disk::new();
    let mut scratch = Scratch::default();
    let selection = Selection {
        source: Selected::Imported(ORIGINAL),
        enabled: true,
        policy: Policy::Once,
    };
    let mut store = open(&mut disk, &mut scratch);
    store.select(selection).unwrap();
    assert_eq!(open(&mut disk, &mut scratch).selection_preamp(), None);
    let mut store = open(&mut disk, &mut scratch);
    assert_eq!(
        store.select_with_preamp(selection, Some(121)),
        Err(Error::Invalid)
    );
    store.select_with_preamp(selection, Some(-240)).unwrap();

    let mut store = open(&mut disk, &mut scratch);
    assert_eq!(store.selection(), selection);
    assert_eq!(store.selection_preamp(), Some(-240));
    let builtin = Original {
        medium: Medium::BuiltIn,
        id: 2,
        volume: 0,
        path: 0,
        length: 0,
        content: 0,
    };
    let user = store
        .save(
            None,
            Some(builtin),
            name(b"Fork"),
            Profile::FLAT,
            Some((true, Policy::Manual)),
        )
        .unwrap();
    let mut store = open(&mut disk, &mut scratch);
    assert_eq!(store.preset(user.id).unwrap().original, Some(builtin));
    assert_eq!(store.selection_preamp(), None);
}
