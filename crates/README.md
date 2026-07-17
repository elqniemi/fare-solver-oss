# Crate boundaries

The workspace separates a domain-neutral kernel from the transit vertical and all external
boundaries. Library crates are pure: they accept every source of variability as input and do not
read the network, filesystem, wall clock, random source, or process environment.

| Layer | Crates | Taxonomy responsibility |
|---|---|---|
| Value kernel | `money`, `timebase`, `windows` | P-01…P-21 value arithmetic; W-01…W-12 boundaries |
| Optimization kernel | `caps`, `policy-core`, `solver`, `explanation` | C-01…C-10, G-01…G-04 |
| Transit vertical | `transit-model`, `transit-policy`, `transit-journey` | P-01…P-21, J-01…J-07 |
| Assembly | `engine` | Pure request-to-response pipeline |
| Boundaries | `ffi`, `wasm`, `cli`, `conformance`, `bindings/python` | Serialization and host integration only |

Kernel dependencies point only toward lower-level kernel crates. The transit vertical may consume
kernel crates. The engine assembles both layers, and host boundaries depend on the engine. Fare
semantics never live in a boundary crate.

Unsafe code is forbidden throughout the workspace except at the C FFI and PyO3 boundaries. Every
unsafe block at either boundary requires a local safety argument and an inventory entry.

