#!/bin/sh
# Run a build with the pinned Cortex-M3 MP3 compiler and archiver.
set -eu

if [ "$#" -eq 0 ]; then
    echo "usage: $0 COMMAND [ARG ...]" >&2
    exit 2
fi

# Match the LLVM version embedded in the CI Rust 1.96.0 linker for C++ LTO.
version=22.1.2
major=${version%%.*}
case "$(uname -s):$(uname -m)" in
    Darwin:arm64)
        platform=macOS-ARM64
        sha256=7b290ec4529c309b6b952d64a3513595c816dff1c217d54466a586d6e35dcec9
        ;;
    Linux:x86_64)
        platform=Linux-X64
        sha256=ff32497b6801267ee427bc69cdaeecfb2d19578af8c2a942e864c45215f9a2ac
        ;;
    *)
        echo "Pinned MP3 toolchain supports macOS arm64 and Linux x86_64. Run the build command directly to use native tools." >&2
        exit 1
        ;;
esac

root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
store="$root/target/toolchains"
release="LLVM-$version-$platform"
prefix="$store/$release"
complete_toolchain() {
    [ -x "$prefix/bin/clang++" ] && [ -x "$prefix/bin/llvm-ar" ] &&
        [ -r "$prefix/lib/clang/$major/include/stdint.h" ]
}
if ! complete_toolchain; then
    if ! command -v xz >/dev/null 2>&1; then
        echo "Install xz before provisioning the pinned MP3 toolchain." >&2
        exit 1
    fi
    mkdir -p "$store"
    stage=$(mktemp -d "$store/.mp3-llvm.XXXXXX")
    trap 'rm -rf "$stage"' EXIT
    trap 'exit 1' HUP INT TERM

    archive="$store/$release.tar.xz"
    if [ ! -f "$archive" ]; then
        archive="$stage/$release.tar.xz"
        curl -fL --retry 3 -o "$archive" \
            "https://github.com/llvm/llvm-project/releases/download/llvmorg-$version/$release.tar.xz"
    fi
    printf '%s  %s\n' "$sha256" "$archive" | shasum -a 256 -c -

    mkdir "$stage/$release"
    # The upstream bundle also ships multi-gigabyte libraries and tools.
    # The freestanding decoder uses only these binaries and resource headers.
    xz -T4 -dc "$archive" | tar -xf - --strip-components 1 -C "$stage/$release" \
        "$release/bin/clang-$major" "$release/bin/clang" "$release/bin/clang++" \
        "$release/bin/llvm-ar" "$release/lib/clang/$major/include"
    "$stage/$release/bin/clang++" --version >&2
    "$stage/$release/bin/llvm-ar" --version >&2
    mv -n "$stage/$release" "$store/"
    if ! complete_toolchain; then
        echo "Incomplete MP3 toolchain at $prefix. Remove it and retry." >&2
        exit 1
    fi
    rm -rf "$stage"
    trap - EXIT HUP INT TERM
fi

# The underscore keys survive shell wrappers. Remove cc's higher priority
# hyphenated keys so an inherited override cannot bypass the pin.
exec env -u CXX_thumbv7m-none-eabi -u AR_thumbv7m-none-eabi \
    OPENDAC_PIN_PLAYER=1 CXX_thumbv7m_none_eabi="$prefix/bin/clang++" \
    AR_thumbv7m_none_eabi="$prefix/bin/llvm-ar" "$@"
