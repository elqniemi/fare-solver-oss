//! WebAssembly boundary for the pure fare-solver engine.

#![forbid(unsafe_code)]

/// Return the engine's semantic version.
#[must_use]
pub fn engine_version() -> &'static str {
    fare_solver_engine::engine_version()
}

#[cfg(feature = "conformance-stub")]
mod conformance_stub {
    use fare_solver_conformance::fixture_backed_stub_cases;
    use wasm_bindgen::prelude::wasm_bindgen;

    fn case(index: i32) -> Option<&'static fare_solver_conformance::StubCase> {
        usize::try_from(index)
            .ok()
            .and_then(|index| fixture_backed_stub_cases().get(index))
    }

    fn byte_at(bytes: &[u8], offset: i32) -> i32 {
        usize::try_from(offset)
            .ok()
            .and_then(|offset| bytes.get(offset))
            .map_or(-1, |byte| i32::from(*byte))
    }

    /// Number of cases embedded in the conformance-only Wasm build.
    #[wasm_bindgen]
    pub extern "C" fn fare_solver_conformance_case_count() -> i32 {
        i32::try_from(fixture_backed_stub_cases().len()).unwrap_or(-1)
    }

    /// UTF-8 byte length of a case identity, or `-1` for an invalid index.
    #[wasm_bindgen]
    pub extern "C" fn fare_solver_conformance_case_name_len(index: i32) -> i32 {
        case(index).map_or(-1, |case| i32::try_from(case.identity.len()).unwrap_or(-1))
    }

    /// One UTF-8 byte of a case identity, or `-1` for an invalid index or offset.
    #[wasm_bindgen]
    pub extern "C" fn fare_solver_conformance_case_name_byte(index: i32, offset: i32) -> i32 {
        case(index).map_or(-1, |case| byte_at(case.identity.as_bytes(), offset))
    }

    /// Canonical Decision byte length, or `-1` for an invalid case index.
    #[wasm_bindgen]
    pub extern "C" fn fare_solver_conformance_output_len(index: i32) -> i32 {
        case(index).map_or(-1, |case| {
            i32::try_from(case.expected_decision.len()).unwrap_or(-1)
        })
    }

    /// One canonical Decision byte, or `-1` for an invalid index or offset.
    #[wasm_bindgen]
    pub extern "C" fn fare_solver_conformance_output_byte(index: i32, offset: i32) -> i32 {
        let value = case(index).map_or(-1, |case| byte_at(case.expected_decision, offset));
        if cfg!(feature = "conformance-divergent-stub") && index == 0 && offset == 0 && value >= 0 {
            value ^ 1
        } else {
            value
        }
    }
}
