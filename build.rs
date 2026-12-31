// Compute the quarter-wave table on the host, keeping floating point off the player.
fn main() {
    println!("cargo:rustc-check-cfg=cfg(peq_thumbv7m)");
    if std::env::var("TARGET").as_deref() == Ok("thumbv7m-none-eabi") {
        println!("cargo:rustc-cfg=peq_thumbv7m");
    }

    let table: Vec<i16> = (0..=256)
        .map(|i| (3277.0 * (std::f64::consts::FRAC_PI_2 * i as f64 / 256.0).sin()).round() as i16)
        .collect();
    let dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(dir.join("sine.rs"), format!("{table:?}")).unwrap();
    println!("cargo:rerun-if-changed=build.rs");
}
