use echolab::{SAMPLE_RATE, Tone};
use std::io::{self, Write};

fn main() -> io::Result<()> {
    let mut tone = Tone::new(1000).unwrap();
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut block = [0; 480];
    for _ in 0..(5 * SAMPLE_RATE as usize / block.len()) {
        tone.render(&mut block);
        for sample in block {
            out.write_all(&sample.to_le_bytes())?;
        }
    }
    out.flush()
}
