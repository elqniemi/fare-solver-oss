#!/bin/sh
set -eu

case_dir="${1:-conformance/CF-SYS-HSL/ab-transfer}"
cargo run --quiet --locked -p fare-solver-cli -- \
  solve "$case_dir/policy.json" "$case_dir/events.json" \
  --at "2026-06-10T09:00:00+03:00"
