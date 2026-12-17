//! Emit the unmodified reference slots for the Thumb replay.
use echolab::diagnostics::{matrix, render::Renderer};
use std::io::{self, Write};
fn main() -> io::Result<()> {
    let id = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut renderer = Renderer::new(matrix::plan(id).unwrap());
    let mut out = io::BufWriter::new(io::stdout().lock());
    while let Some(pair) = renderer.next_frame() {
        for word in pair {
            out.write_all(&word.to_le_bytes())?;
        }
    }
    out.flush()
}
