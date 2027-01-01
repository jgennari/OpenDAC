#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

bindgen_version=0.2.108
bindgen_root="$PWD/target/wasm-bindgen-cli/$bindgen_version"
if command -v wasm-bindgen >/dev/null && [[ "$(wasm-bindgen --version)" == "wasm-bindgen $bindgen_version" ]]; then
    bindgen="$(command -v wasm-bindgen)"
else
    bindgen="$bindgen_root/bin/wasm-bindgen"
    if [[ ! -x "$bindgen" ]] || [[ "$("$bindgen" --version)" != "wasm-bindgen $bindgen_version" ]]; then
        cargo install --locked --version "$bindgen_version" --root "$bindgen_root" wasm-bindgen-cli
    fi
fi

# Use whole-program optimization to reduce the browser WASM size.
CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
    CARGO_TARGET_DIR="$PWD/target" cargo build --locked --release -p opendac-sim --target wasm32-unknown-unknown
out=target/web
mkdir -p "$out"
stage=$(mktemp -d "$out/.opendac-web.XXXXXX")
lock="$out/.opendac-web.lock"
assets=(index.html app.js installer.js rockusb.js slots.js nano-worker.js style.css THIRD_PARTY_NOTICES.txt LIBERATION-FONTS-LICENSE.txt)
outputs=("${assets[@]}" pkg)
locked=
published=
cleanup() {
    local status=$? name restore_failed=
    if [[ -n "$locked" ]]; then
        if [[ -z "$published" ]]; then
            for name in "${outputs[@]}"; do
                if [[ ! -e "$stage/new/$name" ]]; then
                    rm -rf "$out/$name" || { restore_failed=1; continue; }
                fi
                if [[ -e "$stage/old/$name" || -L "$stage/old/$name" ]]; then
                    mv "$stage/old/$name" "$out/$name" || restore_failed=1
                fi
            done
        fi
        rmdir "$lock"
    fi
    if [[ -n "$restore_failed" ]]; then
        printf 'Could not restore all web outputs. Backups are at %s\n' "$stage/old" >&2
        exit 1
    fi
    rm -rf "$stage"
    exit "$status"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

mkdir -p "$stage/new/pkg" "$stage/old"
"$bindgen" --target web --no-typescript --out-dir "$stage/new/pkg" --out-name opendac_sim \
    target/wasm32-unknown-unknown/release/opendac-sim.wasm
test -s "$stage/new/pkg/opendac_sim.js"
test -s "$stage/new/pkg/opendac_sim_bg.wasm"
cp sim/web/index.html sim/web/app.js sim/web/installer.js sim/web/rockusb.js sim/web/slots.js sim/web/nano-worker.js sim/web/style.css "$stage/new/"
cp THIRD_PARTY_NOTICES.md "$stage/new/THIRD_PARTY_NOTICES.txt"
cp sim/web/fonts/LICENSE "$stage/new/LIBERATION-FONTS-LICENSE.txt"

mkdir "$lock"
locked=1
for name in "${assets[@]}"; do
    if [[ -d "$out/$name" && ! -L "$out/$name" ]]; then
        printf 'Expected a file at %s\n' "$out/$name" >&2
        exit 1
    fi
done
for name in "${outputs[@]}"; do
    if [[ -e "$out/$name" || -L "$out/$name" ]]; then
        mv "$out/$name" "$stage/old/$name"
    fi
    mv "$stage/new/$name" "$out/$name"
done
published=1
printf 'Built %s/%s/\n' "$PWD" "$out"
