fn main() {
    println!("cargo:rerun-if-changed=offline.ld");
    if std::env::var("TARGET").unwrap() == "thumbv7m-none-eabi" {
        let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        println!("cargo:rustc-link-arg-bin=offline=-T{dir}/offline.ld");
    }
}
