fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    for bin in ["offline", "hello"] {
        println!("cargo:rerun-if-changed={bin}.ld");
        if std::env::var("TARGET").unwrap() == "thumbv7m-none-eabi" {
            println!("cargo:rustc-link-arg-bin={bin}=-T{dir}/{bin}.ld");
        }
    }
}
