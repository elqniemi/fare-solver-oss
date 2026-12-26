#!/usr/bin/env python3
"""Validate canonical event fixtures against the Draft 2020-12 schema."""

from fixture_checks import reject_examples, schema_validator, valid_examples


def main() -> None:
    validator = schema_validator("fare-event.schema.json")
    examples = valid_examples(validator, "events/valid", minimum=12)
    covered_types = {event["event_type"] for event in examples.values()}
    expected_types = set(validator.schema["properties"]["event_type"]["enum"])
    missing_types = sorted(expected_types - covered_types)
    if missing_types:
        raise SystemExit(f"valid examples do not cover event types: {', '.join(missing_types)}")
    rejected = reject_examples(validator, "events/invalid", minimum=1)
    print(
        f"validated {len(examples)} positive examples covering "
        f"{len(covered_types)} event types, rejected {rejected} negative examples"
    )


if __name__ == "__main__":
    main()
