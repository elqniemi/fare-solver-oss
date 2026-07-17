# Embedded IANA timezone data

`tzdata2024a.bin` and `tzdata2026a.bin` are committed transition packs generated from the
corresponding official IANA releases. Runtime code uses `include_bytes!`; it never reads the OS
timezone database or performs I/O.

The exact supported horizon is `[1900-01-01T00:00:00Z, 2101-01-01T00:00:00Z)`. Queries outside
that interval fail with `TzdbHorizonExceeded`. Every zone and backward-compatibility link emitted
by IANA `zic` from `africa`, `antarctica`, `asia`, `australasia`, `europe`, `northamerica`,
`southamerica`, `etcetera`, and `backward` is included.

Pinned source archives:

- [`tzdata2024a`](https://data.iana.org/time-zones/releases/tzdata2024a.tar.gz), committed as
  `sources/tzdata2024a.tar.gz` — SHA-256
  `0d0434459acbd2059a7a8da1f3304a84a86591f6ed69c6248fffa502b6edffe3`
- [`tzdata2026a`](https://data.iana.org/time-zones/releases/tzdata2026a.tar.gz), committed as
  `sources/tzdata2026a.tar.gz` — SHA-256
  `77b541725937bb53bd92bd484c0b43bec8545e2d3431ee01f04ef8f2203ba2b7`

Generated packs:

- `tzdata2024a.bin` — SHA-256
  `75e9963e7d831c790e2c615f660db9e49b0351375495c5b6a059672006b9bdb4`
- `tzdata2026a.bin` — SHA-256
  `fd89045f5451484ca997c134c9ebb6f1d2bf3ce7e3c026751556d97a247e8b4f`

Regenerate with Python 3.12+ and an IANA-compatible `zic`:

```sh
python3 crates/timebase/tzdb/generate.py
```

The source archives' `LICENSE` file is reproduced as `LICENSE-IANA`.
