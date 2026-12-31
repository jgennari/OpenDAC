use opendac::ui::peq::{Id, ListRequest, Row, Source};
use opendac_board::fat::peq::{Location, Rejection, Source as Medium};

#[path = "../src/bin/player/media/equalizer/rows.rs"]
mod rows;
use rows::{BOTH, ImportRow, PAGE, Pages, Window, flag, viewport};

fn entry(id: u32, first: u8, source: Medium, valid: bool) -> ImportRow {
    let mut name = [0; 32];
    name[0] = first;
    ImportRow {
        row: Row {
            id: Id::Imported(id),
            name,
            volume: [0; 4],
            valid,
        },
        location: Location {
            source,
            serial: 0,
            card_id: None,
            path: u64::from(id),
        },
        data: if valid {
            Ok((123, 42))
        } else {
            Err(Rejection::Empty)
        },
    }
}

#[test]
fn pages_include_both_volumes_and_preserve_total_and_rejected_counts() {
    let entries = [
        entry(7, b'Z', Medium::Sd, true),
        entry(2, b'a', Medium::Sd, true),
        entry(5, b'X', Medium::Internal, false),
        entry(3, b'b', Medium::Internal, true),
        entry(1, b'A', Medium::Internal, true),
        entry(6, b'y', Medium::Sd, true),
        entry(4, b'C', Medium::Sd, true),
    ];
    let mut first = Window::EMPTY;
    for entry in entries {
        first.add(entry, None);
    }
    assert_eq!(
        first.rows.map(|value| value.unwrap().row.id),
        [1, 2, 3, 4].map(Id::Imported)
    );
    assert_eq!((first.count, first.rejected), (7, 1));

    let mut second = Window {
        first: PAGE as u16,
        ..Window::EMPTY
    };
    for entry in entries {
        second.add(entry, first.rows[PAGE - 2].as_ref());
    }
    assert_eq!(
        second.rows.map(|value| value.unwrap().row.id),
        [4, 5, 6, 7].map(Id::Imported)
    );
    assert_eq!(second.first, PAGE as u16);

    assert_eq!((second.count, second.rejected), (7, 1));
    assert_eq!(second.rows[1].unwrap().original(), Err(Rejection::Empty));
    assert_eq!(second.rows[2].unwrap().original().unwrap().bytes, 42);
}

#[test]
fn viewport_resolves_stable_focus_and_includes_preceding_rows_at_end() {
    let entries = [4, 5, 6, 7].map(|id| Some(entry(id, b'X', Medium::Sd, true).row));
    let request = ListRequest {
        source: Source::Imported,
        index: 1,
        anchor: Some(Id::Imported(7)),
    };
    let rows = viewport(request, 4, 7, 0, false, entries.len(), |i| {
        entries.get(i).copied().flatten()
    });
    assert_eq!((rows.index, rows.first), (7, 5));
    assert_eq!(
        rows.rows.map(|row| row.unwrap().id),
        [5, 6, 7].map(Id::Imported)
    );
}

#[test]
fn sd_playback_pages_publish_without_internal_and_merge_from_the_head_at_idle() {
    let sd = |pages: &mut Pages| {
        for id in (1..=12).rev() {
            pages.add(entry(id, b'A' + id as u8, Medium::Sd, id != 12));
        }
        pages.done(Medium::Sd);
    };
    let request = |index, anchor: Option<u32>| ListRequest {
        source: Source::Imported,
        index,
        anchor: anchor.map(Id::Imported),
    };

    let mut pages = Pages::EMPTY;
    pages.scope = flag(Medium::Sd);
    pages.reset(); // Rescan while playing SD
    sd(&mut pages);
    let first = pages.list(request(2, None));
    assert_eq!(
        (first.count, first.rejected, first.scanning),
        (12, 1, false)
    );
    assert_eq!(
        first.rows.map(|row| row.unwrap().id),
        [1, 2, 3].map(Id::Imported)
    );

    let waiting = pages.list(request(5, None));
    assert!(waiting.scanning);
    assert_eq!(waiting.index, 4);
    assert_eq!(waiting.rows[1].unwrap().id, Id::Imported(4));
    assert_eq!(pages.scans, flag(Medium::Sd));

    sd(&mut pages);
    let second = pages.list(request(4, Some(4)));
    assert_eq!(second.index, 5);
    assert!(!second.scanning);
    assert_eq!(
        second.rows.map(|row| row.unwrap().id),
        [4, 5, 6].map(Id::Imported)
    );

    // A fast turn can skip a window. Keep focusing a scanned row until
    // the scan reaches the requested index.
    let waiting = pages.list(request(12, None));
    assert_eq!(waiting.index, 7);
    sd(&mut pages);
    let waiting = pages.list(request(7, Some(7)));
    assert!(waiting.scanning);
    assert_eq!(waiting.index, 10);
    assert_eq!(waiting.rows[1].unwrap().id, Id::Imported(10));
    sd(&mut pages);
    let last = pages.list(request(10, Some(10)));
    assert!(!last.scanning);
    assert_eq!(last.index, 12);
    assert_eq!(
        last.rows.map(|row| row.unwrap().id),
        [10, 11, 12].map(Id::Imported)
    );
    assert!(!last.rows[2].unwrap().valid);
    assert!(pages.find(Id::Imported(12)).is_some());

    // Internal names can sort before the SD pivot. Start from the head
    // with fresh counts instead of adding Internal to the last SD page.
    pages.scope = BOTH;
    pages.reset();
    sd(&mut pages);
    let waiting = pages.list(request(12, Some(12)));
    assert_eq!((waiting.count, waiting.scanning), (0, true));
    assert!(pages.find(Id::Imported(12)).is_none());
    pages.add(entry(13, b'A', Medium::Internal, true));
    pages.done(Medium::Internal);
    let merged = pages.list(request(1, None));
    assert_eq!(
        (merged.count, merged.rejected, merged.scanning),
        (13, 1, false)
    );
    assert_eq!(merged.rows[1].unwrap().id, Id::Imported(13));
    assert_eq!(merged.rows[2].unwrap().id, Id::Imported(1));
}
