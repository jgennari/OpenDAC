//! Bounded, sorted import pages. A later page starts after the
//! preceding page's overlap key and scans the available volumes for the next keys.

use core::cmp::Ordering;
use opendac::ui::peq::{Id, ListRequest, Row, Rows};
use opendac_board::fat::peq::{Location, Original, Rejection, Source as Medium};

pub(super) const PAGE: usize = 4;
pub(super) const BOTH: u8 = flag(Medium::Internal) | flag(Medium::Sd);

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

    pub(super) fn add(&mut self, row: ImportRow, after: Option<&ImportRow>) {
        self.count = self.count.saturating_add(1);
        self.rejected = self.rejected.saturating_add(u16::from(!row.row.valid));
        if after.is_some_and(|pivot| row.key(pivot) != Ordering::Greater) {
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

pub(super) struct Pages {
    pub(super) scope: u8,
    pub(super) scans: u8,
    window: Window,
    building: Window,
    forward: bool,
    seek: u16,
}

impl Pages {
    pub(super) const EMPTY: Self = Self {
        scope: BOTH,
        scans: BOTH,
        window: Window::EMPTY,
        building: Window::EMPTY,
        forward: false,
        seek: 0,
    };

    fn begin(&mut self, forward: bool) {
        self.building = Window::EMPTY;
        if forward {
            self.building.first = self.window.first.saturating_add((PAGE - 1) as u16);
        }
        self.forward = forward;
        self.scans = self.scope;
    }

    pub(super) fn reset(&mut self) {
        self.window = Window::EMPTY;
        self.seek = 0;
        self.begin(false);
    }

    pub(super) fn add(&mut self, row: ImportRow) {
        let after = if self.forward {
            self.window.rows[PAGE - 2].as_ref()
        } else {
            None
        };
        self.building.add(row, after);
    }

    pub(super) fn done(&mut self, source: Medium) {
        self.scans &= !flag(source);
        if self.scans == 0 {
            if self.building.len == 0 && self.forward {
                self.reset();
            } else if self.seek != 0 || self.window.len == 0 {
                self.window = self.building;
            }
        }
    }

    #[inline(never)]
    pub(super) fn find(&self, id: Id) -> Option<&ImportRow> {
        self.window
            .rows
            .iter()
            .flatten()
            .find(|entry| entry.row.id == id)
    }

    pub(super) fn list(&mut self, mut request: ListRequest) -> Rows {
        // Navigation clears the anchor. While a page is loading, keep the
        // requested index separately from the visible, selectable focus.
        if request.anchor.is_none() {
            self.seek = request.index;
        }
        let index = self.seek.min(self.window.count);
        if index != 0 {
            let first = self.window.first;
            let last = first.saturating_add((self.window.len as u16).saturating_sub(1));
            if index < first {
                if self.scans == 0 {
                    self.begin(false);
                }
                request.index = first;
            } else if index > last {
                if self.scans == 0 {
                    self.begin(true);
                }
                request.index = last;
            } else {
                request.index = index;
                self.seek = 0;
            }
            request.anchor = None;
        }
        let window = &self.window;
        viewport(
            request,
            window.first,
            window.count,
            window.rejected,
            self.scans != 0,
            window.len,
            |i| window.rows.get(i)?.as_ref().map(|entry| entry.row),
        )
    }
}

pub(super) fn viewport(
    request: ListRequest,
    first: u16,
    count: u16,
    rejected: u16,
    scanning: bool,
    len: usize,
    row: impl Fn(usize) -> Option<Row>,
) -> Rows {
    let index = request
        .anchor
        .and_then(|id| (0..len).find(|&i| row(i).is_some_and(|row| row.id == id)))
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
                .and_then(|j| row(j as usize))
        }),
    }
}

pub(super) const fn flag(source: Medium) -> u8 {
    match source {
        Medium::Internal => 1,
        Medium::Sd => 2,
    }
}
