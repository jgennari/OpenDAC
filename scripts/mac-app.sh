#!/bin/sh
# Build a local ad-hoc signed Finder app for this Mac.
set -eu
cd "$(dirname "$0")/.."
case "$#:${1:-}" in
    0:|1:--offline) ;;
    *) echo "Usage: $0 [--offline]" >&2; exit 2 ;;
esac
cargo build --locked --release -p opendac-sim "$@"
out=${CARGO_TARGET_DIR:-target}/release
app="$out/OpenDAC.app"
stage=$(mktemp -d "$out/.opendac-app.XXXXXX")
candidate="$stage/OpenDAC.app"
backup="$stage/previous.app"
lock="$out/.opendac-app.lock"
locked=
cleanup() {
    status=$?
    if [ -n "$locked" ]; then
        if { [ -e "$backup" ] || [ -L "$backup" ]; } &&
            [ ! -e "$app" ] && [ ! -L "$app" ]; then
            if ! mv "$backup" "$app"; then
                printf 'Could not restore %s. Previous output is at %s\n' "$app" "$backup" >&2
                rmdir "$lock"
                exit 1
            fi
        fi
        rmdir "$lock"
    fi
    rm -rf "$stage"
    exit "$status"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

mkdir -p "$candidate/Contents/MacOS"
install -m 755 "$out/opendac-sim" "$candidate/Contents/MacOS/opendac-sim"
cat > "$candidate/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>opendac-sim</string>
  <key>CFBundleName</key><string>OpenDAC</string>
  <key>CFBundleIdentifier</key><string>io.opendac.sim</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$candidate/Contents/Info.plist"
codesign --force --sign - "$candidate"
codesign --verify --strict "$candidate"
"$candidate/Contents/MacOS/opendac-sim" --help

mkdir "$lock"
locked=1
if [ -e "$app" ] || [ -L "$app" ]; then
    mv "$app" "$backup"
fi
mv "$candidate" "$app"
printf 'Built %s\n' "$app"
