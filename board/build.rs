use opendac::nano_layout::{self as layout, Target};

fn main() {
    println!("cargo:rerun-if-changed=player.ld");
    println!("cargo:rerun-if-env-changed=OPENDAC_VIRTUAL_NANO_IRQ");
    println!("cargo:rustc-check-cfg=cfg(virtual_nano_irq)");
    if std::env::var_os("CARGO_FEATURE_PLAYER").is_none() {
        return;
    }
    let hardware = std::env::var_os("CARGO_FEATURE_AUDIO_ENGINE_OUTPUT_IRQ").is_some();
    let virtual_nano = hardware && std::env::var_os("OPENDAC_VIRTUAL_NANO_IRQ").is_some();
    let thumb = std::env::var("TARGET").as_deref() == Ok("thumbv7m-none-eabi");
    build_mp3(thumb, hardware, virtual_nano);
    if thumb {
        let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        let target = if hardware && !virtual_nano {
            Target::Hardware
        } else {
            Target::Virtual
        };
        for (name, value) in [
            ("LAYOUT_RX_BASE", layout::RX_BASE),
            ("LAYOUT_RX_BYTES", target.rx_bytes()),
            ("LAYOUT_PAGE", layout::PAGE),
            ("LAYOUT_VECTORS_BYTES", layout::VECTORS_BYTES),
            ("LAYOUT_STACK_FLOOR", layout::STACK_FLOOR),
            ("LAYOUT_STACK_TOP", layout::STACK_TOP),
            ("LAYOUT_SCRATCH_BYTES", layout::SCRATCH_BYTES),
            ("LAYOUT_CAL_RX_BASE", layout::CAL_RX_BASE),
            ("LAYOUT_HIGHRAM1_END", layout::HIGHRAM1_END),
            ("LAYOUT_STOCK_M0_END", layout::STOCK_M0_END),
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
            ("LAYOUT_PROCESS_STACK_FLOOR", layout::PROCESS_STACK_FLOOR),
            ("LAYOUT_PROCESS_STACK_TOP", layout::PROCESS_STACK_TOP),
            ("LAYOUT_PROCESS_STACK_BYTES", layout::PROCESS_STACK_BYTES),
        ] {
            println!("cargo:rustc-link-arg-bin=player=--defsym={name}={value}");
        }
        if target == Target::Virtual {
            println!("cargo:rustc-link-arg-bin=player=--defsym=LAYOUT_STOCK_WINDOW=1");
        }
        if hardware {
            let kib = target.rx_bytes() / layout::KIB;
            println!("cargo:rustc-link-arg-bin=player=--defsym=PLAYER_RX_KIB={kib}");
        }
        if virtual_nano {
            println!("cargo:rustc-cfg=virtual_nano_irq");
        }
        println!("cargo:rustc-link-arg-bin=player=-T{dir}/player.ld");
        println!("cargo:rustc-link-arg-bin=player=--defsym=PLAYER_PROFILE=1");
    }
}

/// Build the Apache-licensed fixed-point decoder for firmware and host replay.
fn build_mp3(thumb: bool, hardware: bool, virtual_nano: bool) {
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
    if thumb {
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
    // Recover crash telemetry RX space from Virtual Nano's MP3 kernels.
    // Keep the physical player and host optimization choices.
    if virtual_nano {
        kernels.flag_if_supported("-Oz");
    } else if !thumb {
        kernels.opt_level(3);
    }
    // Recover room for FLAC prediction without slowing the MP3 kernels.
    if thumb {
        decoder.flag_if_supported("-Oz");
    }
    // The integrated native player needs extra MP3 throughput while retaining
    // the compact kernels used by Virtual Nano.
    let mut synthesis = (thumb && hardware).then(|| {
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
        } else if thumb && virtual_nano && name == "pvmp3_framedecoder.cpp" {
            // Leave RX room for catalog labels in the 152 KiB player.
            decoder.file(path);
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
