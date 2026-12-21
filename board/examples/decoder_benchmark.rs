//! Offline host benchmark for the board WAV decoder.
//! See docs/cleanup-research.md for the run command and measurement limits.

fn main() {
    use opendac::SAMPLE_RATE;
    use opendac_board::{
        audio::Frame,
        wav::{ReadAt, WavReader},
    };
    use std::{hint::black_box, time::Instant};

    struct Slice<'a>(&'a [u8]);
    impl ReadAt for Slice<'_> {
        type Error = core::convert::Infallible;

        fn byte_len(&self) -> u64 {
            self.0.len() as u64
        }

        fn read_at(&mut self, offset: u64, dst: &mut [u8]) -> Result<usize, Self::Error> {
            let tail = self.0.get(offset as usize..).unwrap_or_default();
            let count = dst.len().min(tail.len());
            dst[..count].copy_from_slice(&tail[..count]);
            Ok(count)
        }
    }

    let path = std::env::args_os()
        .nth(1)
        .expect("usage: decoder_benchmark <48 kHz stereo PCM16 WAV>");
    let input = std::fs::read(path).unwrap();
    let info = opendac::metadata::read_wave_info(input.len() as u64, |offset, dst| {
        Slice(&input).read_at(offset, dst)
    })
    .unwrap();
    println!("WAV INFO {:?}", info.tags());
    let mut runs = [std::time::Duration::ZERO; 7];
    let mut frames = 0;
    for duration in &mut runs {
        frames = 0;
        let start = Instant::now();
        let mut reader = WavReader::open(Slice(&input)).unwrap();
        let mut block: [Frame; 128] = [[0; 2]; 128];
        loop {
            let count = reader.read_frames(&mut block).unwrap();
            if count == 0 {
                break;
            }
            frames += count;
            black_box(&block[..count]);
        }
        *duration = start.elapsed();
    }
    runs.sort_unstable();
    let ms = runs[3].as_secs_f64() * 1_000.0;
    let speed = frames as f64 / f64::from(SAMPLE_RATE) / runs[3].as_secs_f64();
    println!(
        "{} input B, {frames} frames, {ms:.3} ms median, {speed:.1}x realtime",
        input.len()
    );
}
