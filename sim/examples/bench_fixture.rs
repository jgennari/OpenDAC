//! Generate a real desktop request and the expected stereo TX stream for Unicorn.
//! No HID session is opened. Output is binary on stdout.
use echolab::bench::{
    render::Renderer,
    wire::{Request, encode},
};
use std::io::{self, Write};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let plans = echolab_sim::bench::parse(&std::env::args().nth(1).ok_or("missing bench spec")?)?;
    let [plan] = plans.as_slice() else {
        return Err("expected exactly one plan".into());
    };
    let mut out = io::BufWriter::new(io::stdout().lock());
    out.write_all(&encode(0, Request::Run(*plan)))?;
    let mut renderer = Renderer::new(*plan);
    while let Some(pair) = renderer.next_frame() {
        for word in pair {
            out.write_all(&word.to_le_bytes())?;
        }
    }
    assert_eq!(renderer.frames_sent(), plan.frames());
    Ok(out.flush()?)
}
