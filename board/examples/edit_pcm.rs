//! Render the exact producer-command timeline observed by the Thumb replay.
use echolab::diagnostics::{edit_wire::action, transition::Source};
use std::io::{self, Write};
fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let frames: u32 = args.next().unwrap().parse().unwrap();
    assert!((480..=96_000).contains(&frames));
    let mut edits = args
        .map(|arg| {
            let fields: Vec<u32> = arg.split(',').map(|v| v.parse().unwrap()).collect();
            let [at, cmd, wave, route, level, hz] = fields[..] else {
                panic!("expected six action fields")
            };
            let [lo, hi] = u16::try_from(hz).unwrap().to_le_bytes();
            let cmd = action(&[cmd as u8, wave as u8, route as u8, level as u8, lo, hi]).unwrap();
            (at, cmd)
        })
        .peekable();
    let mut source = Source::new();
    let mut out = io::BufWriter::new(io::stdout().lock());
    for index in 0..frames {
        while edits.peek().is_some_and(|(at, _)| *at == index) {
            assert!(source.apply(edits.next().unwrap().1));
        }
        for mut word in source.next_frame().unwrap() {
            if frames - index <= 480 {
                word = (i64::from(word) * i64::from(frames - index - 1) / 480) as i32
            }
            out.write_all(&word.to_le_bytes())?;
        }
    }
    assert!(edits.next().is_none());
    out.flush()
}
