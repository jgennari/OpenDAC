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

CARGO_TARGET_DIR="$PWD/target" cargo build --locked --release -p echolab-sim --target wasm32-unknown-unknown
mkdir -p target/web/pkg
"$bindgen" --target web --no-typescript --out-dir target/web/pkg --out-name echolab_sim \
    target/wasm32-unknown-unknown/release/echolab-sim.wasm
cp sim/web/index.html sim/web/app.js sim/web/nano-worker.js sim/web/style.css target/web/
cp THIRD_PARTY_NOTICES.md target/web/THIRD_PARTY_NOTICES.txt
cp sim/web/fonts/LICENSE target/web/LIBERATION-FONTS-LICENSE.txt
printf 'Built %s/target/web/\n' "$PWD"
