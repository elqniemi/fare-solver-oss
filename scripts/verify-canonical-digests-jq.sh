#!/usr/bin/env bash
set -euo pipefail

repository_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
fixture_root="$repository_root/spec/fixtures/canonical-json"
expected="$fixture_root/expected-digests.json"

hash_json() {
  local source="$1"
  local canonical
  canonical="$(jq -cS . "$source")"
  printf '%s' "$canonical" | sha256sum | cut -d ' ' -f 1
}

hash_bytes() {
  sha256sum "$1" | cut -d ' ' -f 1
}

assert_digest() {
  local label="$1"
  local actual="$2"
  local expected_digest="$3"
  if [[ "sha256:$actual" != "$expected_digest" ]]; then
    printf '%s\n' "$label: expected $expected_digest, got sha256:$actual" >&2
    exit 1
  fi
}

policy_source="$(jq -r '.authored_policy.source' "$expected")"
policy_equivalent="$(jq -r '.authored_policy.equivalent_source' "$expected")"
policy_expected="$(jq -r '.authored_policy.digest' "$expected")"
policy_actual="$(hash_json "$fixture_root/$policy_source")"
equivalent_actual="$(hash_json "$fixture_root/$policy_equivalent")"
assert_digest "authored policy" "$policy_actual" "$policy_expected"
assert_digest "reformatted policy" "$equivalent_actual" "$policy_expected"

ir_source="$(jq -r '.compiled_ir.source' "$expected")"
ir_expected="$(jq -r '.compiled_ir.digest' "$expected")"
assert_digest "compiled IR" "$(hash_bytes "$fixture_root/$ir_source")" "$ir_expected"

epoch_source="$(jq -r '.price_epoch.source' "$expected")"
epoch_expected="$(jq -r '.price_epoch.digest' "$expected")"
assert_digest "price epoch" "$(hash_json "$fixture_root/$epoch_source")" "$epoch_expected"

printf '%s\n' "jq canonical digests: policy formatting invariant; policy, IR, and epoch fixtures match"

