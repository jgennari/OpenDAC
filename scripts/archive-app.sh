#!/bin/sh
# Archive the smoke-tested app. Verify the extracted bundle before uploading.
set -eu
cd "$(dirname "$0")/.."
target=${CARGO_TARGET_DIR:-target}
app="$target/release/OpenDAC.app"
arch=$(lipo -archs "$app/Contents/MacOS/echolab-sim")
case "$arch" in
    arm64|x86_64) ;;
    *) echo "Unexpected simulator architecture: $arch" >&2; exit 1 ;;
esac
mkdir -p "$target/dist"
zip="OpenDAC-macOS-$arch.zip"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
ditto -c -k --keepParent "$app" "$tmp/$zip"
ditto -x -k "$tmp/$zip" "$tmp"
codesign --verify --strict "$tmp/OpenDAC.app"
mv "$tmp/$zip" "$target/dist/"
cd "$target/dist"
shasum -a 256 "$zip" > "$zip.sha256"
shasum -a 256 -c "$zip.sha256"
