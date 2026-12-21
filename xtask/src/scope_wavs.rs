//! Generate deterministic 48 kHz stereo qualification tones on the development Mac.

use std::f64::consts::TAU;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub const RATE: u32 = 48_000;

pub fn chunk(tag: &[u8], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(tag.len() + 4 + data.len() + 1);
    out.extend_from_slice(tag);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if !data.len().is_multiple_of(2) {
        out.push(0);
    }
    out
}

fn utf8z(text: &str) -> Vec<u8> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    bytes
}

pub fn track(
    folder: &Path,
    number: u32,
    seconds: u32,
    frequencies: (u32, u32),
) -> io::Result<PathBuf> {
    let name = format!("ECHO0{number}");
    let mut info = b"INFO".to_vec();
    for (tag, value) in [
        (b"INAM".as_slice(), utf8z(&name)),
        (b"IART".as_slice(), utf8z("EchoLab")),
        (b"IPRD".as_slice(), utf8z("Scope")),
        (b"ITRK".as_slice(), utf8z(&number.to_string())),
    ] {
        info.extend_from_slice(&chunk(tag, &value));
    }
    let mut fmt = Vec::with_capacity(16);
    fmt.extend_from_slice(&1u16.to_le_bytes());
    fmt.extend_from_slice(&2u16.to_le_bytes());
    fmt.extend_from_slice(&RATE.to_le_bytes());
    fmt.extend_from_slice(&(RATE * 4).to_le_bytes());
    fmt.extend_from_slice(&4u16.to_le_bytes());
    fmt.extend_from_slice(&16u16.to_le_bytes());

    let mut pcm = Vec::with_capacity(RATE as usize * 4);
    for index in 0..RATE {
        for frequency in [frequencies.0, frequencies.1] {
            let phase = TAU * frequency as f64 * index as f64 / RATE as f64;
            let sample = (8192.0 * phase.sin()).round_ties_even() as i16;
            pcm.extend_from_slice(&sample.to_le_bytes());
        }
    }

    let mut header = b"WAVE".to_vec();
    header.extend_from_slice(&chunk(b"fmt ", &fmt));
    header.extend_from_slice(&chunk(b"LIST", &info));
    let data_bytes = pcm.len() as u32 * seconds;
    let path = folder.join(format!("{name}.WAV"));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    file.write_all(b"RIFF")?;
    file.write_all(&(header.len() as u32 + 8 + data_bytes).to_le_bytes())?;
    file.write_all(&header)?;
    file.write_all(b"data")?;
    file.write_all(&data_bytes.to_le_bytes())?;
    for _ in 0..seconds {
        file.write_all(&pcm)?;
    }
    Ok(path)
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

pub fn cli(args: &[String]) -> i32 {
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        println!("usage: scope-wavs");
        return 0;
    }
    if !args.is_empty() {
        eprintln!("scope-wavs: unexpected argument");
        return 2;
    }
    let Some(home) = home_dir() else {
        eprintln!("scope-wavs: cannot determine home directory");
        return 1;
    };
    let folder = home.join("Downloads").join("EchoLab-Scope");
    match fs::create_dir(&folder) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && folder.is_dir() => {}
        Err(error) => {
            eprintln!("scope-wavs: {}: {error}", folder.display());
            return 1;
        }
    }
    for (number, seconds, frequencies) in [(1u32, 60u32, (1000u32, 500u32)), (2, 15, (500, 1000))] {
        match track(&folder, number, seconds, frequencies) {
            Ok(path) => println!(
                "{} ({}, {}) {}",
                path.display(),
                frequencies.0,
                frequencies.1,
                seconds
            ),
            Err(error) => {
                eprintln!("scope-wavs: {error}");
                return 1;
            }
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::unique_temp_dir;

    #[test]
    fn writes_expected_riff_layout_and_pcm() {
        let root = unique_temp_dir(&std::env::temp_dir(), "scope-wavs-").unwrap();
        let path = track(&root, 1, 2, (1000, 500)).unwrap();
        assert_eq!(path.file_name().unwrap(), "ECHO01.WAV");
        let bytes = fs::read(&path).unwrap();
        assert_eq!(&bytes[..4], b"RIFF");
        let riff_size = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        assert_eq!(riff_size + 8, bytes.len());
        assert_eq!(&bytes[8..12], b"WAVE");
        let data_offset = bytes
            .windows(4)
            .position(|window| window == b"data")
            .unwrap();
        let data_size =
            u32::from_le_bytes(bytes[data_offset + 4..data_offset + 8].try_into().unwrap())
                as usize;
        assert_eq!(data_size, RATE as usize * 4 * 2);
        assert_eq!(data_offset + 8 + data_size, bytes.len());
        let first_left = i16::from_le_bytes([bytes[data_offset + 8], bytes[data_offset + 9]]);
        let first_right = i16::from_le_bytes([bytes[data_offset + 10], bytes[data_offset + 11]]);
        assert_eq!((first_left, first_right), (0, 0));
        let sample1 = data_offset + 8 + 4;
        let left1 = i16::from_le_bytes([bytes[sample1], bytes[sample1 + 1]]);
        let right1 = i16::from_le_bytes([bytes[sample1 + 2], bytes[sample1 + 3]]);
        assert_eq!(
            left1,
            (8192.0 * (TAU * 1000.0 / RATE as f64).sin()).round_ties_even() as i16
        );
        assert_eq!(
            right1,
            (8192.0 * (TAU * 500.0 / RATE as f64).sin()).round_ties_even() as i16
        );
        let one_second = RATE as usize * 4;
        let second_start = data_offset + 8 + one_second;
        let second = &bytes[second_start..second_start + 16];
        assert_eq!(second, &bytes[data_offset + 8..data_offset + 8 + 16]);
        assert!(track(&root, 1, 2, (1000, 500)).is_err());
        fs::remove_dir_all(&root).unwrap();
    }
}
