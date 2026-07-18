#!/bin/sh
set -eu

for crate in money timebase windows caps policy-core solver explanation transit-model \
    transit-policy transit-journey engine conformance; do
    source_file="crates/$crate/src/lib.rs"
    if ! grep -Fq '#![forbid(unsafe_code)]' "$source_file"; then
        echo "missing unsafe-code prohibition in $source_file" >&2
        exit 1
    fi
done

if ! grep -Fq '#![deny(unsafe_code)]' crates/wasm/src/lib.rs; then
    echo "missing unsafe-code denial in crates/wasm/src/lib.rs" >&2
    exit 1
fi

if ! grep -Fq '#![forbid(unsafe_code)]' crates/cli/src/main.rs; then
    echo "missing unsafe-code prohibition in crates/cli/src/main.rs" >&2
    exit 1
fi

for crate in money timebase windows caps policy-core solver explanation; do
    source_file="crates/$crate/src/lib.rs"
    if ! grep -Eq '(P-|W-|C-|G-)[0-9*]' "$source_file"; then
        echo "missing taxonomy contract in $source_file" >&2
        exit 1
    fi
done
