use opendac::ui::peq::{Id, ListRequest, Row, Source};
use opendac_board::fat::peq::{Location, Rejection, Source as Medium};

#[path = "../src/bin/player/media/equalizer/rows.rs"]
mod rows;
use rows::{ImportRow, PAGE, Window, viewport};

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
        second.add(entry, first.rows[PAGE - 2]);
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
