fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let thumb = std::env::var("TARGET").as_deref() == Ok("thumbv7m-none-eabi");
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_LEGACY_MENU");
    let flac = std::env::var_os("CARGO_FEATURE_LIVE_FLAC").is_some();
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_LIVE_FLAC");
    let player = std::env::var_os("CARGO_FEATURE_LIVE_PLAYER").is_some();
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_LIVE_PLAYER");
    if player {
        build_mp3();
    }
    let live_menu = std::env::var_os("CARGO_FEATURE_LEGACY_MENU").is_none();
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_LIVE_NATIVE");
    println!("cargo:rerun-if-env-changed=ECHOLAB_NATIVE_RX_KIB");
    let native_linker = if thumb && std::env::var_os("CARGO_FEATURE_LIVE_NATIVE").is_some() {
        assert!(
            live_menu && player,
            "live-native requires the live-player menu"
        );
        Some(native_linker(&dir))
    } else {
        None
    };
    if live_menu && std::env::var_os("CARGO_FEATURE_LIVE_STOCK").is_some() && thumb {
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
        if thumb {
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
            let linker = if bin == "menu" {
                native_linker.as_deref()
            } else {
                None
            };
            let default_linker = format!("{dir}/{script}.ld");
            let linker = linker.unwrap_or(&default_linker);
            println!("cargo:rustc-link-arg-bin={bin}=-T{linker}");
        }
    }
}

fn native_linker(dir: &str) -> String {
    let kib = match std::env::var("ECHOLAB_NATIVE_RX_KIB").as_deref() {
        Err(std::env::VarError::NotPresent) | Ok("152") => 152,
        Ok("184") => 184,
        Ok("192") => 192,
        _ => panic!("ECHOLAB_NATIVE_RX_KIB must be 152, 184 or 192"),
    };
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let page = 0x0305_0000 + (kib - 4) * 1024;
    std::fs::write(
        out.join("live_native_rx.rs"),
        format!(
            r#"const PAGE: u32 = {page:#010x};
core::arch::global_asm!(
    ".global LIVE_NATIVE_PROBE_PAGE",
    ".set LIVE_NATIVE_PROBE_PAGE, {{page}}",
    ".global __native_worker_start, __native_worker_end, __native_dma_size, __native_wav_ring_size",
    ".set __native_worker_start, {{worker_start}}",
    ".set __native_worker_end, {{worker_end}}",
    ".set __native_dma_size, {{dma_size}}",
    ".set __native_wav_ring_size, {{wav_ring_size}}",
    page = const PAGE,
    worker_start = const echolab_board::decode_core::hardware::RESERVATION.start,
    worker_end = const echolab_board::decode_core::hardware::RESERVATION.end,
    dma_size = const core::mem::size_of::<super::native::Scratch>(),
    wav_ring_size = const super::pcm::CAP,
);
"#
        ),
    )
    .unwrap();
    println!("cargo:rustc-link-arg-bin=menu=--defsym=LIVE_NATIVE_RX_KIB={kib}");
    if kib == 152 {
        return format!("{dir}/hello.ld");
    }

    // The RKNanoD TRM, table 12-1, places SYSRAM1 at 0x03050000..0x03090000.
    // These standalone images enter the next 32 KiB bank. Keep 64 KiB above
    // RX and require a separate package profile for each expanded window.
    let template = std::fs::read_to_string(format!("{dir}/hello.ld")).unwrap();
    let limit = "DEFINED(LIVE_PLAYER) ? 152K";
    let boundary = "0x030766e4, \"player RX exceeds stock M0\"";
    assert_eq!(
        template.matches(limit).count(),
        1,
        "player RX limit changed"
    );
    assert_eq!(
        template.matches(boundary).count(),
        1,
        "stock RX bound changed"
    );
    let mut script = template
        .replace(limit, &format!("DEFINED(LIVE_PLAYER) ? {kib}K"))
        .replace(boundary, "0x03080000, \"native RX exceeds offline window\"");
    script.push_str(
        "\nASSERT(LIVE_NATIVE_PROBE_PAGE == ADDR(.high_page), \"native proof page mismatch\")\n",
    );
    let path = out.join("live-native.ld");
    std::fs::write(&path, script).unwrap();
    path.into_os_string().into_string().unwrap()
}

/// Build the Apache-licensed fixed-point decoder for firmware and host replay.
fn build_mp3() {
    let dir = "vendor/pvmp3";
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_AUDIO_ENGINE");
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
        if std::env::var_os("CARGO_FEATURE_AUDIO_ENGINE").is_some() {
            // CAL executes a fixed-delta copy of RX. Keep address-taken
            // functions such as Huffman and CRC dispatch relative to that
            // copy. Clang's driver rejects -fropi in C++ mode, so select
            // its backend relocation model for this freestanding decoder.
            decoder
                .flag("-Xclang")
                .flag("-mrelocation-model")
                .flag("-Xclang")
                .flag("ropi");
        }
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
    // The integrated native menu needs extra MP3 throughput while retaining
    // the compact kernels used by the legacy player.
    let mut synthesis = (std::env::var("TARGET").as_deref() == Ok("thumbv7m-none-eabi")
        && std::env::var_os("CARGO_FEATURE_LIVE_NATIVE_FULL").is_some())
    .then(|| {
        let mut build = kernels.clone();
        build.opt_level(3);
        build
    });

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
        if let Some(synthesis) = &mut synthesis
            && name == "pvmp3_poly_phase_synthesis.cpp"
        {
            synthesis.file(path);
        } else if matches!(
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
    if std::env::var_os("CARGO_FEATURE_LIVE_NATIVE_FULL").is_some() {
        // The Nano bridge only uses flat EQ. Keep the same synthesis kernels.
        decoder.define("NANO_MP3_FLAT_ONLY", None);
    }
    decoder.compile("nano_mp3");
    kernels.compile("nano_mp3_hot");
    if let Some(synthesis) = synthesis {
        synthesis.compile("nano_mp3_synthesis");
    }
}
