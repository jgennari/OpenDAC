#!/bin/sh
# Check the working copies of tracked files using only Git and host utilities.
set -eu
cd "$(dirname "$0")/.."

paths=$(mktemp)
trap 'rm -f "$paths"' EXIT
trap 'exit 1' HUP INT TERM
git ls-files --cached --deduplicate -z > "$paths"

# Arguments are NUL-delimited so spaces, quotes and newlines in paths survive.
LC_ALL=C xargs -0 awk '
function report(path, number, reason) {
    printf "%s:%d: %s\n", path, number, reason
    failed = 1
}

function comment(line) {
    return line ~ /^[[:space:]]*(\/\/|#[^\[!]|#[[:space:]]*$)/
}

function python_path(p) {
    return p ~ /\.(py|pyi|pyw|pyz|pyc|whl)$/ ||
           p ~ /(^|\/)(pyproject\.toml|Pipfile(\.lock)?|poetry\.lock|uv\.lock|tox\.ini|\.python-version|requirements([.-][^\/]*)?\.txt)$/
}

function obsolete(p, line) {
    if (line ~ /(^|[^[:alnum:]_])(menu64|menu96-flac|menu152-player|menu184-native|menu192-native)([^[:alnum:]_]|$)/ ||
        line ~ /--profile[=[:space:]]+["\047]?menu([^[:alnum:]_-]|$)/)
        return "obsolete player profile"
    if (line ~ /(^|[^[:alnum:]_])(opendac_virtual_nano_irq|virtual_nano_irq)([^[:alnum:]_]|$)/)
        return "obsolete virtual-only firmware flag"
    if (line ~ /(^|[^[:alnum:]_])(target::virtual|virtual_player_rx_bytes)([^[:alnum:]_]|$)/)
        return "obsolete dual-target player API"
    if (line ~ /(^|[^[:alnum:]_])(menu152|152[[:space:]_-]*kib|155648|155_648)([^[:alnum:]_]|$)/)
        return "obsolete 152 KiB firmware reference"
    if (line ~ /(^|[^[:alnum:]_])(live[-_]player|live-size\.sh|live[-_]package)([^[:alnum:]_]|$)/ ||
        line ~ /(^|[^[:alnum:]_])cargo_feature_live_player([^[:alnum:]_]|$)/)
        return "obsolete player build or packaging name"
    if (line ~ /(^|[^[:alnum:]])phase[-_]?5([^[:alnum:]]|$)/)
        return "obsolete phase5 name"
    if (line ~ /(^|[^[:alnum:]_])(echolab_[[:alnum:]_]+|echolab[-_](board|sim|xtask)(_bg)?)([^[:alnum:]_]|$)/ ||
        line ~ /(^|[^[:alnum:]_])cargo_bin_exe_echolab([-_](board|sim|xtask))?([^[:alnum:]_]|$)/ ||
        line ~ /(^|[^[:alnum:]_])echolab::|profile\.release\.package\.echolab([^[:alnum:]_]|$)/ ||
        line ~ /(^|[[:space:]])(-p[[:space:]]+|--package[=[:space:]]+)["\047]?echolab([^[:alnum:]_-]|$)/ ||
        (p ~ /(^|\/)Cargo\.(toml|lock)$/ && line ~ /(^[[:space:]]*echolab[[:space:]]*=|name[[:space:]]*=[[:space:]]*"echolab"|^[[:space:]]*"echolab",)/))
        return "obsolete EchoLab package or environment name"
    if (line ~ /(^|\/)(src\/bin|debug|release)\/menu([^[:alnum:]_-]|$)/ ||
        line ~ /--bin[=[:space:]]+["\047]?menu([^[:alnum:]_-]|$)|link-arg-bin=menu=|cargo_bin_exe_menu([^[:alnum:]_]|$)/ ||
        (p ~ /(^|\/)Cargo\.toml$/ && line ~ /^[[:space:]]*name[[:space:]]*=[[:space:]]*"menu"/))
        return "obsolete menu binary"
    return ""
}

function python(line, p, number) {
    return (number == 1 && line ~ /^#!/ && line ~ /(^|[\/[:space:]])(python[0-9.]*|pypy[0-9.]*)($|[[:space:]])/) ||
           line ~ /(^|[^[:alnum:]_])(actions\/setup-python|python[23][0-9.]*|pypy[23]?|run_python|pyelftools)([^[:alnum:]_]|$)/ ||
           line ~ /(^|[;&|(`]|run:|(^|[[:space:]])(exec|env|sudo|time)[[:space:]]+)[[:space:]]*(python|pip[0-9.]*)[[:space:]]+[-<[:alnum:]\/]/ ||
           line ~ /["\047](python|pypy|pip[0-9.]*)(\.exe)?["\047]|\/(python|pypy|pip[0-9.]*)(\.exe)?([[:space:]\047"]|$)/ ||
           line ~ /(^|[[:space:]])(shell|language):[[:space:]]*["\047]?python([[:space:]\047"]|$)/ ||
           line ~ /(^|[[:space:]])(python-version:|package-ecosystem:[[:space:]]*["\047]?pip["\047]?([[:space:]]|$))/ ||
           line ~ /\/(python|pypy)(\.exe)?[[:space:]]+[-<[:alnum:]]/ ||
           line ~ /command[[:space:]]+-v[[:space:]]+["\047]?python([^[:alnum:]_]|$)|\$[{]?PYTHON([}:[:space:]"\047]|$)/ ||
           line ~ /(^|[^[:alnum:]_])[[:alnum:]_\/.-]+\.(pyw?|pyz)([^[:alnum:]_.-]|$)/ ||
           (p == ".gitignore" && line ~ /__pycache__|\.py[co]([[:space:]]|$)/)
}

BEGIN {
    for (arg = 1; arg < ARGC; arg++) {
        path = ARGV[arg]
        if (path ~ /(^|\/)(docs|vendor|fixtures|testdata|archive)(\/|$)|\.md$/ ||
            path ~ /^scripts\/(tests\/)?check-cleanup\.sh$/)
            continue

        if (python_path(path)) {
            report(path, 1, "Python source or dependency file")
        } else if ((reason = obsolete(path, path)) != "" ||
                   path ~ /(^|\/)board\/src\/bin\/menu(\/|\.rs$)/) {
            report(path, 1, reason == "" ? "obsolete menu binary path" : reason)
        }

        if (path !~ /\.(rs|sh|mjs|cjs|js|ts|jsonc?|toml|ya?ml|html|css|lock|ld|[sS]|[ch](pp)?)$/ &&
            path !~ /(^|\/)(\.gitignore|[^\/.]+)$/ &&
            path !~ /^(scripts|\.github)\//)
            continue

        file = "./" path
        number = 0
        while ((getline line < file) > 0) {
            number++
            if (comment(line))
                continue
            if (line ~ /py|pip|PYTHON/ && python(line, path, number))
                report(path, number, "Python execution or dependency")

            # Release manifests must use the size exported by the staging job.
            if (path ~ /^\.github\/workflows\/.*\.ya?ml$/ &&
                (line ~ /\.size[[:space:]]*(==|!=|[<>]=?)[[:space:]]*["\047]?[0-9]/ ||
                 line ~ /(^|[^[:alnum:]_$])[0-9]+["\047]?[[:space:]]*(==|!=|[<>]=?)[[:space:]]*\.size([^[:alnum:]_]|$)/))
                report(path, number, "hard-coded workflow player size")

            if (line ~ /(\/\/|#) cleanup-guard: allow (legacy reader|legacy rejection fixture)[[:space:]]*$/)
                continue

            line = tolower(line)
            if (line ~ /menu|echolab|phase|live[-_]|virtual|target::|152|155/ && (reason = obsolete(path, line)) != "")
                report(path, number, reason)
        }
        close(file)
    }
    exit failed
}
' < "$paths"
