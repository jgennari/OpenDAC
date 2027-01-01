#!/bin/sh
set -eu

usage() {
    cat <<'USAGE'
Usage: scripts/nano-smoke.sh [static-build-directory [player-image player-image ...]]
       scripts/nano-smoke.sh static-build-directory --release v1.2.3
Defaults: target/web and the linked OpenDAC player ELF.
Pass saved firmware images explicitly to exercise historical imports.
Release mode uses the site's staged firmware assets and needs no local ELF builds.
Requires Node.js, flac and the Playwright cache initialized by scripts/web-smoke.sh.
Set WEB_SMOKE_CHROME to use a specific Chrome/Chromium executable.
Set NANO_SMOKE_ROLLBACK to a prior release image to verify rollback and restoration.
Set NANO_SMOKE_LIVE_TOOLS=1 to check Live Signal Tools on the first explicitly imported image.
Set NANO_SMOKE_SETTINGS_EQ=1 to check Settings Equalizer on the first explicitly imported image.
USAGE
}

case ${1:-} in
    -h|--help) usage; exit 0 ;;
esac

scripts=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
root=$(dirname -- "$scripts")
build=${1:-"$root/target/web"}
if [ "$#" -gt 0 ]; then
    shift
fi
if [ "$#" -eq 0 ]; then
    image=$(CARGO_TARGET_DIR= "$scripts/player.sh" path)
    set -- "$image"
    export NANO_SMOKE_LIVE_TOOLS=1 NANO_SMOKE_SETTINGS_EQ=1
fi
if [ "${1:-}" = --release ]; then
    if [ "$#" -ne 2 ] || [ -z "$2" ]; then
        usage >&2
        exit 2
    fi
fi
if [ ! -f "$build/index.html" ]; then
    printf 'Nano smoke: missing %s/index.html. Supply a built site.\n' "$build" >&2
    exit 2
fi
if [ "$1" != --release ]; then
    for image in "$@"; do
        if [ ! -s "$image" ]; then
            printf 'Nano smoke: firmware image missing or empty at %s\n' "$image" >&2
            exit 2
        fi
    done
fi
if ! command -v flac >/dev/null; then
    printf 'Nano smoke: flac is required to generate the compressed playback fixture.\n' >&2
    exit 2
fi
if [ -n "${NANO_SMOKE_ROLLBACK:-}" ] && [ ! -s "$NANO_SMOKE_ROLLBACK" ]; then
    printf 'Nano smoke: rollback image missing or empty at %s\n' "$NANO_SMOKE_ROLLBACK" >&2
    exit 2
fi

version=1.62.1
module=${XDG_CACHE_HOME:-"$HOME/.cache"}/opendac-web-smoke/playwright-$version/node_modules/playwright
if [ ! -f "$module/index.mjs" ]; then
    printf 'Nano smoke: Playwright cache missing. Initialize it with scripts/web-smoke.sh.\n' >&2
    exit 2
fi

chrome=${WEB_SMOKE_CHROME:-}
if [ -z "$chrome" ] && [ "$(uname -s)" = Darwin ]; then
    mac_chrome='/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
    if [ -x "$mac_chrome" ]; then
        chrome=$mac_chrome
    fi
fi
if [ -z "$chrome" ]; then
    chrome=$(command -v google-chrome || command -v chromium || command -v chromium-browser || true)
fi
if [ -n "$chrome" ] && [ ! -x "$chrome" ]; then
    printf 'Nano smoke: Chrome executable is unavailable at %s\n' "$chrome" >&2
    exit 2
fi

exec node "$scripts/nano-smoke.mjs" "$build" "$module/index.mjs" "$chrome" "$@"
