# M1 compiler golden derivation

The authored digest is the independently pinned Fare Solver JCS digest in
`spec/fixtures/canonical-json/expected-digests.json`.

The executable object contains one flat schedule, one single product, and no windows, caps, or
transfers. Its certificate therefore has one schedule, one product, one maximum candidate, one
maximum ledger entry, and zero for every other count. The exact `FSIR`, zero, version-1 prefix plus
the hand-inspected canonical executable JSON is 744 bytes. `shasum -a 256` over those exact bytes
produces the recorded compiled-IR digest. The reformatted JSON and equivalent YAML sources decode
to the same authored data model and therefore must reproduce both digests and all IR bytes.
