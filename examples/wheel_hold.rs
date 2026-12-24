use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;

use opendac::ui::display::{Framebuffer, WheelStage, draw_wheel_hold};

fn main() -> io::Result<()> {
    let directory = std::env::args_os()
        .nth(1)
        .map_or_else(|| PathBuf::from("target/wheel-hold"), PathBuf::from);
    fs::create_dir_all(&directory)?;

    use WheelStage::*;
    let mut frame = Framebuffer::default();
    for (name, stage, filled) in [
        ("sleep-0", Sleep, 0),
        ("sleep-10", Sleep, 10),
        ("sleep-20", Sleep, 20),
        ("shutdown-0", Shutdown, 0),
        ("shutdown-10", Shutdown, 10),
        ("shutdown-accepted", PoweringOff, 21),
        ("loader-0", Loader, 0),
        ("loader-10", Loader, 10),
        ("loader-accepted", EnteringLoader, 21),
    ] {
        draw_wheel_hold(&mut frame, stage, filled);
        let mut file = BufWriter::new(File::create(directory.join(format!("{name}.pbm")))?);
        writeln!(file, "P4\n128 32")?;
        // A PBM one-bit denotes black. Preserve the lit OLED pixels as white.
        for y in 0..32 {
            let mut row = [0; 16];
            for x in 0..128 {
                row[x / 8] |= u8::from(!frame.pixel(x, y)) << (7 - x % 8);
            }
            file.write_all(&row)?;
        }
        file.flush()?;
    }
    Ok(())
}
