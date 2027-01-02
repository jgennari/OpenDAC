use opendac::nano_layout as layout;

fn main() {
    println!("cargo:rustc-check-cfg=cfg(opendac_experimental_app_slot)");
    println!("cargo:rerun-if-changed=player.ld");
    println!("cargo:rerun-if-changed=cal.ld");
    println!("cargo:rerun-if-changed=split-player.ld");
    if std::env::var_os("CARGO_FEATURE_PLAYER").is_none() {
        return;
    }
    let hardware = std::env::var_os("CARGO_FEATURE_AUDIO_ENGINE_OUTPUT_IRQ").is_some();
    let thumb = std::env::var("TARGET").as_deref() == Ok("thumbv7m-none-eabi");
    build_mp3(thumb, hardware);
    if thumb {
        let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        for (name, value) in [
            ("LAYOUT_RX_BASE", layout::RX_BASE),
            ("LAYOUT_RX_BYTES", layout::RX_BYTES),
            ("LAYOUT_FOREGROUND_START", layout::FOREGROUND_START),
            ("LAYOUT_FOREGROUND_END", layout::FOREGROUND_END),
            ("LAYOUT_PAGE", layout::PAGE),
            ("LAYOUT_VECTORS_BYTES", layout::VECTORS_BYTES),
            (
                "LAYOUT_COMPANION_CHECKSUM_OFFSET",
                layout::COMPANION_CHECKSUM_OFFSET,
            ),
            ("LAYOUT_STACK_FLOOR", layout::STACK_FLOOR),
            ("LAYOUT_STACK_TOP", layout::STACK_TOP),
            ("LAYOUT_SCRATCH_BYTES", layout::SCRATCH_BYTES),
            (
                "LAYOUT_PLAYER_SCRATCH_TAIL_BYTES",
                layout::PLAYER_SCRATCH_TAIL_BYTES,
            ),
            ("LAYOUT_PLAYER_CACHE_BYTES", layout::PLAYER_CACHE_BYTES),
            (
                "LAYOUT_PLAYER_DIAGNOSTIC_MARKER_BYTES",
                layout::PLAYER_DIAGNOSTIC_MARKER_BYTES,
            ),
            ("LAYOUT_CAL_RX_BASE", layout::CAL_RX_BASE),
            ("LAYOUT_CAL_RX_BYTES", layout::CAL_RETAINED_BYTES),
            ("LAYOUT_COMPANION_BASE", layout::COMPANION_BASE),
            ("LAYOUT_COMPANION_END", layout::COMPANION_END),
            (
                "LAYOUT_CORE_A_EXTENSION_BASE",
                layout::CORE_A_EXTENSION_BASE,
            ),
            (
                "LAYOUT_CORE_A_EXTENSION_BYTES",
                layout::CORE_A_EXTENSION_BYTES,
            ),
            ("LAYOUT_HIGHRAM1_END", layout::HIGHRAM1_END),
            ("LAYOUT_SYSRAM1_END", layout::SYSRAM1_END),
            ("LAYOUT_SYSRAM1_GUARD_BYTES", layout::SYSRAM1_GUARD_BYTES),
            ("LAYOUT_CRASH_BASE", layout::CRASH_BASE),
            ("LAYOUT_CODEC_BASE", layout::CODEC_BASE),
            ("LAYOUT_CODEC_FRAME_BYTES", layout::CODEC_FRAME_BYTES),
            (
                "LAYOUT_COMPRESSED_RING_BYTES",
                layout::COMPRESSED_RING_BYTES,
            ),
            ("LAYOUT_FAT_BYTES", layout::FAT_BYTES),
            ("LAYOUT_USB_BYTES", layout::USB_BYTES),
            ("LAYOUT_CATALOG_BASE", layout::CATALOG_BASE),
            ("LAYOUT_CATALOG_BYTES", layout::CATALOG_BYTES),
            ("LAYOUT_PROCESS_STACK_FLOOR", layout::PROCESS_STACK_FLOOR),
            ("LAYOUT_PROCESS_STACK_TOP", layout::PROCESS_STACK_TOP),
            ("LAYOUT_PROCESS_STACK_BYTES", layout::PROCESS_STACK_BYTES),
        ] {
            println!("cargo:rustc-link-arg-bin=player=--defsym={name}={value}");
        }
        if hardware {
            let kib = layout::RX_BYTES / layout::KIB;
            println!("cargo:rustc-link-arg-bin=player=--defsym=PLAYER_RX_KIB={kib}");
        }
        if std::env::var_os("CARGO_FEATURE_CAL_WORKER").is_some() {
            println!("cargo:rustc-link-arg-bin=player=-T{dir}/cal.ld");
            return;
        }
        let split = std::env::var_os("CARGO_FEATURE_SPLIT_PLAYER").is_some();
        if split {
            println!("cargo:rustc-link-arg-bin=player=--defsym=SPLIT_PLAYER=1");
        }
        println!("cargo:rustc-link-arg-bin=player=-T{dir}/player.ld");
        if split {
            println!("cargo:rustc-link-arg-bin=player=-T{dir}/split-player.ld");
        }
        println!("cargo:rustc-link-arg-bin=player=--defsym=PLAYER_PROFILE=1");
    }
}

/// Build the Apache-licensed fixed-point decoder for firmware and host replay.
fn build_mp3(thumb: bool, hardware: bool) {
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
    let mut decoder_lto = false;
    if thumb {
        if !has_thumb_tool_override("CXX") {
            decoder.compiler("clang++");
        }
        decoder.flag("-mcpu=cortex-m3").flag("-mthumb");
        if hardware {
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
        decoder_lto = hardware && decoder.get_compiler().is_like_clang();
        // Clang LTO needs a bitcode-aware archiver. Darwin also needs an
        // alternate archiver to index ARM ELF objects.
        let host = std::env::var("HOST").unwrap();
        if (decoder_lto || host.ends_with("-apple-darwin")) && !has_thumb_tool_override("AR") {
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
    if thumb {
        // Keep all Thumb kernels within the shared player RX budget.
        decoder.flag_if_supported("-fno-unroll-loops");
    }
    let mut kernels = decoder.clone();
    if thumb {
        kernels.flag_if_supported("-Oz");
        decoder.flag_if_supported("-Oz");
    } else {
        kernels.opt_level(3);
    }
    // Boost polyphase synthesis throughput on the unified player build.
    let mut synthesis = (thumb && hardware).then(|| {
        let mut build = decoder.clone();
        build.flag_if_supported("-O3");
        build.opt_level(3);
        build
    });

    if decoder_lto {
        // Link the size-optimized decoder with cross-file visibility. Keep
        // the O3 synthesis kernel separate for real-time throughput.
        decoder.flag("-flto");
        kernels.flag("-flto");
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
    if hardware {
        // The Nano bridge only uses flat EQ. Keep the same synthesis kernels.
        decoder.define("NANO_MP3_FLAT_ONLY", None);
    }
    decoder.compile("nano_mp3");
    kernels.compile("nano_mp3_hot");
    if let Some(synthesis) = synthesis {
        synthesis.compile("nano_mp3_synthesis");
    }
}

// Explicit cc builder tools skip cc's environment lookups. Record every
// override so switching to or from the pinned wrapper rebuilds the archives.
fn has_thumb_tool_override(tool: &str) -> bool {
    let mut overridden = false;
    for name in [
        format!("{tool}_thumbv7m-none-eabi"),
        format!("{tool}_thumbv7m_none_eabi"),
        format!("TARGET_{tool}"),
        tool.into(),
    ] {
        println!("cargo:rerun-if-env-changed={name}");
        overridden |= std::env::var_os(name).is_some();
    }
    overridden
}
