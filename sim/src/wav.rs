use echolab::{
    SAMPLE_RATE,
    signal::{Generator, Signal},
};
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

fn render(out: &mut impl Write, signal: Signal) -> io::Result<()> {
    let mut generator = Generator::new(signal).ok_or(io::ErrorKind::InvalidInput)?;
    let channels = signal.channels();
    let align = channels * 2;
    let data_len = signal.frames() * u32::from(align);
    out.write_all(b"RIFF")?;
    out.write_all(&(36 + data_len).to_le_bytes())?;
    out.write_all(b"WAVEfmt ")?;
    out.write_all(&16u32.to_le_bytes())?;
    out.write_all(&1u16.to_le_bytes())?; // PCM
    out.write_all(&channels.to_le_bytes())?;
    out.write_all(&SAMPLE_RATE.to_le_bytes())?;
    out.write_all(&(SAMPLE_RATE * u32::from(align)).to_le_bytes())?;
    out.write_all(&align.to_le_bytes())?;
    out.write_all(&16u16.to_le_bytes())?;
    out.write_all(b"data")?;
    out.write_all(&data_len.to_le_bytes())?;
    let mut block = [[0; 2]; 480];
    let mut remaining = signal.frames() as usize;
    while remaining > 0 {
        let n = remaining.min(block.len());
        generator.render(&mut block[..n]);
        for frame in &block[..n] {
            for sample in &frame[..usize::from(channels)] {
                out.write_all(&sample.to_le_bytes())?;
            }
        }
        remaining -= n;
    }
    out.flush()
}

fn name(signal: Signal) -> String {
    match signal {
        Signal::Sine(hz) => format!("{hz}Hz"),
        Signal::Square(hz) => format!("square-{hz}Hz"),
        Signal::Triangle(hz) => format!("triangle-{hz}Hz"),
        Signal::Saw(hz) => format!("saw-{hz}Hz"),
        Signal::White => "white".into(),
        Signal::Pink => "pink".into(),
        Signal::Brown => "brown".into(),
        Signal::Linear => "linear-sweep".into(),
        Signal::Log => "log-sweep".into(),
        Signal::Left => "left".into(),
        Signal::Right => "right".into(),
        Signal::InPhase => "in-phase".into(),
        Signal::AntiPhase => "invert-right".into(),
        Signal::BenchTest => "bench-test".into(),
    }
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
pub fn export(signal: Signal) -> io::Result<PathBuf> {
    let dir = export_directory()?;
    let stem = name(signal);
    for take in 1..=9999 {
        let path = dir.join(format!("echolab-{stem}-{take:02}.wav"));
        match File::create_new(&path) {
            Ok(file) => {
                if let Err(e) = render(&mut BufWriter::new(file), signal) {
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
    fn bench_wav_has_exact_stereo_duration() {
        let signal = Signal::BenchTest;
        let mut bytes = vec![];
        render(&mut bytes, signal).unwrap();
        let data_len = 30u32 * 48_000 * 4;
        assert_eq!(name(signal), "bench-test");
        assert_eq!(bytes.len(), data_len as usize + 44);
        assert_eq!(&bytes[22..24], &2u16.to_le_bytes());
        assert_eq!(&bytes[40..44], &data_len.to_le_bytes());
        assert_eq!(&bytes[44..48], &[0; 4]);
        assert_eq!(&bytes[bytes.len() - 4..], &[0; 4]);
    }

    #[test]
    fn pcm_matches_oscillator_across_blocks() {
        let mut bytes = vec![];
        render(&mut bytes, Signal::Sine(441)).unwrap();
        assert_eq!(bytes.len(), 192044);
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(&bytes[24..28], &48000u32.to_le_bytes());
        assert_eq!(&bytes[40..44], &192000u32.to_le_bytes());
        let mut reference = vec![0; 96000];
        echolab::Tone::new(441).unwrap().render(&mut reference);
        assert!(
            bytes[44 + 960..bytes.len() - 960]
                .chunks_exact(2)
                .zip(&reference[480..])
                .all(|(pair, s)| pair == s.to_le_bytes())
        );
    }
}
