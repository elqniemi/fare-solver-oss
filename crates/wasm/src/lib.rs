//! WebAssembly boundary for the pure fare-solver engine.

#![deny(unsafe_code)]

/// Packed `(major << 16) | minor` boundary ABI version.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn fare_solver_abi_version() -> i32 {
    i32::try_from((fare_solver_engine::ABI_MAJOR << 16) | fare_solver_engine::ABI_MINOR)
        .unwrap_or(-1)
}

#[cfg(target_arch = "wasm32")]
mod boundary {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::panic::{catch_unwind, AssertUnwindSafe};

    const INVALID_ARGUMENT: i32 = 1;
    const INVALID_PROTOBUF: i32 = 2;
    const INTERNAL: i32 = 15;
    const MAX_REQUEST_BYTES: usize = 64 * 1024 * 1024;

    std::thread_local! {
        static ALLOCATIONS: RefCell<BTreeMap<usize, Box<[u8]>>> =
            const { RefCell::new(BTreeMap::new()) };
    }

    /// Allocate an exact zero-filled caller buffer in linear memory.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn fare_solver_alloc(length: i32) -> i32 {
        let Ok(length) = usize::try_from(length) else {
            return 0;
        };
        if length == 0 || length > MAX_REQUEST_BYTES {
            return 0;
        }
        allocate(vec![0_u8; length].into_boxed_slice()).map_or(0, pointer_to_i32)
    }

    /// Execute one protobuf request and write `(response_ptr, response_len)` to `result_ptr`.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn fare_solver_solve(
        request_ptr: i32,
        request_len: i32,
        result_ptr: i32,
    ) -> i32 {
        catch_unwind(AssertUnwindSafe(|| {
            solve(request_ptr, request_len, result_ptr)
        }))
        .unwrap_or(INTERNAL)
    }

    fn solve(request_ptr: i32, request_len: i32, result_ptr: i32) -> i32 {
        let Some(request_start) = pointer_from_i32(request_ptr) else {
            return INVALID_ARGUMENT;
        };
        let Some(result_start) = pointer_from_i32(result_ptr) else {
            return INVALID_ARGUMENT;
        };
        let Ok(request_len) = usize::try_from(request_len) else {
            return INVALID_ARGUMENT;
        };
        if request_len == 0 || request_len > MAX_REQUEST_BYTES || request_start == result_start {
            return INVALID_ARGUMENT;
        }
        let Some(request) = ALLOCATIONS.with(|allocations| {
            let mut allocations = allocations.borrow_mut();
            let valid_request = allocations
                .get(&request_start)
                .is_some_and(|allocation| allocation.len() == request_len);
            let Some(result) = allocations.get_mut(&result_start) else {
                return None;
            };
            if !valid_request || result.len() != 8 {
                return None;
            }
            result.fill(0);
            allocations
                .get(&request_start)
                .map(|allocation| allocation.to_vec())
        }) else {
            return INVALID_ARGUMENT;
        };
        let result = fare_solver_engine::solve_protobuf(&request);
        let response = match result {
            Ok(response) => response,
            Err(fare_solver_engine::BoundaryError::InvalidProtobuf(_)) => return INVALID_PROTOBUF,
            Err(fare_solver_engine::BoundaryError::Serialization(_)) => return INTERNAL,
        };
        let length = response.len();
        let Some(pointer) = allocate(response.into_boxed_slice()) else {
            return INTERNAL;
        };
        let (Ok(pointer), Ok(length)) = (u32::try_from(pointer), u32::try_from(length)) else {
            release(pointer, length);
            return INTERNAL;
        };
        let written = ALLOCATIONS.with(|allocations| {
            let mut allocations = allocations.borrow_mut();
            let Some(result) = allocations.get_mut(&result_start) else {
                return false;
            };
            result[..4].copy_from_slice(&pointer.to_le_bytes());
            result[4..].copy_from_slice(&length.to_le_bytes());
            true
        });
        if !written {
            release(
                usize::try_from(pointer).unwrap_or(0),
                usize::try_from(length).unwrap_or(0),
            );
            return INTERNAL;
        }
        0
    }

    /// Release an exact allocation returned by `fare_solver_alloc` or `fare_solver_solve`.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn fare_solver_buffer_free(pointer: i32, length: i32) {
        let Some(pointer) = pointer_from_i32(pointer) else {
            return;
        };
        let Ok(length) = usize::try_from(length) else {
            return;
        };
        release(pointer, length);
    }

    fn allocate(mut allocation: Box<[u8]>) -> Option<usize> {
        let pointer = allocation.as_mut_ptr() as usize;
        u32::try_from(pointer).ok()?;
        ALLOCATIONS.with(|allocations| {
            allocations.borrow_mut().insert(pointer, allocation);
        });
        Some(pointer)
    }

    fn release(pointer: usize, length: usize) {
        ALLOCATIONS.with(|allocations| {
            let mut allocations = allocations.borrow_mut();
            if allocations
                .get(&pointer)
                .is_some_and(|allocation| allocation.len() == length)
            {
                allocations.remove(&pointer);
            }
        });
    }

    fn pointer_from_i32(pointer: i32) -> Option<usize> {
        let pointer = u32::from_ne_bytes(pointer.to_ne_bytes());
        (pointer != 0).then(|| usize::try_from(pointer).unwrap_or(0))
    }

    fn pointer_to_i32(pointer: usize) -> i32 {
        u32::try_from(pointer)
            .map(|pointer| i32::from_ne_bytes(pointer.to_ne_bytes()))
            .unwrap_or(0)
    }
}

/// Return the engine's semantic version.
#[must_use]
pub fn engine_version() -> &'static str {
    fare_solver_engine::engine_version()
}

#[cfg(feature = "conformance")]
mod conformance {
    use std::cell::RefCell;

    use fare_solver_conformance::{embedded_cases, EmbeddedCase};

    std::thread_local! {
        static OUTPUTS: RefCell<Vec<Option<Vec<u8>>>> =
            RefCell::new(vec![None; embedded_cases().len()]);
    }

    fn case(index: i32) -> Option<&'static EmbeddedCase> {
        usize::try_from(index)
            .ok()
            .and_then(|index| embedded_cases().get(index))
    }

    fn with_output<T>(index: i32, action: impl FnOnce(&[u8]) -> T) -> Option<T> {
        let index = usize::try_from(index).ok()?;
        let case = embedded_cases().get(index)?;
        OUTPUTS.with(|outputs| {
            let mut outputs = outputs.borrow_mut();
            if outputs[index].is_none() {
                outputs[index] = fare_solver_engine::solve_conformance_json(
                    case.policy_json,
                    case.compiled_ir,
                    case.events_json,
                    case.evaluation_time,
                )
                .ok();
            }
            outputs[index].as_deref().map(action)
        })
    }

    fn byte_at(bytes: &[u8], offset: i32) -> i32 {
        usize::try_from(offset)
            .ok()
            .and_then(|offset| bytes.get(offset))
            .map_or(-1, |byte| i32::from(*byte))
    }

    /// Number of cases embedded in the conformance-only Wasm build.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn fare_solver_conformance_case_count() -> i32 {
        i32::try_from(embedded_cases().len()).unwrap_or(-1)
    }

    /// UTF-8 byte length of a case identity, or `-1` for an invalid index.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn fare_solver_conformance_case_name_len(index: i32) -> i32 {
        case(index).map_or(-1, |case| i32::try_from(case.identity.len()).unwrap_or(-1))
    }

    /// One UTF-8 byte of a case identity, or `-1` for an invalid index or offset.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn fare_solver_conformance_case_name_byte(index: i32, offset: i32) -> i32 {
        case(index).map_or(-1, |case| byte_at(case.identity.as_bytes(), offset))
    }

    /// Canonical Decision byte length, or `-1` for an invalid case index.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn fare_solver_conformance_output_len(index: i32) -> i32 {
        with_output(index, |output| i32::try_from(output.len()).unwrap_or(-1)).unwrap_or(-1)
    }

    /// One canonical Decision byte, or `-1` for an invalid index or offset.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn fare_solver_conformance_output_byte(index: i32, offset: i32) -> i32 {
        let value = with_output(index, |output| byte_at(output, offset)).unwrap_or(-1);
        if cfg!(feature = "conformance-divergent") && index == 0 && offset == 0 && value >= 0 {
            value ^ 1
        } else {
            value
        }
    }
}
