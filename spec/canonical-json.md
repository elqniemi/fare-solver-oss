# Canonical JSON and content digests v1

**Status:** normative. This profile is based on [RFC 8785, JSON Canonicalization Scheme
(JCS)](https://www.rfc-editor.org/rfc/rfc8785.html). It defines the exact bytes used for authored
policy, price-epoch content, decision, and other JSON content digests.

## Fare Solver JCS profile

An input is canonicalizable only after its governing schema and semantic checks pass. The
canonicalizer MUST then apply RFC 8785 with these additional restrictions:

1. Input is UTF-8 I-JSON. Duplicate object names, byte-order marks, invalid Unicode, and lone
   surrogates are errors. Unicode strings are preserved exactly; normalization is forbidden.
2. JSON floating-point numbers are forbidden. JSON integers MUST be in the inclusive range
   `[-9007199254740991, 9007199254740991]`. Larger exact values use schema-declared strings or
   byte fields. Money remains integer minor units and explicit currency.
3. Object names are sorted recursively by their raw UTF-16 code units, as RFC 8785 requires.
   Array order is preserved. Contracts that treat an array as a set require the producer to sort
   and deduplicate it before canonicalization.
4. Strings, integers, `true`, `false`, and `null` use RFC 8785 primitive serialization. No
   whitespace or trailing newline is emitted. The result is encoded as UTF-8.

Canonicalization failure is a typed validation error. Implementations MUST NOT hash the original
source text, silently coerce a number, normalize a string, keep one of several duplicate names, or
fall back to another serializer.

YAML policy input is first decoded into the JSON data model defined by `policy.schema.json`.
Mapping keys must be strings; aliases are expanded; YAML timestamps and non-integer numeric forms
are rejected rather than implicitly typed. The resulting data model is canonicalized, so comments,
indentation, mapping order, and harmless YAML quoting do not affect the authored-policy digest.

## Digest algorithms

All v1 digests use SHA-256. The textual form is `sha256:` followed by exactly 64 lowercase
hexadecimal digits. The `sha256:` label is not part of the hash input.

| Digest | Exact hash input |
|---|---|
| `authored_policy_digest` | Fare Solver JCS bytes of the complete authored policy object after schema validation, before compilation. |
| `compiled_ir_digest` | Exact deterministic compiled-IR bytes, with no JSON conversion or newline rewriting. |
| `price_epoch_digest` | Fare Solver JCS bytes of the epoch's signed `content` object. Signature envelope fields and a redundant published digest field are excluded. SPEC-06 defines that envelope and signature. |
| `engine_artifact` | Exact released Wasm artifact bytes. |
| expected decision digest | Fare Solver JCS bytes of the hand-authored `expected-decision.json` object in a conformance case. |

The policy and IR digests are independent and both appear in every Decision. The compiler cannot
replace the authored-policy digest with the IR digest even when two authored packages compile to
identical IR. A Decision lists the distinct price-epoch content digests actually read by the solve
in ascending digest-byte order.

For a price-epoch envelope shaped as below, only the value of `content` is canonicalized and
hashed. This prevents the signature from recursively changing the addressed content.

```json
{
  "content": { "schema_version": "1", "epoch_id": "epoch_test_1", "prices": [] },
  "digest": "sha256:...",
  "signatures": []
}
```

## Verification fixtures

`fixtures/canonical-json/expected-digests.json` pins an authored policy, a differently formatted
copy of the same policy, compiled-IR bytes, and price-epoch content. Two implementations reproduce
them in CI:

```text
python scripts/verify-canonical-digests.py
scripts/verify-canonical-digests-jq.sh
```

The Python verifier implements this profile directly and has no engine dependency. The jq verifier
is a deliberately independent reproduction for these fixtures; their keys are ASCII and their
numbers are safe integers, for which `jq -cS` emits the same JCS bytes. General implementations
must use UTF-16 property ordering and all validation rules above rather than treating `jq -S` as a
complete RFC 8785 implementation.

