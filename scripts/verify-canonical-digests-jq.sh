#!/usr/bin/env bash
set -euo pipefail

repository_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
fixture_root="$repository_root/spec/fixtures/canonical-json"

jq -er '
  ["authored policy", "json", .authored_policy.source, .authored_policy.digest],
  ["reformatted policy", "json", .authored_policy.equivalent_source, .authored_policy.digest],
  ["compiled IR", "binary", .compiled_ir.source, .compiled_ir.digest],
  ["price epoch", "json", .price_epoch.source, .price_epoch.digest]
  | @tsv
' "$fixture_root/expected-digests.json" |
while IFS=$'\t' read -r label format source expected; do
  if [[ "$format" == binary ]]; then
    checksum="$(sha256sum < "$fixture_root/$source")"
  else
    canonical="$(jq -cS . "$fixture_root/$source")"
    checksum="$(printf '%s' "$canonical" | sha256sum)"
  fi
  actual="sha256:${checksum%% *}"
  if [[ "$actual" != "$expected" ]]; then
    printf '%s\n' "$label: expected $expected, got $actual" >&2
    exit 1
  fi
done

printf '%s\n' "jq canonical digests: policy formatting invariant; policy, IR, and epoch fixtures match"
