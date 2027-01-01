#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."

repo=$(mktemp -d)
trap 'rm -rf "$repo"' EXIT
trap 'exit 1' HUP INT TERM
mkdir -p "$repo/scripts" "$repo/bin" "$repo/sim/web/fonts"
cp scripts/mac-app.sh scripts/web.sh "$repo/scripts/"
cd "$repo"
for source in index.html app.js installer.js rockusb.js slots.js nano-worker.js style.css fonts/LICENSE; do
    printf 'new %s\n' "$source" > "sim/web/$source"
done
printf 'notices\n' > THIRD_PARTY_NOTICES.md

export REAL_MV
REAL_MV=$(command -v mv)
cat > bin/mv <<'STUB'
#!/bin/sh
case "${FAIL_MOVE:-}:$1" in
    app:*/.opendac-app.*/OpenDAC.app|web:*/.opendac-web.*/new/pkg) exit 1 ;;
esac
exec "$REAL_MV" "$@"
STUB
cat > bin/cargo <<'STUB'
#!/bin/sh
set -eu
case " $* " in
    *' --target wasm32-unknown-unknown '*) exit 0 ;;
esac
mkdir -p "$CARGO_TARGET_DIR/release"
printf '#!/bin/sh\ntest "$1" = --help\n' > "$CARGO_TARGET_DIR/release/opendac-sim"
STUB
cat > bin/plutil <<'STUB'
#!/bin/sh
test "$1" = -lint && test -s "$2"
STUB
cat > bin/codesign <<'STUB'
#!/bin/sh
set -eu
case "$1" in
    --force) touch "$4/Contents/signed" ;;
    --verify)
        test -f "$3/Contents/signed"
        set -- "$3"/Contents/MacOS/*
        test "$#" -eq 1
        test "${1##*/}" = opendac-sim
        test "${FAIL_VERIFY:-0}" -eq 0
        ;;
    *) exit 1 ;;
esac
STUB
cat > bin/wasm-bindgen <<'STUB'
#!/bin/sh
set -eu
if [ "$1" = --version ]; then
    printf 'wasm-bindgen 0.2.108\n'
    exit 0
fi
test "$4" = --out-dir
printf 'new js\n' > "$5/opendac_sim.js"
if [ "${INCOMPLETE_BINDGEN:-0}" -eq 0 ]; then
    printf 'new wasm\n' > "$5/opendac_sim_bg.wasm"
fi
STUB
chmod +x bin/*
export PATH="$PWD/bin:$PATH"
export CARGO_TARGET_DIR='cargo output'

macos="$CARGO_TARGET_DIR/release/OpenDAC.app/Contents/MacOS"
mkdir -p "$macos" target/web/pkg target/web/firmware
touch "$macos/obsolete-sim" "$CARGO_TARGET_DIR/release/keep"
touch target/web/pkg/obsolete.js target/web/pkg/obsolete_bg.wasm target/web/firmware/keep
printf 'previous html\n' > target/web/index.html

expect_failure() {
    if "$@"; then
        printf 'Expected failure from %s\n' "$*" >&2
        exit 1
    fi
}

expect_failure env FAIL_VERIFY=1 ./scripts/mac-app.sh --offline
test -f "$macos/obsolete-sim"
expect_failure env FAIL_MOVE=app ./scripts/mac-app.sh --offline
test -f "$macos/obsolete-sim"
./scripts/mac-app.sh --offline
codesign --verify --strict "${macos%/Contents/MacOS}"
test -f "$CARGO_TARGET_DIR/release/keep"

expect_failure env INCOMPLETE_BINDGEN=1 ./scripts/web.sh
test -f target/web/pkg/obsolete.js
expect_failure env FAIL_MOVE=web ./scripts/web.sh
test -f target/web/pkg/obsolete.js
test "$(cat target/web/index.html)" = 'previous html'
test ! -e target/web/app.js
./scripts/web.sh
test "$(ls target/web/pkg)" = "$(printf 'opendac_sim.js\nopendac_sim_bg.wasm')"
test "$(cat target/web/pkg/opendac_sim.js)" = 'new js'
test "$(cat target/web/pkg/opendac_sim_bg.wasm)" = 'new wasm'
cmp sim/web/index.html target/web/index.html
test -f target/web/firmware/keep
test -z "$(find "$CARGO_TARGET_DIR/release" target/web -name '.opendac-*')"
