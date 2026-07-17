#!/bin/sh
set -eu

repo_root=${1:-.}
kernel_crates="money timebase windows caps policy-core solver explanation"
for crate in $kernel_crates; do
    manifest="$repo_root/crates/$crate/Cargo.toml"
    if grep -En '(path|package)[[:space:]]*=.*(transit-|/ffi|/wasm|/cli|bindings/)' "$manifest"; then
        echo "forbidden dependency from kernel crate $crate" >&2
        exit 1
    fi
done

