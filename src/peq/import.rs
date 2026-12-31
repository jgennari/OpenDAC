//! Exact, allocation-free import of the supported Equalizer APO text subset.

use super::{Band, GAIN, HZ, Kind, PREAMP, Profile, Q};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Import {
    Ready(Profile),
    /// Obtain an explicit preamp choice before constructing a profile.
    MissingPreamp([Band; 10]),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Diagnostic<'a> {
    pub file: &'a str,
    /// One-based source line, absent for errors in an unused slot.
    pub line: Option<usize>,
    /// One-based slot, when identifiable.
    pub slot: Option<usize>,
    pub reason: Reason,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Field {
    Slot,
    Frequency,
    Gain,
    Q,
    Preamp,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    Encoding,
    Syntax,
    UnknownCommand,
    DuplicatePreamp,
    UnsupportedKind,
    AmbiguousShelf,
    SlotOrder,
    TooManySlots,
    InvalidNumber(Field),
    Precision(Field),
    Range(Field),
    Nyquist,
}

/// Parse the entire file at the given output rate. The source bytes remain unchanged.
///
/// A successful import with no preamp returns [`Import::MissingPreamp`].
pub fn parse<'a>(file: &'a str, bytes: &[u8], rate: u32) -> Result<Import, Diagnostic<'a>> {
    let mut profile = Profile::FLAT;
    let mut preamp = None;
    let mut last_slot = 0;
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    for (index, bytes) in bytes.split(|&byte| byte == b'\n').enumerate() {
        let mut slot = None;
        parse_line(
            bytes,
            rate,
            &mut slot,
            &mut last_slot,
            &mut preamp,
            &mut profile,
        )
        .map_err(|reason| Diagnostic {
            file,
            line: Some(index + 1),
            slot,
            reason,
        })?;
    }

    // Disabled defaults must also satisfy the output Nyquist constraint.
    if let Some(index) = profile
        .bands
        .iter()
        .position(|band| !band.below_nyquist(rate))
    {
        return Err(Diagnostic {
            file,
            line: None,
            slot: Some(index + 1),
            reason: Reason::Nyquist,
        });
    }

    Ok(match preamp {
        Some(value) => {
            profile.preamp = value;
            Import::Ready(profile)
        }
        None => Import::MissingPreamp(profile.bands),
    })
}

fn parse_line(
    bytes: &[u8],
    rate: u32,
    slot: &mut Option<usize>,
    last_slot: &mut usize,
    preamp: &mut Option<i16>,
    profile: &mut Profile,
) -> Result<(), Reason> {
    core::str::from_utf8(bytes).map_err(|_| Reason::Encoding)?;
    let line = bytes.split(|&byte| byte == b'#').next().unwrap_or_default();
    if line.trim_ascii().is_empty() {
        return Ok(());
    }
    let colon = line
        .iter()
        .position(|&byte| byte == b':')
        .ok_or(Reason::Syntax)?;
    let (command, args) = line.split_at(colon);
    let mut command = Tokens(command);
    let mut args = Tokens(&args[1..]);

    match command.next() {
        Some(b"Preamp") => {
            if preamp.is_some() {
                return Err(Reason::DuplicatePreamp);
            }
            command.end()?;
            let value = number(&mut args, Field::Preamp)?;
            args.expect(b"dB")?;
            args.end()?;
            *preamp = Some(value as i16);
        }
        Some(b"Filter") => {
            let number = match command.next() {
                Some(token) => slot_number(token)?,
                None => *last_slot + 1,
            };
            *slot = Some(number);
            command.end()?;
            if number > profile.bands.len() {
                return Err(Reason::TooManySlots);
            }
            if number == 0 {
                return Err(Reason::Range(Field::Slot));
            }
            if number <= *last_slot {
                return Err(Reason::SlotOrder);
            }
            profile.bands[number - 1] = parse_band(&mut args, rate)?;
            *last_slot = number;
        }
        _ => return Err(Reason::UnknownCommand),
    }
    Ok(())
}

struct Tokens<'a>(&'a [u8]);

impl<'a> Tokens<'a> {
    fn next(&mut self) -> Option<&'a [u8]> {
        let start = self.0.trim_ascii_start();
        if start.is_empty() {
            return None;
        }
        let end = start
            .iter()
            .position(u8::is_ascii_whitespace)
            .unwrap_or(start.len());
        let (token, rest) = start.split_at(end);
        self.0 = rest;
        Some(token)
    }

    fn expect(&mut self, expected: &[u8]) -> Result<(), Reason> {
        if self
            .next()
            .is_some_and(|token| token.eq_ignore_ascii_case(expected))
        {
            Ok(())
        } else {
            Err(Reason::Syntax)
        }
    }

    fn end(&self) -> Result<(), Reason> {
        if self.0.trim_ascii_start().is_empty() {
            Ok(())
        } else {
            Err(Reason::Syntax)
        }
    }
}

fn parse_band(args: &mut Tokens<'_>, rate: u32) -> Result<Band, Reason> {
    let enabled = match args.next() {
        Some(b"ON") => true,
        Some(b"OFF") => false,
        _ => return Err(Reason::Syntax),
    };
    let kind = match args.next() {
        Some(b"PK" | b"PEQ") => Kind::Peak,
        Some(b"LSC") => Kind::LowShelf,
        Some(b"HSC") => Kind::HighShelf,
        Some(b"LS" | b"HS" | b"LSQ" | b"HSQ") => return Err(Reason::AmbiguousShelf),
        _ => return Err(Reason::UnsupportedKind),
    };
    let convention = if kind == Kind::Peak {
        Reason::Syntax
    } else {
        Reason::AmbiguousShelf
    };
    args.expect(b"Fc").map_err(|_| convention)?;
    let hz = number(args, Field::Frequency)? as u16;
    if u32::from(hz) * 2 >= rate {
        return Err(Reason::Nyquist);
    }
    args.expect(b"Hz")?;
    args.expect(b"Gain")?;
    let gain = number(args, Field::Gain)? as i16;
    args.expect(b"dB")?;
    args.expect(b"Q").map_err(|_| convention)?;
    if args.0.trim_ascii_start().is_empty() {
        return Err(convention);
    }
    let q = number(args, Field::Q)? as u16;
    args.end()?;
    Ok(Band {
        enabled,
        kind,
        hz,
        gain,
        q,
    })
}

fn slot_number(token: &[u8]) -> Result<usize, Reason> {
    let mut value = 0usize;
    for &byte in token {
        if !byte.is_ascii_digit() {
            return Err(Reason::InvalidNumber(Field::Slot));
        }
        value = value
            .saturating_mul(10)
            .saturating_add(usize::from(byte - b'0'));
    }
    Ok(value)
}

fn number(tokens: &mut Tokens<'_>, field: Field) -> Result<i32, Reason> {
    let (places, range) = match field {
        Field::Frequency => (0, HZ),
        Field::Gain => (1, GAIN),
        Field::Q => (2, Q),
        Field::Preamp => (1, PREAMP),
        Field::Slot => unreachable!(),
    };
    let token = tokens.next().ok_or(Reason::Syntax)?;
    let value = decimal(token, places, field)?;
    if !range.contains(&value) {
        return Err(Reason::Range(field));
    }
    Ok(value)
}

fn decimal(token: &[u8], places: usize, field: Field) -> Result<i32, Reason> {
    let invalid = Reason::InvalidNumber(field);
    let digits = match token {
        [b'-' | b'+', rest @ ..] => rest,
        _ => token,
    };
    let [b'0'..=b'9', ..] = digits else {
        return Err(invalid);
    };
    if digits.last() == Some(&b'.') {
        return Err(invalid);
    }

    let mut value = 0i32;
    let mut fraction = false;
    let mut places_left = places;
    let mut excess = false;
    for &byte in digits {
        match byte {
            b'.' if !fraction => fraction = true,
            b'0'..=b'9' => {
                let digit = i32::from(byte - b'0');
                if fraction && places_left == 0 {
                    excess |= digit != 0;
                } else {
                    // All supported magnitudes are at most 20,000 stored units.
                    value = (value * 10 + digit).min(20_001);
                    if fraction {
                        places_left -= 1;
                    }
                }
            }
            _ => return Err(invalid),
        }
    }
    if excess {
        return Err(Reason::Precision(field));
    }
    for _ in 0..places_left {
        value *= 10;
    }
    Ok(if token[0] == b'-' { -value } else { value })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "/EQ/Headphones.txt";

    #[test]
    fn exact_params_with_disabled_slot_and_explicit_center_shelves() {
        let bytes = b"\xef\xbb\xbf# Headphones\r\n\
            Preamp: -5.900 db\r\n\
            Filter 01: ON LSC Fc 105.0 Hz Gain +4.70 dB Q 0.700\r\n\
            Filter 3: OFF PEQ Fc 1250 Hz Gain -3.5 dB Q 1.40\r\n\
            Filter: ON HSC Fc 6500 Hz Gain -4 dB Q 2 # annotation";
        let Import::Ready(profile) = parse(FILE, bytes, 48_000).unwrap() else {
            panic!("expected explicit preamp");
        };
        assert_eq!(profile.preamp, -59);
        assert_eq!(
            profile.bands[..5],
            [
                Band {
                    enabled: true,
                    kind: Kind::LowShelf,
                    hz: 105,
                    gain: 47,
                    q: 70
                },
                Band::NEUTRAL,
                Band {
                    enabled: false,
                    kind: Kind::Peak,
                    hz: 1250,
                    gain: -35,
                    q: 140
                },
                Band {
                    enabled: true,
                    kind: Kind::HighShelf,
                    hz: 6500,
                    gain: -40,
                    q: 200
                },
                Band::NEUTRAL,
            ]
        );
        assert!(profile.valid(48_000));
    }

    #[test]
    fn missing_preamp_requires_caller_choice_and_zero_is_explicit() {
        let bands = match parse(FILE, b"Filter: ON PK Fc 65 Hz Gain 5 dB Q 0.77", 48_000) {
            Ok(Import::MissingPreamp(bands)) => bands,
            other => panic!("expected missing preamp, got {other:?}"),
        };
        assert_eq!(bands[0].hz, 65);
        assert_eq!(
            parse(FILE, b"Preamp: 0 dB", 48_000),
            Ok(Import::Ready(Profile::FLAT))
        );
    }

    #[test]
    fn rejects_a_late_error_with_file_line_and_slot() {
        let bytes = b"# example\nPreamp: -3 dB\nFilter 1: ON PK Fc 65 Hz Gain 4 dB Q 1\n\n\
            Filter 2: OFF PK Fc 330 Hz Gain -3.25 dB Q 1";
        assert_eq!(
            parse(FILE, bytes, 48_000),
            Err(Diagnostic {
                file: FILE,
                line: Some(5),
                slot: Some(2),
                reason: Reason::Precision(Field::Gain),
            })
        );
        assert_eq!(
            parse(FILE, b"Include: config.txt\n\xff", 48_000)
                .unwrap_err()
                .reason,
            Reason::UnknownCommand
        );
        assert_eq!(
            parse(FILE, b"# comment\n\xff", 48_000).unwrap_err().line,
            Some(2)
        );
    }

    #[test]
    fn rejects_ambiguous_unsupported_and_inexact_text() {
        for (line, expected) in [
            (
                "Filter: ON LS Fc 100 Hz Gain 3 dB Q 0.7",
                Reason::AmbiguousShelf,
            ),
            ("Filter: ON HSC Fc 100 Hz Gain 3 dB", Reason::AmbiguousShelf),
            (
                "Filter: ON LSC 6 dB Fc 100 Hz Gain 3 dB",
                Reason::AmbiguousShelf,
            ),
            ("Filter: ON HP Fc 100 Hz", Reason::UnsupportedKind),
            (
                "Filter: OFF PK Fc 100.1 Hz Gain 3 dB Q 1",
                Reason::Precision(Field::Frequency),
            ),
            (
                "Filter: ON PK Fc 100 Hz Gain 3 dB Q 0.001",
                Reason::Precision(Field::Q),
            ),
            (
                "Filter: ON PK Fc 100 Hz Gain 3 dB Q 0.09",
                Reason::Range(Field::Q),
            ),
            (
                "Filter: ON PK Fc 100 Hz Gain 3 dB Q 1e0",
                Reason::InvalidNumber(Field::Q),
            ),
            ("Filter: ON PK Fc 20000 Hz Gain 3 dB Q 1", Reason::Nyquist),
            (
                "Filter: ON PK Fc 20001 Hz Gain 3 dB Q 1",
                Reason::Range(Field::Frequency),
            ),
            (
                "Filter: ON PK Fc 100 Hz Gain 12.1 dB Q 1",
                Reason::Range(Field::Gain),
            ),
            ("Preamp: -24.1 dB", Reason::Range(Field::Preamp)),
            ("Preamp: 12.01 dB", Reason::Precision(Field::Preamp)),
            ("Preamp: NaN dB", Reason::InvalidNumber(Field::Preamp)),
            (
                "Preamp: 1234567890123456789 dB",
                Reason::Range(Field::Preamp),
            ),
            ("Preamp: 1 dB more", Reason::Syntax),
            ("Preamp: -1 dB\nPreamp: -1 dB", Reason::DuplicatePreamp),
            ("Channel: L", Reason::UnknownCommand),
        ] {
            assert_eq!(
                parse(FILE, line.as_bytes(), 40_000).unwrap_err().reason,
                expected,
                "{line}"
            );
        }
    }

    #[test]
    fn exact_decimal_boundaries() {
        for (token, places, expected) in [
            (&b"-24.000"[..], 1, Ok(-240)),
            (b"+12.000", 1, Ok(120)),
            (b"00020.000", 0, Ok(20)),
            (b"0.10", 2, Ok(10)),
            (b"1.1", 2, Ok(110)),
            (b"1.101", 2, Err(Reason::Precision(Field::Q))),
            (b".1", 2, Err(Reason::InvalidNumber(Field::Q))),
            (b"1.", 2, Err(Reason::InvalidNumber(Field::Q))),
            (b"1..0", 2, Err(Reason::InvalidNumber(Field::Q))),
        ] {
            assert_eq!(decimal(token, places, Field::Q), expected);
        }
    }

    #[test]
    fn counts_disabled_slots_toward_the_ten_slot_limit() {
        let line = "Filter: OFF PK Fc 100 Hz Gain 0 dB Q 1\n";
        let input = line.repeat(10);
        assert!(parse(FILE, input.as_bytes(), 48_000).is_ok());
        let input = line.repeat(11);
        let error = parse(FILE, input.as_bytes(), 48_000).unwrap_err();
        assert_eq!(
            (error.line, error.slot, error.reason),
            (Some(11), Some(11), Reason::TooManySlots)
        );

        let input =
            b"Filter 2: OFF PK Fc 100 Hz Gain 0 dB Q 1\nFilter 2: ON PK Fc 1000 Hz Gain 2 dB Q 1";
        assert_eq!(
            parse(FILE, input, 48_000).unwrap_err().reason,
            Reason::SlotOrder
        );
    }

    #[test]
    fn validates_unused_slots_at_low_rates() {
        let error = parse(FILE, b"Filter: ON PK Fc 20 Hz Gain 0 dB Q 1", 2000).unwrap_err();
        assert_eq!(
            (error.line, error.slot, error.reason),
            (None, Some(2), Reason::Nyquist)
        );
    }
}
