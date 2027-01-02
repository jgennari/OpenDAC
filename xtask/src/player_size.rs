//! Linked executable budgets, resident section sizes and approximate symbol attribution.

mod budget;

use budget::Budget;

use crate::elf::{Elf, SHF_ALLOC, SHT_NOBITS, Section, Symbol};
use crate::json::{self, Node};
use crate::{memory, nano, sha256, util};
use std::cmp::Reverse;
use std::path::Path;

const BASELINES: &[(&str, &str, &str)] = &[
    (
        "v1.0.1",
        "fa3fb5ecea403d77e5510c5c6ae1cd5ac5d7ca23",
        include_str!("../data/player-size-v1.0.1.tsv"),
    ),
    (
        "v0.5.6",
        "4ff26b29a16f042e5bf7d9573fb15764afc94961",
        include_str!("../data/player-size-v0.5.6.tsv"),
    ),
];
const USAGE: &str =
    "player-size ELF [--baseline VERSION] [--snapshot | --budget-snapshot | --report PATH]";
const FEATURES: [&str; 10] = [
    "FLAC",
    "MP3",
    "Core B worker",
    "Library and queue",
    "SD and FAT",
    "Display and UI",
    "USB",
    "Playback and codec output",
    "Signal tools",
    "Other or unattributed",
];
const OTHER: usize = FEATURES.len() - 1;

#[derive(Debug, Default, PartialEq, Eq)]
struct Sizes {
    elf_sha256: String,
    rx_sha256: String,
    low_rx_free: u64,
    code: u32,
    constants: u32,
    features: [[u32; 2]; FEATURES.len()],
    budgets: Vec<Budget>,
}

fn feature(name: &str) -> usize {
    let has = |parts: &[&str]| parts.iter().any(|part| name.contains(part));
    // Legacy Rust paths use length-prefixed components and encode qualified
    // impl paths with double dots. PacketVideo contributes C/C++ symbols.
    if has(&["opendac_board4flac", "opendac_board..flac", "cal_flac"]) {
        0
    } else if has(&[
        "opendac_board3mp3",
        "opendac_board..mp3",
        "pvmp3",
        "huffTable",
        "power_one_third",
        "pqmfSynthWin",
        "mp3_",
        "huffman_decode",
        "inv_sfreq",
        "sfbtable",
        "pow_2_1_fourth",
        "pretab",
        "cosTerms_",
        "CosTable_dct32",
        "two_cubic_roots",
        "is_ratio_factor",
        "is_pos_pow_eitgh_root_of_2",
        "_ZL4slen",
        "_ZL7c_alias",
        "_ZL8c_signal",
        "short_win",
        "normal_win",
        "stop_win",
        "start_win",
        "nr_of_sfb_block",
    ]) {
        1
    } else if has(&[
        "opendac_board11decode_core",
        "opendac_board..decode_core",
        "cal_worker",
    ]) {
        2
    } else if has(&[
        "opendac_board7library",
        "opendac_board..library",
        "6player5queue",
        "player..queue",
    ]) {
        3
    } else if has(&[
        "opendac_board2sd",
        "opendac_board..sd",
        "opendac_board3fat",
        "opendac_board..fat",
    ]) {
        4
    } else if has(&["7opendac2ui", "opendac..ui", "6player4oled", "player..oled"]) {
        5
    } else if has(&[
        "6player3usb",
        "player..usb",
        "usb_modes",
        "usb_control",
        "usb_audio",
    ]) {
        6
    } else if has(&[
        "6player6native",
        "6player13native_output",
        "6player11dac_control",
        "player..native",
        "player..dac_control",
        "5media8playback",
        "6device8playback",
        "engine_dma_irq",
    ]) {
        7
    } else if has(&[
        "6player5tools",
        "player..tools",
        "7opendac6signal",
        "7opendac7QUARTER",
        "opendac..signal",
    ]) {
        8
    } else {
        OTHER
    }
}

fn attribute(section: &Section, symbols: &[Symbol]) -> [u32; FEATURES.len()] {
    let mut owners = vec![None; section.size as usize];
    for symbol in symbols {
        if usize::from(symbol.shndx) != section.index || symbol.size == 0 {
            continue;
        }
        // Only STT_FUNC uses the Thumb state bit in st_value.
        let address = if symbol.kind == 2 {
            symbol.value & !1
        } else {
            symbol.value
        };
        let Some(start) = address.checked_sub(section.addr) else {
            continue;
        };
        let end = u64::from(start) + u64::from(symbol.size);
        let Some(bytes) = owners.get_mut(start as usize..end as usize) else {
            continue;
        };
        let owner = feature(&symbol.name);
        for byte in bytes {
            *byte = match *byte {
                None => Some(owner),
                Some(previous) if previous == owner => Some(owner),
                Some(_) => Some(OTHER),
            };
        }
    }
    let mut sizes = [0; FEATURES.len()];
    for owner in owners {
        sizes[owner.unwrap_or(OTHER)] += 1;
    }
    sizes
}

impl Sizes {
    fn collect(raw: &[u8]) -> Result<Self, String> {
        let profile = nano::PLAYER_PROFILE;
        let (_, low_rx_free) = memory::qualify_with_headroom(raw, profile)?;
        let elf = Elf::parse(raw)?;
        let symbols = &elf
            .symtab
            .as_ref()
            .ok_or("player size report needs an unstripped ELF")?
            .symbols;
        let section = |name: &str| {
            elf.section_by_name(name)
                .filter(|s| s.kind != SHT_NOBITS && s.flags & SHF_ALLOC != 0)
                .ok_or_else(|| format!("missing file-backed player section {name}"))
        };
        let text = section(".text")?;
        let rodata = section(".rodata")?;
        let code = attribute(text, symbols);
        let constants = attribute(rodata, symbols);
        Ok(Self {
            elf_sha256: sha256::digest(raw),
            rx_sha256: sha256::digest(&nano::elf_rx(raw, profile)?),
            low_rx_free,
            code: text.size,
            constants: rodata.size,
            features: std::array::from_fn(|i| [code[i], constants[i]]),
            budgets: Budget::collect(&elf, low_rx_free)?,
        })
    }

    fn snapshot(&self) -> String {
        let mut out = format!(
            "{}\t{}\t{}\t{}\t{}\n",
            self.elf_sha256, self.rx_sha256, self.low_rx_free, self.code, self.constants
        );
        for (name, [code, constants]) in FEATURES.iter().zip(self.features) {
            out += &format!("{name}\t{code}\t{constants}\n");
        }
        out
    }

    fn budget_snapshot(&self) -> String {
        let mut out = self.snapshot();
        for row in &self.budgets {
            out.push_str(&row.snapshot());
        }
        out
    }

    fn parse_snapshot(input: &str) -> Option<Self> {
        let mut lines = input.lines();
        let [elf, rx, free, code, constants] = lines
            .next()?
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .ok()?;
        if [elf, rx]
            .iter()
            .any(|s: &&str| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return None;
        }
        let mut sizes = Self {
            elf_sha256: elf.into(),
            rx_sha256: rx.into(),
            low_rx_free: free.parse().ok()?,
            code: code.parse().ok()?,
            constants: constants.parse().ok()?,
            ..Self::default()
        };
        for (expected, feature) in FEATURES.iter().zip(&mut sizes.features) {
            let [name, code, constants]: [&str; 3] = lines
                .next()?
                .split('\t')
                .collect::<Vec<_>>()
                .try_into()
                .ok()?;
            if name != *expected {
                return None;
            }
            *feature = [code.parse().ok()?, constants.parse().ok()?];
        }
        let total = |i: usize| {
            sizes
                .features
                .iter()
                .map(|row| u64::from(row[i]))
                .sum::<u64>()
        };
        for line in lines {
            let row = Budget::parse(line)?;
            if sizes
                .budgets
                .iter()
                .any(|previous| previous.same_region(row))
            {
                return None;
            }
            sizes.budgets.push(row);
        }
        (total(0) == u64::from(sizes.code) && total(1) == u64::from(sizes.constants))
            .then_some(sizes)
    }
}

fn measure(current: u64, baseline: u64) -> Node {
    measure_optional(current, Some(baseline))
}

fn measure_optional(current: u64, baseline: Option<u64>) -> Node {
    Node::object([
        ("bytes", Node::UInt(current)),
        ("baseline_bytes", baseline.map_or(Node::Null, Node::UInt)),
        (
            "delta_bytes",
            baseline.map_or(Node::Null, |baseline| {
                Node::Int(current as i64 - baseline as i64)
            }),
        ),
    ])
}

fn feature_order(current: &Sizes, baseline: &Sizes) -> [usize; FEATURES.len()] {
    let mut order = std::array::from_fn(|i| i);
    order.sort_by_key(|&i| {
        let [code, constants] = current.features[i];
        let [base_code, base_constants] = baseline.features[i];
        Reverse(u64::from(code.abs_diff(base_code)) + u64::from(constants.abs_diff(base_constants)))
    });
    order
}

fn compare(current: &Sizes, baseline: &Sizes, version: &str, commit: &str) -> Node {
    Node::object([
        ("baseline_version", Node::Str(version.into())),
        ("baseline_commit", Node::Str(commit.into())),
        (
            "baseline_elf_sha256",
            Node::Str(baseline.elf_sha256.clone()),
        ),
        ("baseline_rx_sha256", Node::Str(baseline.rx_sha256.clone())),
        ("elf_sha256", Node::Str(current.elf_sha256.clone())),
        ("rx_sha256", Node::Str(current.rx_sha256.clone())),
        (
            "low_rx_free",
            measure(current.low_rx_free, baseline.low_rx_free),
        ),
        ("code", measure(current.code.into(), baseline.code.into())),
        (
            "constants",
            measure(current.constants.into(), baseline.constants.into()),
        ),
        (
            "memory_regions",
            Node::Array(
                current
                    .budgets
                    .iter()
                    .map(|row| row.render(&baseline.budgets))
                    .collect(),
            ),
        ),
        (
            "features",
            Node::Array(
                feature_order(current, baseline)
                    .into_iter()
                    .map(|i| {
                        let [code, constants] = current.features[i];
                        let [base_code, base_constants] = baseline.features[i];
                        Node::object([
                            ("feature", Node::Str(FEATURES[i].into())),
                            ("code", measure(code.into(), base_code.into())),
                            (
                                "constants",
                                measure(constants.into(), base_constants.into()),
                            ),
                        ])
                    })
                    .collect(),
            ),
        ),
    ])
}

fn run(args: &[String]) -> Result<(), String> {
    let [elf, options @ ..] = args else {
        return Err(format!("usage: {USAGE}"));
    };
    let (selection, options) = match options {
        [flag, version, rest @ ..] if flag == "--baseline" => (
            BASELINES
                .iter()
                .find(|&&(name, _, _)| name == version)
                .ok_or_else(|| format!("unknown player size baseline {version}"))?,
            rest,
        ),
        _ => (&BASELINES[0], options),
    };
    let current = Sizes::collect(&util::read_bounded(Path::new(elf), 32 << 20)?)?;
    let report_path = match options {
        [] => None,
        [snapshot] if snapshot == "--snapshot" => {
            print!("{}", current.snapshot());
            return Ok(());
        }
        [snapshot] if snapshot == "--budget-snapshot" => {
            print!("{}", current.budget_snapshot());
            return Ok(());
        }
        [report, path] if report == "--report" => Some(path),
        _ => return Err(format!("usage: {USAGE}")),
    };
    let &(version, commit, snapshot) = selection;
    let baseline = Sizes::parse_snapshot(snapshot).ok_or("invalid release size baseline")?;
    if let Some(path) = report_path {
        let report = json::pretty(&compare(&current, &baseline, version, commit), 0)?;
        std::fs::write(path, format!("{report}\n")).map_err(|error| format!("{path}: {error}"))?;
    }
    println!("Linked player size versus {version} (current and signed delta):");
    for (name, current, baseline) in [
        (".text", current.code.into(), baseline.code.into()),
        (
            ".rodata",
            current.constants.into(),
            baseline.constants.into(),
        ),
        ("Low RX free", current.low_rx_free, baseline.low_rx_free),
    ] {
        println!(
            "  {name}: {current} B ({:+} B)",
            current as i64 - baseline as i64
        );
    }
    println!("Executable memory regions (addresses are half-open):");
    for row in &current.budgets {
        row.print(&baseline.budgets);
    }
    if current.features == baseline.features {
        println!("No feature size changes.");
        return Ok(());
    }
    println!("Largest feature changes by absolute code and constant deltas:");
    for i in feature_order(&current, &baseline)
        .into_iter()
        .filter(|&i| current.features[i] != baseline.features[i])
        .take(5)
    {
        let [code, constants] = current.features[i].map(i64::from);
        let [base_code, base_constants] = baseline.features[i].map(i64::from);
        println!(
            "  {}: code {:+} B, constants {:+} B",
            FEATURES[i],
            code - base_code,
            constants - base_constants
        );
    }
    Ok(())
}

pub fn cli(args: &[String]) -> i32 {
    match run(args) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("player-size: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASELINE: &str = BASELINES[1].2;

    #[test]
    fn baseline_reconciles_with_release_sections() {
        let baseline = Sizes::parse_snapshot(BASELINE).unwrap();
        assert_eq!(baseline.snapshot(), BASELINE);
        assert_eq!(
            baseline.rx_sha256,
            "6aa9113af9924b1996ea85ada20f36b2d2a663b011e5716721c5433c2e14324a"
        );
        assert_eq!(
            (baseline.code, baseline.constants, baseline.low_rx_free),
            (163_286, 23_892, 4_292)
        );
        assert!(Sizes::parse_snapshot(&BASELINE.replace("163286", "163287")).is_none());
    }

    #[test]
    fn split_baseline_reconciles_physical_and_policy_budgets() {
        let (version, commit, snapshot) = BASELINES[0];
        let baseline = Sizes::parse_snapshot(snapshot).unwrap();
        assert_eq!(baseline.budget_snapshot(), snapshot);
        assert_eq!(baseline.snapshot().lines().count(), 1 + FEATURES.len());
        assert_eq!(
            (baseline.code, baseline.constants, baseline.low_rx_free),
            (205_964, 13_232, 5_040)
        );

        let check = |reference: &Sizes, expected: &[[u64; 5]; 5]| {
            let report = json::parse(
                &json::pretty(&compare(&baseline, reference, version, commit), 0).unwrap(),
            )
            .unwrap();
            let rows = report.get("memory_regions").unwrap().as_array().unwrap();
            assert_eq!(rows.len(), expected.len());
            for (row, values) in rows.iter().zip(expected) {
                for (key, bytes) in [
                    "used",
                    "populated",
                    "physical_capacity",
                    "physical_free",
                    "policy_free",
                ]
                .into_iter()
                .zip(values)
                {
                    let quantity = row.get(key).unwrap();
                    assert_eq!(quantity.get("bytes").unwrap().as_f64(), Some(*bytes as f64));
                    let delta = quantity.get("delta_bytes").unwrap();
                    if reference.budgets.is_empty() {
                        assert_eq!(delta, &json::Value::Null);
                    } else {
                        assert_eq!(delta.as_f64(), Some(0.0));
                    }
                }
            }
        };
        let bytes = [
            [220_240, 225_280, 225_280, 5_040, 944],
            [4_096, 4_096, 4_096, 0, 0],
            [38_960, 40_960, 40_960, 2_000, 2_000],
            [45_160, 57_344, 57_344, 12_184, 12_184],
            [45_160, 45_160, 94_208, 49_048, 12_184],
        ];
        check(&baseline, &bytes);
        check(&Sizes::parse_snapshot(BASELINE).unwrap(), &bytes);
        assert!(Sizes::parse_snapshot(&snapshot.replace("50880512", "50879567")).is_none());
        assert!(
            Sizes::parse_snapshot(&format!("{snapshot}{}", baseline.budgets[0].snapshot()))
                .is_none()
        );
    }

    #[test]
    #[ignore = "requires NANO_RX pointing to a linked split player ELF"]
    fn linked_budget_matches_payload_spans() {
        let path = crate::player::test_image();
        let raw = std::fs::read(&path).unwrap();
        let sizes = Sizes::collect(&raw).unwrap();
        let elf = Elf::parse(&raw).unwrap();
        let cal = std::fs::read(path.with_file_name("cal.elf")).unwrap();
        crate::split::Worker::parse(&cal)
            .unwrap()
            .verify(&raw)
            .unwrap();
        let cal = Elf::parse(&cal).unwrap();
        let load = cal
            .segments
            .iter()
            .find(|segment| segment.kind == crate::elf::PT_LOAD)
            .unwrap();
        let [resident, proof, extension, retained, runtime] = sizes.budgets.as_slice() else {
            panic!("expected the five split executable regions");
        };
        assert_eq!(
            resident.populated() + proof.populated(),
            nano::elf_rx(&raw, nano::PLAYER_PROFILE).unwrap().len() as u32
        );
        let module = elf.section_by_name(".cal_module").unwrap();
        assert_eq!(
            (retained.used(), runtime.used()),
            (module.size, load.filesz)
        );
        assert_eq!(
            extension.populated() + retained.populated(),
            crate::split::module(&raw).unwrap().unwrap().len() as u32
        );
        assert_eq!(
            sizes,
            Sizes::parse_snapshot(&sizes.budget_snapshot()).unwrap()
        );
    }

    #[test]
    fn symbol_attribution_counts_thumb_functions_aliases_and_gaps_once() {
        let section = Section {
            index: 1,
            name: ".text".into(),
            addr: 0x100,
            size: 16,
            kind: 1,
            flags: SHF_ALLOC,
            offset: 0,
            link: 0,
            info: 0,
            entsize: 0,
            header_offset: 0,
        };
        let symbol = |name: &str, value, size, kind| Symbol {
            name: name.into(),
            value,
            size,
            kind,
            index: 0,
            shndx: 1,
            entry_offset: 0,
        };
        let symbols = [
            symbol("opendac_board4flac", 0x101, 6, 2),
            symbol("cal_flac_alias", 0x101, 6, 2),
            symbol("pvmp3_overlap", 0x105, 4, 2),
            symbol("huffTable_at_odd_address", 0x109, 2, 1),
            symbol("pvmp3_past_section_end", 0x10f, 4, 1),
        ];
        let sizes = attribute(&section, &symbols);
        assert_eq!((sizes[0], sizes[1], sizes[OTHER]), (4, 4, 8));
        assert_eq!(sizes.iter().sum::<u32>(), section.size);
    }

    #[test]
    fn compares_byte_deltas_and_ranks_growth_and_savings() {
        let baseline = Sizes::parse_snapshot(BASELINE).unwrap();
        let mut current = Sizes::parse_snapshot(BASELINE).unwrap();
        current.features[0][0] -= 50;
        current.features[1][0] += 20;
        current.features[1][1] -= 40;
        assert_eq!(&feature_order(&current, &baseline)[..2], &[1, 0]);
        assert_eq!(
            json::pretty(&measure(15, 20), 0).unwrap(),
            "{\n  \"bytes\": 15,\n  \"baseline_bytes\": 20,\n  \"delta_bytes\": -5\n}"
        );
    }
}
