fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_LEGACY_MENU");
    let flac = std::env::var_os("CARGO_FEATURE_LIVE_FLAC").is_some();
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_LIVE_FLAC");
    let player = std::env::var_os("CARGO_FEATURE_LIVE_PLAYER").is_some();
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_LIVE_PLAYER");
    if player {
        build_mp3();
    }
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
                if flac {
                    assert!(std::env::var_os("CARGO_FEATURE_LIVE_STOCK").is_none());
                    println!("cargo:rustc-link-arg-bin=menu=--defsym=LIVE_FLAC=1");
                }
                if player {
                    println!("cargo:rustc-link-arg-bin=menu=--defsym=LIVE_PLAYER=1");
                }
                if std::env::var_os("CARGO_FEATURE_LIVE_WIDE").is_some() {
                    println!("cargo:rustc-link-arg-bin=menu=--defsym=LIVE_64=1");
                }
            }
            println!("cargo:rustc-link-arg-bin={bin}=-T{dir}/{script}.ld");
        }
    }
}

/// Build the Apache-licensed fixed-point decoder for firmware and host replay.
fn build_mp3() {
    let dir = "vendor/pvmp3";
    let mut decoder = cc::Build::new();
    decoder
        .cpp(true)
        .cpp_link_stdlib(None)
        .std("c++17")
        .flag("-ffreestanding")
        .flag("-fno-exceptions")
        .flag("-fno-rtti")
        .flag("-fwrapv")
        .flag("-fno-strict-aliasing")
        // The upstream float literals describe compile-time Q-format tables.
        .flag_if_supported("-Wno-implicit-const-int-float-conversion")
        .opt_level_str("s");
    if std::env::var("TARGET").as_deref() == Ok("thumbv7m-none-eabi") {
        if ![
            "CXX_thumbv7m-none-eabi",
            "CXX_thumbv7m_none_eabi",
            "TARGET_CXX",
            "CXX",
        ]
        .iter()
        .any(|key| std::env::var_os(key).is_some())
        {
            decoder.compiler("clang++");
        }
        decoder.flag("-mcpu=cortex-m3").flag("-mthumb");
        // Darwin's ar/ranlib cannot index ARM ELF objects.
        let host = std::env::var("HOST").unwrap();
        if host.ends_with("-apple-darwin")
            && ![
                "AR_thumbv7m-none-eabi",
                "AR_thumbv7m_none_eabi",
                "TARGET_AR",
                "AR",
            ]
            .iter()
            .any(|key| std::env::var_os(key).is_some())
        {
            let output = std::process::Command::new(std::env::var_os("RUSTC").unwrap())
                .args(["--print", "sysroot"])
                .output()
                .expect("locate Rust toolchain");
            let sysroot = std::str::from_utf8(&output.stdout).unwrap().trim();
            let ar = std::path::Path::new(sysroot)
                .join("lib/rustlib")
                .join(host)
                .join("bin/llvm-ar");
            if ar.is_file() {
                decoder.archiver(ar);
            } else {
                decoder.archiver("llvm-ar");
            }
        }
    }

    // Keep the tables and frame setup compact. The hot kernel optimization
    // split preserves real-time headroom without moving the RX proof page.
    let mut kernels = decoder.clone();
    // Keep the integrated kernels at -Os to leave space for the large-card
    // browser and high-rate converter. Host replay keeps the fast build.
    if std::env::var("TARGET").as_deref() != Ok("thumbv7m-none-eabi") {
        kernels.opt_level(3);
    }
    // Recover room for FLAC prediction without slowing the MP3 kernels.
    if std::env::var("TARGET").as_deref() == Ok("thumbv7m-none-eabi") {
        decoder.flag_if_supported("-Oz");
    }
    let mut files = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    files.sort_unstable();
    for path in files {
        println!("cargo:rerun-if-changed={}", path.display());
        if path.extension().is_none_or(|ext| ext != "cpp") {
            continue;
        }
        let name = path.file_name().unwrap().to_str().unwrap();
        if matches!(
            name,
            "pvmp3_alias_reduction.cpp"
                | "pvmp3_dct_16.cpp"
                | "pvmp3_dct_6.cpp"
                | "pvmp3_dct_9.cpp"
                | "pvmp3_dequantize_sample.cpp"
                | "pvmp3_framedecoder.cpp"
                | "pvmp3_huffman_parsing.cpp"
                | "pvmp3_imdct_synth.cpp"
                | "pvmp3_mdct_18.cpp"
                | "pvmp3_mdct_6.cpp"
                | "pvmp3_mpeg2_stereo_proc.cpp"
                | "pvmp3_poly_phase_synthesis.cpp"
                | "pvmp3_polyphase_filter_window.cpp"
                | "pvmp3_reorder.cpp"
                | "pvmp3_stereo_proc.cpp"
        ) {
            kernels.file(path);
        } else {
            decoder.file(path);
        }
    }
    decoder.compile("nano_mp3");
    kernels.compile("nano_mp3_hot");
}
