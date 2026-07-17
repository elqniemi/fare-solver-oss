#!/bin/sh
set -eu

fixture_dir=$(mktemp -d)
trap 'rm -rf "$fixture_dir"' EXIT HUP INT TERM
mkdir -p "$fixture_dir/crates"
for crate in money timebase windows caps policy-core solver explanation; do
    mkdir -p "$fixture_dir/crates/$crate"
    cp "crates/$crate/Cargo.toml" "$fixture_dir/crates/$crate/Cargo.toml"
done

printf '\nforbidden = { package = "transit-model", path = "../transit-model" }\n' \
    >> "$fixture_dir/crates/money/Cargo.toml"

if ./scripts/check-kernel-deps.sh "$fixture_dir" >/dev/null 2>&1; then
    echo "dependency-direction lint accepted a forbidden dependency" >&2
    exit 1
fi

