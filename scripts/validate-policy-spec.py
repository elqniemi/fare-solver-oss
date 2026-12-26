#!/usr/bin/env python3
"""Validate the SPEC-02 schema and its positive and negative fixtures."""

from fixture_checks import reject_examples, schema_validator, valid_examples


def main() -> None:
    validator = schema_validator("policy.schema.json")
    examples = valid_examples(validator, "policies", minimum=10)
    rejected = reject_examples(validator, "policies-invalid", minimum=4)
    print(f"policy schema: {len(examples)} valid and {rejected} invalid fixtures checked")


if __name__ == "__main__":
    main()
