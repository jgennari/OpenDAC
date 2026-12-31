//! Bounded, sorted import pages. A later page starts after the
//! preceding page's last key and scans both volumes for the next keys.

use core::cmp::Ordering;
use opendac::ui::peq::{ListRequest, Row, Rows};
use opendac_board::fat::peq::{Location, Original, Rejection, Source as Medium};

pub(super) const PAGE: usize = 4;

#[derive(Clone, Copy)]
pub(super) struct ImportRow {
    pub(super) row: Row,
    pub(super) location: Location,
    pub(super) data: Result<(u64, u32), Rejection>,
}

impl ImportRow {
    pub(super) fn original(self) -> Result<Original, Rejection> {
        self.data.map(|(content, bytes)| Original {
            location: self.location,
            content,
            bytes,
        })
    }

    fn key(&self, other: &Self) -> Ordering {
        self.row
            .name
            .iter()
            .map(u8::to_ascii_lowercase)
            .cmp(other.row.name.iter().map(u8::to_ascii_lowercase))
            .then_with(|| flag(self.location.source).cmp(&flag(other.location.source)))
            .then_with(|| self.location.path.cmp(&other.location.path))
    }
}

#[derive(Clone, Copy)]
pub(super) struct Window {
    pub(super) rows: [Option<ImportRow>; PAGE],
    pub(super) first: u16,
    pub(super) len: usize,
    pub(super) count: u16,
    pub(super) rejected: u16,
}

impl Window {
    pub(super) const EMPTY: Self = Self {
        rows: [None; PAGE],
        first: 1,
        len: 0,
        count: 0,
        rejected: 0,
    };

    pub(super) fn add(&mut self, row: ImportRow, after: Option<ImportRow>) {
        self.count = self.count.saturating_add(1);
        self.rejected = self.rejected.saturating_add(u16::from(!row.row.valid));
        if after.is_some_and(|pivot| row.key(&pivot) != Ordering::Greater) {
            return;
        }
        let i = self.rows[..self.len].partition_point(|old| old.unwrap().key(&row).is_lt());
        if i == PAGE {
            return;
        }
        self.rows.copy_within(i..self.len.min(PAGE - 1), i + 1);
        self.rows[i] = Some(row);
        self.len = (self.len + 1).min(PAGE);
    }
}

pub(super) fn viewport<const N: usize>(
    request: ListRequest,
    first: u16,
    count: u16,
    rejected: u16,
    scanning: bool,
    rows: [Option<Row>; N],
) -> Rows {
    let index = request
        .anchor
        .and_then(|id| {
            rows.iter()
                .position(|row| row.is_some_and(|row| row.id == id))
        })
        .map_or(request.index.min(count), |i| first.saturating_add(i as u16));
    let top = index.saturating_sub(1).min(count.saturating_sub(2));
    Rows {
        index,
        first: top,
        count,
        rejected,
        scanning,
        rows: core::array::from_fn(|i| {
            (top.saturating_add(i as u16))
                .checked_sub(first)
                .and_then(|j| rows.get(j as usize))
                .copied()
                .flatten()
        }),
    }
}

pub(super) const fn flag(source: Medium) -> u8 {
    match source {
        Medium::Internal => 1,
        Medium::Sd => 2,
    }
}
