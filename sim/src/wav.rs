use echolab::{SAMPLE_RATE, Tone};
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

const SAMPLES: u32 = 2 * SAMPLE_RATE;

fn render(out: &mut impl Write, hz: u32) -> io::Result<()> {
    let mut tone = Tone::new(hz).ok_or(io::ErrorKind::InvalidInput)?;
    out.write_all(b"RIFF")?;
    out.write_all(&(36 + SAMPLES * 2).to_le_bytes())?;
    out.write_all(b"WAVEfmt ")?;
    out.write_all(&16u32.to_le_bytes())?;
    out.write_all(&1u16.to_le_bytes())?; // PCM
    out.write_all(&1u16.to_le_bytes())?; // mono
    out.write_all(&SAMPLE_RATE.to_le_bytes())?;
    out.write_all(&(SAMPLE_RATE * 2).to_le_bytes())?;
    out.write_all(&2u16.to_le_bytes())?;
    out.write_all(&16u16.to_le_bytes())?;
    out.write_all(b"data")?;
    out.write_all(&(SAMPLES * 2).to_le_bytes())?;
    let mut block = [0; 480];
    for _ in 0..SAMPLES / block.len() as u32 {
        tone.render(&mut block);
        for sample in block {
            out.write_all(&sample.to_le_bytes())?;
        }
    }
    out.flush()
}

fn in_bundle(exe: &Path) -> bool {
    let Some(dir) = exe.parent() else {
        return false;
    };
    dir.ends_with("Contents/MacOS")
        && dir.ancestors().nth(2).and_then(Path::extension) == Some("app".as_ref())
}

fn export_directory() -> io::Result<PathBuf> {
    if !in_bundle(&std::env::current_exe()?) {
        return std::env::current_dir();
    }
    let home =
        std::env::home_dir().ok_or_else(|| io::Error::other("Cannot locate home directory"))?;
    let dir = home.join("Music/EchoLab");
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Use exclusive creation so repeated presses never overwrite an earlier take.
pub fn export(hz: u32) -> io::Result<PathBuf> {
    let dir = export_directory()?;
    for take in 1..=9999 {
        let path = dir.join(format!("echolab-{hz}Hz-{take:02}.wav"));
        match File::create_new(&path) {
            Ok(file) => {
                if let Err(e) = render(&mut BufWriter::new(file), hz) {
                    let _ = std::fs::remove_file(path);
                    return Err(e);
                }
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recognizes_only_bundle_executables() {
        assert!(in_bundle(Path::new(
            "/Applications/Echo Lab.app/Contents/MacOS/echolab-sim"
        )));
        assert!(!in_bundle(Path::new("/tmp/Contents/MacOS/echolab-sim")));
        assert!(!in_bundle(Path::new(
            "/tmp/Test.app/target/debug/echolab-sim"
        )));
    }

    #[test]
    fn pcm_matches_oscillator_across_blocks() {
        let mut bytes = vec![];
        render(&mut bytes, 441).unwrap();
        assert_eq!(bytes.len(), 192044);
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(&bytes[24..28], &48000u32.to_le_bytes());
        assert_eq!(&bytes[40..44], &192000u32.to_le_bytes());
        let mut reference = vec![0; 96000];
        Tone::new(441).unwrap().render(&mut reference);
        assert!(
            bytes[44..]
                .chunks_exact(2)
                .zip(reference)
                .all(|(pair, s)| pair == s.to_le_bytes())
        );
    }
}
