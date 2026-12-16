fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    for (bin, script) in [
        ("offline", "offline"),
        ("hello", "hello"),
        ("menu", "hello"),
    ] {
        println!("cargo:rerun-if-changed={script}.ld");
        if std::env::var("TARGET").unwrap() == "thumbv7m-none-eabi" {
            println!("cargo:rustc-link-arg-bin={bin}=-T{dir}/{script}.ld");
        }
    }
}
