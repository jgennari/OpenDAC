//! Exact spans within the linked and runtime executable windows.

use super::measure_optional;
use crate::elf::{Elf, SHN_UNDEF};
use crate::json::Node;
use crate::{memory, split};
use opendac::nano_layout as layout;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Budget {
    region: &'static str,
    start: u32,
    used_end: u32,
    window_end: u32,
    populated_end: u32,
    policy_end: u32,
}

const REGIONS: &[&str] = &[
    "resident_low_rx",
    "resident_proof",
    "core_a_extension",
    "cal_retained",
    "cal_runtime",
    "cal_runtime_mirror",
];

impl Budget {
    pub(super) fn same_region(self, other: Self) -> bool {
        self.region == other.region
    }

    fn valid(self) -> bool {
        self.start < self.used_end
            && self.used_end <= self.populated_end
            && self.populated_end <= self.window_end
            && self.used_end <= self.policy_end
            && self.policy_end <= self.window_end
    }

    pub(super) fn collect(elf: &Elf<'_>, low_rx_free: u64) -> Result<Vec<Self>, String> {
        let value = |name: &str| match elf.symbols_named(name).as_slice() {
            [symbol] if symbol.shndx != SHN_UNDEF => Ok(symbol.value),
            _ => Err(format!("missing or ambiguous budget symbol {name}")),
        };
        let proof = elf
            .section_by_name(".high_page")
            .ok_or("missing proof page")?;
        let minimum = memory::minimum_low_rx_free_bytes(crate::nano::PLAYER_PROFILE) as u32;
        // The memory verifier has already checked the section bounds and minimum.
        let mut budgets = vec![
            Self {
                region: "resident_low_rx",
                start: layout::RX_BASE,
                used_end: proof.addr - low_rx_free as u32,
                window_end: proof.addr,
                populated_end: proof.addr,
                policy_end: proof.addr - minimum,
            },
            Self {
                region: "resident_proof",
                start: proof.addr,
                used_end: proof.addr + proof.size,
                window_end: proof.addr + proof.size,
                populated_end: proof.addr + proof.size,
                policy_end: proof.addr + proof.size,
            },
        ];
        if let Some((extension, load)) = split::extension(elf)? {
            budgets.extend([
                Self {
                    region: "core_a_extension",
                    start: extension.addr,
                    used_end: value("__core_a_extension_used_end")?,
                    window_end: extension.addr + extension.size,
                    populated_end: load.vaddr + load.filesz,
                    policy_end: extension.addr + extension.size,
                },
                Self {
                    region: "cal_retained",
                    start: value("__cal_rx_source")?,
                    used_end: value("__cal_rx_limit")?,
                    window_end: extension.addr,
                    populated_end: extension.addr,
                    policy_end: extension.addr,
                },
                Self {
                    region: "cal_runtime",
                    start: value("__cal_rx_base")?,
                    used_end: value("__cal_rx_end")?,
                    window_end: value("__catalog_start")?,
                    populated_end: value("__cal_rx_end")?,
                    policy_end: value("__cal_rx_base")? + layout::CAL_RETAINED_BYTES,
                },
            ]);
        } else if elf.has_symbol("__cal_rx_base") {
            // Unified layouts mirrored the whole resident low RX span.
            let end = value("__cal_rx_end")?;
            budgets.push(Self {
                region: "cal_runtime_mirror",
                start: value("__cal_rx_base")?,
                used_end: end,
                window_end: end,
                populated_end: end,
                policy_end: end,
            });
        }
        if let Some(row) = budgets.iter().find(|row| !row.valid()) {
            return Err(format!("invalid executable budget for {}", row.region));
        }
        Ok(budgets)
    }

    pub(super) fn snapshot(self) -> String {
        let Self {
            region,
            start,
            used_end,
            window_end,
            populated_end,
            policy_end,
        } = self;
        format!("{region}\t{start}\t{used_end}\t{window_end}\t{populated_end}\t{policy_end}\n")
    }

    pub(super) fn parse(line: &str) -> Option<Self> {
        let mut fields = line.split('\t');
        let name = fields.next()?;
        let mut address = || fields.next()?.parse().ok();
        let row = Self {
            region: REGIONS.iter().copied().find(|&region| region == name)?,
            start: address()?,
            used_end: address()?,
            window_end: address()?,
            populated_end: address()?,
            policy_end: address()?,
        };
        (fields.next().is_none() && row.valid()).then_some(row)
    }

    pub(super) fn used(self) -> u32 {
        self.used_end - self.start
    }

    pub(super) fn populated(self) -> u32 {
        self.populated_end - self.start
    }

    fn quantities(self) -> [(&'static str, u32); 7] {
        [
            ("used", self.used()),
            ("populated", self.populated()),
            ("physical_capacity", self.window_end - self.start),
            ("physical_free", self.window_end - self.used_end),
            ("policy_capacity", self.policy_end - self.start),
            ("policy_free", self.policy_end - self.used_end),
            ("policy_reserved", self.window_end - self.policy_end),
        ]
    }

    pub(super) fn render(self, baseline: &[Self]) -> Node {
        let previous = self.baseline(baseline).map(Self::quantities);
        let addresses = [
            ("start_address", self.start),
            ("used_end_address", self.used_end),
            ("window_end_address", self.window_end),
            ("populated_end_address", self.populated_end),
            ("policy_end_address", self.policy_end),
        ];
        Node::object(
            std::iter::once(("region", Node::Str(self.region.into())))
                .chain(addresses.map(|(key, value)| (key, Node::UInt(value.into()))))
                .chain(
                    self.quantities()
                        .into_iter()
                        .enumerate()
                        .map(|(i, (key, value))| {
                            (
                                key,
                                measure_optional(
                                    value.into(),
                                    previous.map(|rows| rows[i].1.into()),
                                ),
                            )
                        }),
                ),
        )
    }

    fn baseline(self, baseline: &[Self]) -> Option<Self> {
        baseline.iter().find(|row| self.same_region(**row)).copied()
    }

    pub(super) fn print(self, baseline: &[Self]) {
        let Self {
            region,
            start,
            used_end,
            window_end,
            ..
        } = self;
        let [
            (_, used),
            (_, populated),
            (_, capacity),
            (_, free),
            (_, policy),
            (_, remaining),
            _,
        ] = self.quantities();
        let delta = self.baseline(baseline).map_or_else(
            || String::from("baseline unavailable"),
            |previous| {
                format!(
                    "used {:+} B, physical free {:+} B, policy free {:+} B",
                    i64::from(self.used()) - i64::from(previous.used()),
                    i64::from(free) - i64::from(previous.window_end - previous.used_end),
                    i64::from(remaining) - i64::from(previous.policy_end - previous.used_end)
                )
            },
        );
        println!("  {region} [{start:#010x}..{window_end:#010x}), used end {used_end:#010x}");
        println!("    {used}/{capacity} B used, {populated} B populated, {free} B physical free");
        println!("    {policy} B policy capacity, {remaining} B policy free ({delta})");
    }
}
