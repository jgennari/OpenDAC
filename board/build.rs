fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    for (bin, script) in [
        ("offline", "offline"),
        ("card", "offline"),
        ("hello", "hello"),
        ("menu", "hello"),
    ] {
        println!("cargo:rerun-if-changed={script}.ld");
        if std::env::var("TARGET").unwrap() == "thumbv7m-none-eabi" {
            if bin == "card" {
                println!("cargo:rustc-link-arg-bin=card=--defsym=CARD_PROOF=1");
            }
            println!("cargo:rustc-link-arg-bin={bin}=-T{dir}/{script}.ld");
        }
    }
}
