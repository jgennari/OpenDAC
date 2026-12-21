#!/bin/sh
set -eu

usage() {
    cat <<'USAGE'
Usage: scripts/web-smoke.sh [static-build-directory]
Default build: target/web (build first with scripts/web.sh)
Requires Node.js 20+ and npm. Uses headless, muted Chromium.
Set WEB_SMOKE_CHROME to use a specific Chrome/Chromium executable.
For Linux CI without browser system libraries:
  npx --yes playwright@1.62.1 install --with-deps chromium
USAGE
}

case ${1:-} in
    -h|--help) usage; exit 0 ;;
esac
if [ "$#" -gt 1 ]; then
    usage >&2
    exit 2
fi

scripts=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
build=${1:-"$scripts/../target/web"}
if [ ! -f "$build/index.html" ]; then
    printf 'Web smoke: missing %s/index.html. Build with scripts/web.sh first.\n' "$build" >&2
    exit 2
fi

version=1.62.1
cache=${XDG_CACHE_HOME:-"$HOME/.cache"}/opendac-web-smoke/playwright-$version
module="$cache/node_modules/playwright"
if [ ! -f "$module/index.mjs" ]; then
    npm install --prefix "$cache" --no-save --no-package-lock --no-audit --no-fund "playwright@$version"
fi

chrome=${WEB_SMOKE_CHROME:-}
if [ -z "$chrome" ] && [ "$(uname -s)" = Darwin ]; then
    chrome='/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'
    if [ ! -x "$chrome" ]; then
        chrome=''
    fi
fi
if [ -z "$chrome" ]; then
    chrome=$(command -v google-chrome || command -v chromium || command -v chromium-browser || true)
fi
if [ -z "$chrome" ]; then
    node "$module/cli.js" install chromium --only-shell
elif [ ! -x "$chrome" ]; then
    printf 'Web smoke: Chrome executable is unavailable at %s\n' "$chrome" >&2
    exit 2
fi

exec node "$scripts/web-smoke.mjs" "$build" "$module/index.mjs" "$chrome"
