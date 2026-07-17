#ifndef FARE_SOLVER_H
#define FARE_SOLVER_H

#include <stddef.h>
#include <stdint.h>

#if defined(_WIN32) && defined(FARE_SOLVER_BUILDING_LIBRARY)
#define FARE_SOLVER_API __declspec(dllexport)
#elif defined(_WIN32)
#define FARE_SOLVER_API __declspec(dllimport)
#elif defined(__GNUC__) || defined(__clang__)
#define FARE_SOLVER_API __attribute__((visibility("default")))
#else
#define FARE_SOLVER_API
#endif

#ifdef __cplusplus
extern "C" {
#endif

#define FARE_SOLVER_ABI_VERSION_MAJOR UINT32_C(1)
#define FARE_SOLVER_ABI_VERSION_MINOR UINT32_C(0)
#define FARE_SOLVER_ABI_VERSION_PACKED \
    ((FARE_SOLVER_ABI_VERSION_MAJOR << 16U) | FARE_SOLVER_ABI_VERSION_MINOR)

/* Stable 32-bit error codes. Released numeric values are never reused. */
typedef int32_t fare_error_code_t;
enum fare_error_code_value {
    FARE_ERROR_CODE_UNSPECIFIED = 0,
    FARE_ERROR_CODE_INVALID_ARGUMENT = 1,
    FARE_ERROR_CODE_INVALID_PROTOBUF = 2,
    FARE_ERROR_CODE_UNSUPPORTED_ABI_VERSION = 3,
    FARE_ERROR_CODE_UNSUPPORTED_SCHEMA_VERSION = 4,
    FARE_ERROR_CODE_POLICY_INVALID = 5,
    FARE_ERROR_CODE_POLICY_DIGEST_MISMATCH = 6,
    FARE_ERROR_CODE_PRICE_EPOCH_MISSING = 7,
    FARE_ERROR_CODE_PRICE_EPOCH_INVALID = 8,
    FARE_ERROR_CODE_EVENT_INVALID = 9,
    FARE_ERROR_CODE_SNAPSHOT_INVALID = 10,
    FARE_ERROR_CODE_OUT_OF_PROFILE = 11,
    FARE_ERROR_CODE_FUEL_EXHAUSTED = 12,
    FARE_ERROR_CODE_MEMORY_LIMIT_EXCEEDED = 13,
    FARE_ERROR_CODE_ARITHMETIC_OVERFLOW = 14,
    FARE_ERROR_CODE_INTERNAL = 15
};

/* Zero means the call produced a serialized SolveResponse. */
#define FARE_SOLVER_OK FARE_ERROR_CODE_UNSPECIFIED

/* Buffer allocated by fare-solver. Callers must release it exactly once. */
typedef struct fare_solver_owned_buffer {
    uint8_t *ptr;
    size_t len;
} fare_solver_owned_buffer_t;

/* Returns FARE_SOLVER_ABI_VERSION_PACKED. */
FARE_SOLVER_API uint32_t fare_solver_abi_version(void);

/*
 * Evaluates a serialized fare_solver.v1.SolveRequest.
 *
 * A zero return means out_response owns a serialized SolveResponse, including
 * when that response contains EngineError. A nonzero return means no response
 * could be serialized and out_response is reset to {NULL, 0}.
 */
FARE_SOLVER_API fare_error_code_t fare_solver_solve(
    const uint8_t *request_ptr,
    size_t request_len,
    fare_solver_owned_buffer_t *out_response);

/* Releases an owned buffer and resets it to {NULL, 0}; NULL is a no-op. */
FARE_SOLVER_API void fare_solver_buffer_free(fare_solver_owned_buffer_t *buffer);

#ifdef __cplusplus
}
#endif

#endif /* FARE_SOLVER_H */
