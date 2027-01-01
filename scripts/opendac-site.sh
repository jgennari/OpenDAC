#!/usr/bin/env bash
# Build and verify a public bundle. Network publication requires explicit deploy.
set -euo pipefail
cd "$(dirname "$0")/.."
case "${1:-check}" in
    check|deploy) ;;
    *) echo 'Usage: scripts/opendac-site.sh [check|deploy]' >&2; exit 2 ;;
esac
cargo run --offline --locked --quiet -p opendac-xtask -- third-party-notices --check
RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }--remap-path-prefix=$HOME=/build" ./scripts/web.sh
# Never upload the general Cargo target or stale files left by a local server.
public=target/opendac-public
stage=$(mktemp -d target/opendac-stage.XXXXXX)
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/pkg"
cp target/web/{index.html,style.css,app.js,installer.js,rockusb.js,slots.js,nano-worker.js,THIRD_PARTY_NOTICES.txt,LIBERATION-FONTS-LICENSE.txt} "$stage/"
cp target/web/pkg/{opendac_sim.js,opendac_sim_bg.wasm} "$stage/pkg/"
cp sim/web/_headers "$stage/"
if LC_ALL=C grep -rFql "$HOME/" "$stage"; then
    echo 'Local home path in public assets' >&2; exit 1
fi
./scripts/web-smoke.sh "$stage"
rm -rf "$public"
mv "$stage" "$public"
if [[ ${1:-check} == deploy ]]; then
    wrangler deploy --config wrangler.jsonc
else
    wrangler deploy --dry-run --config wrangler.jsonc
fi
