#!/bin/sh
set -eu

for crate in money windows caps solver; do
    if grep -REn --include='*.rs' '\b(f32|f64)\b' "crates/$crate/src"; then
        echo "floating-point type found in money-sensitive crate $crate" >&2
        exit 1
    fi
done

