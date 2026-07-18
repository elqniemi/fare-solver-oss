//! C ABI boundary for the pure fare-solver engine.
//!
//! Unsafe operations are isolated here and documented in `UNSAFE.md`.

#![allow(unsafe_code)]

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;

const INVALID_ARGUMENT: i32 = 1;
const INVALID_PROTOBUF: i32 = 2;
const INTERNAL: i32 = 15;
const MAX_REQUEST_BYTES: usize = 64 * 1024 * 1024;

/// Buffer allocated by Fare Solver and owned by the C caller until released.
#[repr(C)]
#[derive(Debug)]
pub struct FareSolverOwnedBuffer {
    /// First byte of the allocation, or null when empty.
    pub ptr: *mut u8,
    /// Exact allocation length in bytes.
    pub len: usize,
}

/// Return the packed `(major << 16) | minor` ABI version.
#[no_mangle]
pub extern "C" fn fare_solver_abi_version() -> u32 {
    (fare_solver_engine::ABI_MAJOR << 16) | fare_solver_engine::ABI_MINOR
}

/// Evaluate one serialized `fare_solver.v1.SolveRequest`.
///
/// A zero result transfers one serialized `SolveResponse` allocation into `out_response`.
///
/// # Safety
///
/// `out_response` must be valid and writable for one [`FareSolverOwnedBuffer`]. For nonzero
/// `request_len`, `request_ptr` must point to that many readable bytes and must not overlap
/// `out_response`. The caller must retain the input for the duration of this call.
#[no_mangle]
pub unsafe extern "C" fn fare_solver_solve(
    request_ptr: *const u8,
    request_len: usize,
    out_response: *mut FareSolverOwnedBuffer,
) -> i32 {
    if out_response.is_null() {
        return INVALID_ARGUMENT;
    }
    // SAFETY: The function contract requires `out_response` to be writable. Resetting it before
    // inspecting input guarantees every nonzero return leaves no owned output.
    unsafe {
        ptr::write(
            out_response,
            FareSolverOwnedBuffer {
                ptr: ptr::null_mut(),
                len: 0,
            },
        );
    }
    if request_ptr.is_null()
        || request_len == 0
        || request_len > MAX_REQUEST_BYTES
        || overlaps_output(request_ptr, request_len, out_response)
    {
        return INVALID_ARGUMENT;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: The C caller guarantees the non-null input range is readable and stable.
        let request = unsafe { std::slice::from_raw_parts(request_ptr, request_len) };
        fare_solver_engine::solve_protobuf(request)
    }));
    let response = match result {
        Ok(Ok(response)) => response,
        Ok(Err(fare_solver_engine::BoundaryError::InvalidProtobuf(_))) => return INVALID_PROTOBUF,
        Ok(Err(fare_solver_engine::BoundaryError::Serialization(_))) | Err(_) => return INTERNAL,
    };
    let response = response.into_boxed_slice();
    let len = response.len();
    let ptr = Box::into_raw(response).cast::<u8>();
    // SAFETY: `out_response` remains valid by contract; the boxed slice is deliberately leaked to
    // the caller and its exact base pointer and length are stored together for the matching free.
    unsafe { ptr::write(out_response, FareSolverOwnedBuffer { ptr, len }) };
    0
}

/// Release an owned response buffer and reset it to `{NULL, 0}`. Null is a no-op.
///
/// # Safety
///
/// A non-null `buffer` must be writable. Its non-null `(ptr, len)` must have been returned by one
/// successful [`fare_solver_solve`] call from this same loaded library and not released before.
#[no_mangle]
pub unsafe extern "C" fn fare_solver_buffer_free(buffer: *mut FareSolverOwnedBuffer) {
    if buffer.is_null() {
        return;
    }
    // SAFETY: The caller guarantees `buffer` is readable and writable.
    let owned = unsafe { ptr::read(buffer) };
    // SAFETY: Reset first so a contained destructor failure cannot leave apparent ownership.
    unsafe {
        ptr::write(
            buffer,
            FareSolverOwnedBuffer {
                ptr: ptr::null_mut(),
                len: 0,
            },
        );
    }
    if owned.ptr.is_null() {
        return;
    }
    // SAFETY: The ownership contract guarantees this exact slice came from `Box::into_raw` above
    // and is released exactly once with its unchanged length.
    unsafe {
        drop(Box::from_raw(ptr::slice_from_raw_parts_mut(
            owned.ptr, owned.len,
        )));
    }
}

fn overlaps_output(
    request_ptr: *const u8,
    request_len: usize,
    output: *mut FareSolverOwnedBuffer,
) -> bool {
    let request_start = request_ptr as usize;
    let request_end = request_start.saturating_add(request_len);
    let output_start = output as usize;
    let output_end = output_start.saturating_add(std::mem::size_of::<FareSolverOwnedBuffer>());
    request_start < output_end && output_start < request_end
}

/// Return the engine's semantic version.
#[must_use]
pub fn engine_version() -> &'static str {
    fare_solver_engine::engine_version()
}

#[cfg(test)]
mod tests {
    use super::{
        fare_solver_abi_version, fare_solver_buffer_free, fare_solver_solve, FareSolverOwnedBuffer,
    };
    use fare_solver_proto_smoke::v1::{
        fare_event, solve_response, CompiledPolicyInput, EventSource, EventType, FareEvent,
        ServiceAttributes, SolveRequest, SolveResponse, SolverProfile, ValidateData,
    };
    use policy_core::compile_json;
    use prost::Message;
    use sha2::{Digest, Sha256};
    use std::fs;
    use std::ptr;

    #[test]
    fn abi_and_invalid_arguments_are_stable() {
        assert_eq!(fare_solver_abi_version(), 0x0001_0000);
        let mut output = FareSolverOwnedBuffer {
            ptr: std::ptr::NonNull::<u8>::dangling().as_ptr(),
            len: 99,
        };
        // SAFETY: `output` is writable; null/zero input is intentionally tested.
        let code = unsafe { fare_solver_solve(ptr::null(), 0, &mut output) };
        assert_eq!(code, 1);
        assert!(output.ptr.is_null());
        assert_eq!(output.len, 0);
        // SAFETY: Null is explicitly accepted by the ABI.
        unsafe { fare_solver_buffer_free(ptr::null_mut()) };
    }

    #[test]
    fn malformed_protobuf_is_a_boundary_error() {
        let request = [0xff_u8];
        let mut output = FareSolverOwnedBuffer {
            ptr: ptr::null_mut(),
            len: 0,
        };
        // SAFETY: Both request and output ranges are valid and non-overlapping.
        let code = unsafe { fare_solver_solve(request.as_ptr(), request.len(), &mut output) };
        assert_eq!(code, 2);
        assert!(output.ptr.is_null());
    }

    #[test]
    fn successful_c_boundary_matches_exact_engine_decision(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let compiled = compile_json(&fs::read(
            repository.join("conformance/CF-P01/flat-single/policy.json"),
        )?)?;
        let request = SolveRequest {
            schema_version: "1".to_owned(),
            request_id: "request_ffi_smoke".to_owned(),
            abi_major: 1,
            policy: Some(CompiledPolicyInput {
                compiled_ir: compiled.ir().to_vec(),
                authored_policy_digest: compiled.authored_policy_digest().to_owned(),
                compiled_ir_digest: format!("sha256:{:x}", Sha256::digest(compiled.ir())),
                policy_schema_version: "1.0".to_owned(),
                tzdb_version: "2026a".to_owned(),
            }),
            events: vec![FareEvent {
                schema_version: "1".to_owned(),
                event_id: "evt_cf_p01_validate".to_owned(),
                account_ref: "acct_cf_p01_test".to_owned(),
                credential_ref: Some("cred_cf_p01_test".to_owned()),
                event_type: EventType::Validate.into(),
                occurred_at: "2026-03-10T08:00:00Z".to_owned(),
                source: Some(EventSource {
                    source_id: "validator_cf_p01".to_owned(),
                    source_sequence: 1,
                }),
                service: Some(ServiceAttributes {
                    operator_ref: Some("operator_test".to_owned()),
                    mode: Some("bus".to_owned()),
                    route_ref: Some("route_test".to_owned()),
                    stop_ref: Some("stop_test_a".to_owned()),
                    ..ServiceAttributes::default()
                }),
                detail: Some(fare_event::Detail::Validate(ValidateData {
                    validator_ref: Some("validator_cf_p01".to_owned()),
                })),
                ..FareEvent::default()
            }],
            evaluation_time: "2026-03-10T10:00:00Z".to_owned(),
            profile: SolverProfile::RealTime.into(),
            ..SolveRequest::default()
        }
        .encode_to_vec();
        let mut output = FareSolverOwnedBuffer {
            ptr: ptr::null_mut(),
            len: 0,
        };
        // SAFETY: Request and output are valid and non-overlapping for the complete call.
        let code = unsafe { fare_solver_solve(request.as_ptr(), request.len(), &mut output) };
        assert_eq!(code, 0);
        // SAFETY: Successful solve returned one readable response allocation of this exact length.
        let response = unsafe { std::slice::from_raw_parts(output.ptr, output.len) };
        let response = SolveResponse::decode(response)?;
        let Some(solve_response::Outcome::Decision(decision)) = response.outcome else {
            return Err("C boundary returned no Decision".into());
        };
        assert_eq!(
            decision
                .settlement_instruction
                .and_then(|settlement| settlement.amount)
                .map(|amount| amount.minor_units),
            Some(300)
        );
        // SAFETY: Output is the unchanged live allocation returned above.
        unsafe { fare_solver_buffer_free(&mut output) };
        assert!(output.ptr.is_null());
        Ok(())
    }
}
