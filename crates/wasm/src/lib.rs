//! WebAssembly boundary for the pure fare-solver engine.

#![allow(unsafe_code)]

/// Packed `(major << 16) | minor` boundary ABI version.
#[no_mangle]
pub extern "C" fn fare_solver_abi_version() -> i32 {
    i32::try_from((fare_solver_engine::ABI_MAJOR << 16) | fare_solver_engine::ABI_MINOR)
        .unwrap_or(-1)
}

#[cfg(target_arch = "wasm32")]
mod boundary {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::ptr;

    const INVALID_ARGUMENT: i32 = 1;
    const INVALID_PROTOBUF: i32 = 2;
    const INTERNAL: i32 = 15;
    const PAGE_BYTES: usize = 65_536;
    const MAX_REQUEST_BYTES: usize = 64 * 1024 * 1024;

    /// Allocate an exact zero-filled caller buffer in linear memory.
    #[no_mangle]
    pub extern "C" fn fare_solver_alloc(length: i32) -> i32 {
        let Ok(length) = usize::try_from(length) else {
            return 0;
        };
        if length == 0 || length > MAX_REQUEST_BYTES {
            return 0;
        }
        let allocation = vec![0_u8; length].into_boxed_slice();
        let pointer = Box::into_raw(allocation).cast::<u8>() as usize;
        i32::try_from(pointer).unwrap_or(0)
    }

    /// Execute one protobuf request and write `(response_ptr, response_len)` to `result_ptr`.
    #[no_mangle]
    pub extern "C" fn fare_solver_solve(
        request_ptr: i32,
        request_len: i32,
        result_ptr: i32,
    ) -> i32 {
        let Some((request_start, request_len, result_start)) =
            ranges(request_ptr, request_len, result_ptr)
        else {
            return INVALID_ARGUMENT;
        };
        // SAFETY: `ranges` proved the eight-byte result slot is in current linear memory.
        unsafe { ptr::write_bytes(result_start as *mut u8, 0, 8) };
        let result = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: `ranges` proved the complete immutable request range is in linear memory and
            // does not overlap the result slot.
            let request =
                unsafe { std::slice::from_raw_parts(request_start as *const u8, request_len) };
            fare_solver_engine::solve_protobuf(request)
        }));
        let response = match result {
            Ok(Ok(response)) => response,
            Ok(Err(fare_solver_engine::BoundaryError::InvalidProtobuf(_))) => {
                return INVALID_PROTOBUF
            }
            Ok(Err(fare_solver_engine::BoundaryError::Serialization(_))) | Err(_) => {
                return INTERNAL
            }
        };
        let response = response.into_boxed_slice();
        let length = response.len();
        let pointer = Box::into_raw(response).cast::<u8>() as usize;
        let (Ok(pointer_u32), Ok(length_u32)) = (u32::try_from(pointer), u32::try_from(length))
        else {
            return INTERNAL;
        };
        // SAFETY: The result slot is a validated eight-byte writable range. Little-endian byte
        // writes avoid alignment requirements, and ownership of the response transfers to host.
        unsafe {
            ptr::copy_nonoverlapping(
                pointer_u32.to_le_bytes().as_ptr(),
                result_start as *mut u8,
                4,
            );
            ptr::copy_nonoverlapping(
                length_u32.to_le_bytes().as_ptr(),
                (result_start + 4) as *mut u8,
                4,
            );
        }
        0
    }

    /// Release an exact allocation returned by `fare_solver_alloc` or `fare_solver_solve`.
    #[no_mangle]
    pub extern "C" fn fare_solver_buffer_free(pointer: i32, length: i32) {
        let (Ok(pointer), Ok(length)) = (usize::try_from(pointer), usize::try_from(length)) else {
            return;
        };
        if pointer == 0 || length == 0 || !in_memory(pointer, length) {
            return;
        }
        // SAFETY: The ABI contract requires the exact live pointer and length returned by this
        // module, used once. Reconstructing the boxed slice returns it to Rust's allocator.
        unsafe {
            drop(Box::from_raw(ptr::slice_from_raw_parts_mut(
                pointer as *mut u8,
                length,
            )));
        }
    }

    fn ranges(
        request_ptr: i32,
        request_len: i32,
        result_ptr: i32,
    ) -> Option<(usize, usize, usize)> {
        let request_start = usize::try_from(request_ptr).ok()?;
        let request_len = usize::try_from(request_len).ok()?;
        let result_start = usize::try_from(result_ptr).ok()?;
        if request_start == 0
            || request_len == 0
            || request_len > MAX_REQUEST_BYTES
            || result_start == 0
            || !in_memory(request_start, request_len)
            || !in_memory(result_start, 8)
        {
            return None;
        }
        let request_end = request_start.checked_add(request_len)?;
        let result_end = result_start.checked_add(8)?;
        if request_start < result_end && result_start < request_end {
            return None;
        }
        Some((request_start, request_len, result_start))
    }

    fn in_memory(start: usize, length: usize) -> bool {
        let bytes = core::arch::wasm32::memory_size(0).saturating_mul(PAGE_BYTES);
        start
            .checked_add(length)
            .is_some_and(|end| start > 0 && end <= bytes)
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
    #[no_mangle]
    pub extern "C" fn fare_solver_conformance_case_count() -> i32 {
        i32::try_from(embedded_cases().len()).unwrap_or(-1)
    }

    /// UTF-8 byte length of a case identity, or `-1` for an invalid index.
    #[no_mangle]
    pub extern "C" fn fare_solver_conformance_case_name_len(index: i32) -> i32 {
        case(index).map_or(-1, |case| i32::try_from(case.identity.len()).unwrap_or(-1))
    }

    /// One UTF-8 byte of a case identity, or `-1` for an invalid index or offset.
    #[no_mangle]
    pub extern "C" fn fare_solver_conformance_case_name_byte(index: i32, offset: i32) -> i32 {
        case(index).map_or(-1, |case| byte_at(case.identity.as_bytes(), offset))
    }

    /// Canonical Decision byte length, or `-1` for an invalid case index.
    #[no_mangle]
    pub extern "C" fn fare_solver_conformance_output_len(index: i32) -> i32 {
        with_output(index, |output| i32::try_from(output.len()).unwrap_or(-1)).unwrap_or(-1)
    }

    /// One canonical Decision byte, or `-1` for an invalid index or offset.
    #[no_mangle]
    pub extern "C" fn fare_solver_conformance_output_byte(index: i32, offset: i32) -> i32 {
        let value = with_output(index, |output| byte_at(output, offset)).unwrap_or(-1);
        if cfg!(feature = "conformance-divergent") && index == 0 && offset == 0 && value >= 0 {
            value ^ 1
        } else {
            value
        }
    }
}
