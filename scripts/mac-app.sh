#!/bin/sh
# Build a local ad-hoc signed Finder app for this Mac.
set -eu
cd "$(dirname "$0")/.."
case "$#:${1:-}" in
    0:|1:--offline) ;;
    *) echo "Usage: $0 [--offline]" >&2; exit 2 ;;
esac
cargo build --locked --release -p echolab-sim "$@"
out=${CARGO_TARGET_DIR:-target}/release
app="$out/OpenDAC.app"
mkdir -p "$app/Contents/MacOS"
install -m 755 "$out/echolab-sim" "$app/Contents/MacOS/echolab-sim"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>echolab-sim</string>
  <key>CFBundleName</key><string>OpenDAC</string>
  <key>CFBundleIdentifier</key><string>io.opendac.sim</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
"$app/Contents/MacOS/echolab-sim" --snapshot "$out/preview.png" select
printf 'Built %s\n' "$app"
