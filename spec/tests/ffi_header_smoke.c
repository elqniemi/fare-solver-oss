#include "fare_solver.h"

_Static_assert(sizeof(fare_error_code_t) == 4U, "error code width is frozen");
_Static_assert(FARE_SOLVER_ABI_VERSION_MAJOR == 1U, "ABI major is frozen");
_Static_assert(FARE_SOLVER_ABI_VERSION_MINOR == 0U, "ABI minor is frozen");
_Static_assert(FARE_ERROR_CODE_UNSPECIFIED == 0, "error code 0 is frozen");
_Static_assert(FARE_ERROR_CODE_INVALID_ARGUMENT == 1, "error code 1 is frozen");
_Static_assert(FARE_ERROR_CODE_INVALID_PROTOBUF == 2, "error code 2 is frozen");
_Static_assert(FARE_ERROR_CODE_UNSUPPORTED_ABI_VERSION == 3, "error code 3 is frozen");
_Static_assert(FARE_ERROR_CODE_UNSUPPORTED_SCHEMA_VERSION == 4, "error code 4 is frozen");
_Static_assert(FARE_ERROR_CODE_POLICY_INVALID == 5, "error code 5 is frozen");
_Static_assert(FARE_ERROR_CODE_POLICY_DIGEST_MISMATCH == 6, "error code 6 is frozen");
_Static_assert(FARE_ERROR_CODE_PRICE_EPOCH_MISSING == 7, "error code 7 is frozen");
_Static_assert(FARE_ERROR_CODE_PRICE_EPOCH_INVALID == 8, "error code 8 is frozen");
_Static_assert(FARE_ERROR_CODE_EVENT_INVALID == 9, "error code 9 is frozen");
_Static_assert(FARE_ERROR_CODE_SNAPSHOT_INVALID == 10, "error code 10 is frozen");
_Static_assert(FARE_ERROR_CODE_OUT_OF_PROFILE == 11, "error code 11 is frozen");
_Static_assert(FARE_ERROR_CODE_FUEL_EXHAUSTED == 12, "error code 12 is frozen");
_Static_assert(FARE_ERROR_CODE_MEMORY_LIMIT_EXCEEDED == 13, "error code 13 is frozen");
_Static_assert(FARE_ERROR_CODE_ARITHMETIC_OVERFLOW == 14, "error code 14 is frozen");
_Static_assert(FARE_ERROR_CODE_INTERNAL == 15, "error code 15 is frozen");

int main(void) {
    uint32_t (*abi_version_fn)(void) = fare_solver_abi_version;
    fare_error_code_t (*solve_fn)(const uint8_t *, size_t, fare_solver_owned_buffer_t *) =
        fare_solver_solve;
    void (*free_fn)(fare_solver_owned_buffer_t *) = fare_solver_buffer_free;

    (void)abi_version_fn;
    (void)solve_fn;
    (void)free_fn;
    return 0;
}
