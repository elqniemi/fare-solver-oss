# Unsafe inventory

Unsafe code is confined to `src/lib.rs`, where the C ABI necessarily crosses raw-pointer and
allocator ownership boundaries.

| Site | Invariant |
|---|---|
| `fare_solver_solve`: initialize output | The caller supplies one writable output structure. |
| `fare_solver_solve`: input slice | The caller supplies a stable, readable, non-overlapping input range for the call. |
| `fare_solver_solve`: transfer output | A boxed slice is leaked exactly once and its unchanged pointer and length are returned together. |
| `fare_solver_buffer_free`: read/reset | The caller supplies one writable buffer structure returned by this library. |
| `fare_solver_buffer_free`: reconstruct box | The pointer and length are the unchanged allocation returned by `fare_solver_solve` and are freed exactly once. |

Every public unsafe function documents the caller contract. `fare_solver_solve` contains engine
panics and returns error code 15, so no Rust unwind crosses into C.
