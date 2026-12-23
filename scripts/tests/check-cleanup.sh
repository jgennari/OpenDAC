#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
guard="$PWD/scripts/check-cleanup.sh"

repo=$(mktemp -d)
trap 'rm -rf "$repo"' EXIT
trap 'exit 1' HUP INT TERM
cd "$repo"
git init --quiet
mkdir -p scripts .github/workflows docs board/vendor tests/fixtures sim/src/nano
cp "$guard" scripts/check-cleanup.sh

cat > scripts/safe.sh <<'SAFE'
#!/bin/sh
# An archived example imported from Python.
cargo run -p opendac-board --bin player
printf '%s\n' 'Player menu: 192 kbps, EchoLab Live'
SAFE
cat > .github/workflows/safe.yml <<'YAML'
timeout-minutes: 15
run: |
  # Former check used .size == 155648.
  jq -e --argjson size "$EXPECTED_PLAYER_SIZE" '.size == $size' latest.json
YAML
cat > sim/src/nano/image.rs <<'RUST'
const USB: &str = "EchoLab Nano SD Reader";
let error = parse("menu184-native").unwrap_err(); // cleanup-guard: allow legacy rejection fixture
let old = parse("EchoLab menu152-player").unwrap_err(); // cleanup-guard: allow legacy rejection fixture
let limit = LEGACY_LIMITS["menu184-native"]; // cleanup-guard: allow legacy reader
RUST
touch docs/archive.py board/vendor/helper.py tests/fixtures/replay.py
git add .
printf 'python3 -c "pass"\n' > scripts/untracked.sh
./scripts/check-cleanup.sh

# Change a tracked working copy without staging its new content.
cat >> scripts/safe.sh <<'BAD'
python3 -c 'print("inline")'
python <<'PY'
pass
PY
pip install pyelftools
cargo build -p echolab
./scripts/live-size.sh
cargo build --bin menu
OPENDAC_VIRTUAL_NANO_IRQ=1 cargo build
BAD
cat > .github/workflows/regression.yml <<'YAML'
uses: actions/setup-python@v6
shell: python
python-version: '3.12'
package-ecosystem: pip
env:
  ECHOLAB_FIRMWARE_DIR: target
  PROFILE: menu184-native
run: |
  cargo build --features live-player
  cargo run -p opendac-xtask -- live-package
YAML
cat > .github/workflows/player-size.yaml <<'YAML'
run: |
  jq -e '.size == 155648' latest.json
  jq -e '229376 != .size' latest.json
YAML
printf '#!/usr/bin/env -S python -u\n' > 'scripts/extensionless helper'
printf 'use echolab_board::codec;\n#[cfg(phase5_codec)]\n' > scripts/phase5_codec.rs
printf 'Command::new("python");\n' > scripts/process.rs
printf '#[cfg(virtual_nano_irq)]\nlet _ = Target::Virtual;\nwasm.virtual_player_rx_bytes();\nlet _ = "menu152";\n' > scripts/unified.rs
touch pyproject.toml scripts/replay.py
git add .github 'scripts/extensionless helper' scripts/phase5_codec.rs scripts/process.rs scripts/unified.rs pyproject.toml scripts/replay.py

if result=$(./scripts/check-cleanup.sh); then
    printf '%s\n' "Expected the guard to reject the regression fixtures" >&2
    exit 1
fi
for expected in \
    'scripts/safe.sh:5: Python execution or dependency' \
    'scripts/safe.sh:6: Python execution or dependency' \
    'scripts/safe.sh:9: Python execution or dependency' \
    'scripts/safe.sh:10: obsolete EchoLab package or environment name' \
    'scripts/safe.sh:11: obsolete player build or packaging name' \
    'scripts/safe.sh:12: obsolete menu binary' \
    'scripts/safe.sh:13: obsolete virtual-only firmware flag' \
    '.github/workflows/regression.yml:1: Python execution or dependency' \
    '.github/workflows/regression.yml:2: Python execution or dependency' \
    '.github/workflows/regression.yml:3: Python execution or dependency' \
    '.github/workflows/regression.yml:4: Python execution or dependency' \
    '.github/workflows/regression.yml:6: obsolete EchoLab package or environment name' \
    '.github/workflows/regression.yml:7: obsolete player profile' \
    '.github/workflows/regression.yml:9: obsolete player build or packaging name' \
    '.github/workflows/regression.yml:10: obsolete player build or packaging name' \
    '.github/workflows/player-size.yaml:2: hard-coded workflow player size' \
    '.github/workflows/player-size.yaml:2: obsolete 152 KiB firmware reference' \
    '.github/workflows/player-size.yaml:3: hard-coded workflow player size' \
    'scripts/extensionless helper:1: Python execution or dependency' \
    'scripts/phase5_codec.rs:1: obsolete phase5 name' \
    'scripts/phase5_codec.rs:1: obsolete EchoLab package or environment name' \
    'scripts/phase5_codec.rs:2: obsolete phase5 name' \
    'scripts/process.rs:1: Python execution or dependency' \
    'scripts/unified.rs:1: obsolete virtual-only firmware flag' \
    'scripts/unified.rs:2: obsolete dual-target player API' \
    'scripts/unified.rs:3: obsolete dual-target player API' \
    'scripts/unified.rs:4: obsolete 152 KiB firmware reference' \
    'pyproject.toml:1: Python source or dependency file' \
    'scripts/replay.py:1: Python source or dependency file'
do
    if ! printf '%s\n' "$result" | grep -Fq "$expected"; then
        printf 'Missing diagnostic %s\n%s\n' "$expected" "$result" >&2
        exit 1
    fi
done
