fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_LEGACY_MENU");
    let live_menu = std::env::var_os("CARGO_FEATURE_LEGACY_MENU").is_none();
    if live_menu
        && std::env::var_os("CARGO_FEATURE_LIVE_STOCK").is_some()
        && std::env::var("TARGET").unwrap() == "thumbv7m-none-eabi"
    {
        // Only the opt-in verification build needs local stock inputs.
        println!("cargo:rerun-if-env-changed=ECHOLAB_STOCK_SLOT");
        println!("cargo:rerun-if-env-changed=PYTHON");
        println!("cargo:rerun-if-changed=research");
        let slot = std::env::var("ECHOLAB_STOCK_SLOT").expect("run scripts/stock-live.sh");
        println!("cargo:rerun-if-changed={slot}");
        let asm = std::process::Command::new(std::env::var("PYTHON").unwrap_or("python3".into()))
            .args(["-B", "research/stock_asm.py", &slot])
            .env("PYTHONPATH", format!("{dir}/../target/ref"))
            .output()
            .expect("stock assembly generator");
        assert!(
            asm.status.success(),
            "{}",
            String::from_utf8_lossy(&asm.stderr)
        );
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        std::fs::write(out.join("stock.S"), asm.stdout).unwrap();
        println!("cargo:rustc-link-arg-bin=menu=--defsym=STOCK_RECORD=1");
    }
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
            if bin == "menu" && live_menu {
                println!("cargo:rustc-link-arg-bin=menu=--defsym=LIVE_MENU=1");
                if std::env::var_os("CARGO_FEATURE_LIVE_WIDE").is_some() {
                    println!("cargo:rustc-link-arg-bin=menu=--defsym=LIVE_64=1");
                }
            }
            println!("cargo:rustc-link-arg-bin={bin}=-T{dir}/{script}.ld");
        }
    }
}
