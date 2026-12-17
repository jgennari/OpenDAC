//! Desktop catalog and matrix parser for bounded scope runs.

use echolab::bench::{Case, MAX_CASES, MAX_MS, Plan, Route, Wave};

use std::fmt::Write;

const MAX_SPEC_BYTES: usize = 8192;
const MAX_PLANS: usize = 256;
const DEFAULT_CASE: Case = Case {
    ms: 250,
    ..Case::REFERENCE
};

const WAVES: [(&str, Wave); 10] = [
    ("silence", Wave::Silence),
    ("sine", Wave::Sine),
    ("square", Wave::Square),
    ("triangle", Wave::Triangle),
    ("saw", Wave::Saw),
    ("white", Wave::White),
    ("pink", Wave::Pink),
    ("brown", Wave::Brown),
    ("linear", Wave::Linear),
    ("log", Wave::Log),
];
const ROUTES: [(&str, Route); 4] = [
    ("stereo", Route::Stereo),
    ("left", Route::Left),
    ("right", Route::Right),
    ("anti", Route::Anti),
];

/// Read a single bounded, UTF-8 suite without interpreting file contents as paths.
pub fn load_file(path: &std::path::Path) -> Result<Vec<Plan>, String> {
    use std::io::Read;
    if !path.is_file() {
        return Err(format!("Expected a regular file at {}", path.display()));
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .and_then(|file| {
            file.take(MAX_SPEC_BYTES as u64 + 1)
                .read_to_string(&mut text)
        })
        .map_err(|error| format!("{} {error}", path.display()))?;
    parse(&text)
}

/// Built-in scope runs in display order.
pub fn presets() -> Vec<(&'static str, Plan)> {
    fn plan(cases: &[Case], gap: u16) -> Plan {
        Plan::new(cases, gap).expect("preset must fit the shared bench limits")
    }

    vec![
        ("reference", plan(&[Case::REFERENCE], 0)),
        (
            "channels",
            plan(
                &[Route::Stereo, Route::Left, Route::Right, Route::Anti].map(|route| Case {
                    route,
                    ms: 375,
                    ..DEFAULT_CASE
                }),
                100,
            ),
        ),
        (
            "levels",
            plan(
                &[18, 24, 30, 36, 48, 60].map(|attenuation| Case {
                    attenuation,
                    ..DEFAULT_CASE
                }),
                50,
            ),
        ),
        (
            "frequencies",
            plan(
                &[20, 100, 1000, 5000, 10000, 20000].map(|hz| Case { hz, ..DEFAULT_CASE }),
                50,
            ),
        ),
        (
            "noise",
            plan(
                &[Wave::White, Wave::Pink, Wave::Brown].map(|wave| Case {
                    wave,
                    ms: 500,
                    ..DEFAULT_CASE
                }),
                100,
            ),
        ),
        (
            "waves",
            plan(
                &[Wave::Sine, Wave::Square, Wave::Triangle, Wave::Saw].map(|wave| Case {
                    wave,
                    ms: 375,
                    ..DEFAULT_CASE
                }),
                100,
            ),
        ),
        (
            "sweeps",
            plan(
                &[Wave::Linear, Wave::Log].map(|wave| Case {
                    wave,
                    ms: 900,
                    ..DEFAULT_CASE
                }),
                100,
            ),
        ),
        (
            "silence",
            plan(
                &[Case {
                    wave: Wave::Silence,
                    ..Case::REFERENCE
                }],
                0,
            ),
        ),
    ]
}

fn named<T: Copy>(options: &[(&str, T)], value: &str) -> Option<T> {
    options
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(value))
        .map(|(_, option)| *option)
}

fn bounded(field: &str, value: &str, min: u16, max: u16) -> Result<u16, String> {
    value
        .parse::<u16>()
        .ok()
        .filter(|number| (min..=max).contains(number))
        .ok_or_else(|| format!("{field} must be an integer from {min} to {max}, got {value:?}"))
}

fn matrix_size(first: usize, second: usize, remaining: usize) -> Result<usize, String> {
    first
        .checked_mul(second)
        .filter(|&size| size <= remaining)
        .ok_or_else(|| format!("matrix expands to more than {MAX_PLANS} runs"))
}

#[derive(Clone, Copy)]
enum Field {
    Wave,
    Route,
    Hz,
    Attenuation,
    Ms,
}

impl Field {
    const ALL: [(&str, Self); 5] = [
        ("wave", Self::Wave),
        ("route", Self::Route),
        ("hz", Self::Hz),
        ("attenuation", Self::Attenuation),
        ("ms", Self::Ms),
    ];

    fn apply(self, case: &mut Case, value: &str) -> Result<(), String> {
        match self {
            Self::Wave => {
                case.wave =
                    named(&WAVES, value).ok_or_else(|| format!("unknown wave {value:?}"))?;
            }
            Self::Route => {
                case.route =
                    named(&ROUTES, value).ok_or_else(|| format!("unknown route {value:?}"))?;
            }
            Self::Hz => case.hz = bounded("hz", value, 20, 20000)?,
            Self::Attenuation => case.attenuation = bounded("attenuation", value, 18, 60)? as u8,
            Self::Ms => case.ms = bounded("ms", value, 25, MAX_MS)?,
        }
        Ok(())
    }
}

fn case_options(spec: &str, remaining: usize) -> Result<Vec<Case>, String> {
    let mut axes = [None; Field::ALL.len()];
    for option in spec.split_whitespace() {
        let (key, value) = option
            .split_once('=')
            .ok_or_else(|| format!("expected field=value, got {option:?}"))?;
        let index = Field::ALL
            .iter()
            .position(|(name, _)| name.eq_ignore_ascii_case(key))
            .ok_or_else(|| format!("unknown field {key:?}"))?;
        if axes[index].replace(value).is_some() {
            return Err(format!("duplicate field {key:?}"));
        }
    }
    if axes.iter().all(Option::is_none) {
        return Err("empty case".to_owned());
    }

    let mut cases = vec![DEFAULT_CASE];
    for ((_, field), axis) in Field::ALL.into_iter().zip(axes) {
        let Some(axis) = axis else { continue };
        let values = axis.split(',');
        let size = matrix_size(cases.len(), values.clone().count(), remaining)?;
        let mut expanded = Vec::with_capacity(size);
        for original in cases {
            for value in values.clone() {
                let mut case = original;
                field.apply(&mut case, value)?;
                expanded.push(case);
            }
        }
        cases = expanded;
    }
    Ok(cases)
}

fn custom_run(spec: &str, remaining: usize) -> Result<Vec<Plan>, String> {
    let (gap, cases_spec) = match spec.split_once(':') {
        Some((prefix, cases_spec)) => {
            let (key, value) = prefix
                .trim()
                .split_once('=')
                .filter(|(key, _)| key.eq_ignore_ascii_case("gap"))
                .ok_or("expected gap=milliseconds before ':'")?;
            (bounded(key, value, 0, 500)?, cases_spec)
        }
        None => (0, spec),
    };

    let specs = cases_spec.split('+');
    let count = specs.clone().count();
    if count > MAX_CASES {
        return Err(format!("a run can contain at most {MAX_CASES} cases"));
    }

    let mut playlists = vec![[DEFAULT_CASE; MAX_CASES]];
    for (index, case_spec) in specs.enumerate() {
        let cases = case_options(case_spec, remaining / playlists.len())
            .map_err(|error| format!("case {}: {error}", index + 1))?;
        let mut expanded = Vec::with_capacity(playlists.len() * cases.len());
        for playlist in playlists {
            for &case in &cases {
                let mut playlist = playlist;
                playlist[index] = case;
                expanded.push(playlist);
            }
        }
        playlists = expanded;
    }

    playlists
        .iter()
        .map(|playlist| {
            Plan::new(&playlist[..count], gap)
                .ok_or_else(|| format!("run exceeds {MAX_MS} ms including gaps"))
        })
        .collect()
}

/// Parse named presets and custom runs. Semicolons separate runs, plus signs
/// join cases within a run, and comma-separated field values expand a matrix.
///
/// For example, `gap=100: route=left,right hz=100,1000 + wave=silence`
/// yields four runs, each with its own tone followed by silence.
pub fn parse(spec: &str) -> Result<Vec<Plan>, String> {
    if spec.len() > MAX_SPEC_BYTES {
        return Err(format!("spec exceeds {MAX_SPEC_BYTES} bytes"));
    }
    let catalog = presets();
    let mut result = Vec::new();
    for (index, run) in spec.split(';').map(str::trim).enumerate() {
        let run_number = index + 1;
        let remaining = MAX_PLANS - result.len();
        if remaining == 0 {
            return Err(format!(
                "run {run_number}: matrix expands to more than {MAX_PLANS} runs"
            ));
        }
        if run.is_empty() {
            return Err(format!("run {run_number}: empty run"));
        }
        if let Some(plan) = named(&catalog, run) {
            result.push(plan);
            continue;
        }
        if !run.contains(['=', '+', ':']) {
            return Err(format!("run {run_number}: unknown preset {run:?}"));
        }
        result.extend(
            custom_run(run, remaining).map_err(|error| format!("run {run_number}: {error}"))?,
        );
    }
    Ok(result)
}

/// Format one run as a canonical, parseable custom spec.
pub fn describe(plan: &Plan) -> String {
    let mut description = String::new();
    if plan.gap_ms() != 0 {
        write!(description, "gap={}: ", plan.gap_ms()).unwrap();
    }
    for (index, case) in plan.cases().iter().enumerate() {
        if index != 0 {
            description.push_str(" + ");
        }
        write!(
            description,
            "wave={} route={} hz={} attenuation={} ms={}",
            WAVES[case.wave as usize].0,
            ROUTES[case.route as usize].0,
            case.hz,
            case.attenuation,
            case.ms,
        )
        .unwrap();
    }
    description
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_presets_are_distinct_and_round_trip() {
        let catalog = presets();
        assert_eq!(
            catalog[0],
            ("reference", Plan::new(&[Case::REFERENCE], 0).unwrap())
        );
        for (index, &(name, plan)) in catalog.iter().enumerate() {
            assert!(!catalog[..index].iter().any(|&(prior, _)| prior == name));
            assert_eq!(parse(name).unwrap(), vec![plan]);
            assert_eq!(parse(&name.to_ascii_uppercase()).unwrap(), vec![plan]);
            assert_eq!(parse(&describe(&plan)).unwrap(), vec![plan]);
        }
        assert_eq!(
            parse(" reference ; silence ; reference ").unwrap(),
            vec![catalog[0].1, catalog.last().unwrap().1, catalog[0].1]
        );
    }

    #[test]
    fn custom_playlist_preserves_case_order_and_gap() {
        let plans = parse(
            "gap=100: wave=triangle route=left hz=80 attenuation=24 ms=500 + route=right ms=1400",
        )
        .unwrap();
        assert_eq!(plans.len(), 1);
        let plan = plans[0];
        assert_eq!(plan.gap_ms(), 100);
        assert_eq!(plan.frames(), 2000 * (echolab::SAMPLE_RATE / 1000));
        assert_eq!(
            plan.cases(),
            &[
                Case {
                    wave: Wave::Triangle,
                    route: Route::Left,
                    hz: 80,
                    attenuation: 24,
                    ms: 500,
                },
                Case {
                    route: Route::Right,
                    ms: 1400,
                    ..DEFAULT_CASE
                }
            ]
        );
        assert_eq!(
            describe(&plan),
            "gap=100: wave=triangle route=left hz=80 attenuation=24 ms=500 + wave=sine route=right hz=1000 attenuation=18 ms=1400"
        );
    }

    #[test]
    fn matrix_expands_all_cases_and_axes_in_order() {
        let plans =
            parse("MS=200,100 hz=500,100 wave=sine,log + route=left,anti attenuation=60").unwrap();
        let mut expected = Vec::new();
        for wave in [Wave::Sine, Wave::Log] {
            for hz in [500, 100] {
                for ms in [200, 100] {
                    for route in [Route::Left, Route::Anti] {
                        let tone = Case {
                            wave,
                            hz,
                            ms,
                            ..DEFAULT_CASE
                        };
                        let next = Case {
                            route,
                            attenuation: 60,
                            ..DEFAULT_CASE
                        };
                        expected.push(Plan::new(&[tone, next], 0).unwrap());
                    }
                }
            }
        }
        assert_eq!(plans, expected);
    }

    #[test]
    fn accepts_field_and_plan_boundaries() {
        let plans =
            parse("gap=500: hz=20 attenuation=18 ms=25 + hz=20000 attenuation=60 ms=1475; ms=2000")
                .unwrap();
        assert_eq!(plans.len(), 2);
        assert_eq!(plans[0].gap_ms(), 500);
        assert_eq!(plans[0].frames(), plans[1].frames());

        let six = ["ms=250"; MAX_CASES].join("+");
        assert!(parse(&format!("gap=100: {six}")).is_ok());
        assert!(parse(&format!("gap=101: {six}")).is_err());
        assert!(parse(&format!("{six}+ms=25")).is_err());
    }

    #[test]
    fn rejects_malformed_and_out_of_bounds_specs_atomically() {
        for spec in [
            "",
            "reference;",
            "reference;;noise",
            "unknown-preset",
            "reference+wave=sine",
            "wave=white + ",
            "hz=,1000",
            "wave=triangle,",
            "wave=anything",
            "route=both",
            "gain=20",
            "ms=100 MS=200",
            "hz=19",
            "hz=20001",
            "hz=1000000000",
            "attenuation=17",
            "attenuation=61",
            "attenuation=-24",
            "ms=24",
            "ms=2001",
            "gap=501: ms=25",
            "gap=0: ",
            "reference; gap=500: ms=25,500 + ms=1100",
        ] {
            assert!(parse(spec).is_err(), "{spec}");
        }
    }

    #[test]
    fn bounds_expansion_across_axes_cases_and_runs() {
        let sixteen = vec!["25"; 16].join(",");
        let spec = format!("ms={sixteen}+ms={sixteen}");
        assert_eq!(parse(&spec).unwrap().len(), MAX_PLANS);
        for oversized in [
            format!("{spec};reference"),
            format!("{spec}+ms=25,26"),
            format!("ms={sixteen} hz={sixteen} attenuation=18,19"),
        ] {
            assert!(parse(&oversized).unwrap_err().contains("256"));
        }
        assert!(parse(&" ".repeat(MAX_SPEC_BYTES + 1)).is_err());
    }
}
