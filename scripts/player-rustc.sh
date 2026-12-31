#!/bin/bash
# Cargo includes host-specific inputs in its crate disambiguator. Use one
# stable namespace only for the single-version workspace crates in the
# isolated Thumb player build. Keep Cargo's cache filenames unchanged.
set -eu
args=("$@")
target=
crate=
metadata=
for ((i=1; i<$#; i++)); do
    case "${args[i]}" in
        --target) target=${args[i+1]} ;;
        --crate-name) crate=${args[i+1]} ;;
        -C) if [[ ${args[i+1]} == metadata=* ]]; then metadata=$((i+1)); fi ;;
    esac
done
if [[ $target == thumbv7m-none-eabi ]]; then
    case "$crate" in
        opendac|opendac_board|opendac_peq_kernel|player)
            if [[ -z $metadata ]]; then
                echo "Missing Cargo metadata for $crate. Check the pinned Rust version." >&2
                exit 1
            fi
            args[metadata]=metadata=opendac-player
            ;;
    esac
fi
exec "${args[@]}"
