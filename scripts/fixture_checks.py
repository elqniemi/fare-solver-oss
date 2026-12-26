"""Shared JSON Schema and Decision checks for spec examples and fare conformance."""

from __future__ import annotations

from collections import Counter
from datetime import datetime
import json
from pathlib import Path
from typing import Any

from jsonschema import Draft202012Validator, FormatChecker


ROOT = Path(__file__).resolve().parents[1]


def schema_validator(name: str) -> Draft202012Validator:
    schema = json.loads((ROOT / "spec" / name).read_text(encoding="utf-8"))
    Draft202012Validator.check_schema(schema)
    return Draft202012Validator(schema, format_checker=FormatChecker())


def schema_errors(
    validator: Draft202012Validator, value: Any, label: str
) -> list[str]:
    return [
        f"{label}/{'/'.join(map(str, error.absolute_path))}: {error.message}"
        for error in sorted(
            validator.iter_errors(value), key=lambda error: tuple(map(str, error.absolute_path))
        )
    ]


def example_paths(directory: str, minimum: int) -> list[Path]:
    paths = sorted((ROOT / "spec" / "examples" / directory).glob("*.json"))
    if len(paths) < minimum:
        raise SystemExit(f"{directory}: expected at least {minimum} examples, found {len(paths)}")
    return paths


def valid_examples(
    validator: Draft202012Validator, directory: str, minimum: int
) -> dict[Path, Any]:
    """Validate positive fixtures and return them for semantic and coverage checks."""
    examples = {}
    failures = []
    for path in example_paths(directory, minimum):
        value = json.loads(path.read_text(encoding="utf-8"))
        failures.extend(schema_errors(validator, value, str(path.relative_to(ROOT))))
        examples[path] = value
    if failures:
        raise SystemExit("\n".join(failures))
    return examples


def reject_examples(validator: Draft202012Validator, directory: str, minimum: int) -> int:
    """Require every negative fixture to fail schema validation."""
    paths = example_paths(directory, minimum)
    for path in paths:
        if validator.is_valid(json.loads(path.read_text(encoding="utf-8"))):
            raise SystemExit(f"{path.relative_to(ROOT)} unexpectedly validated")
    return len(paths)


def decision_semantic_errors(decision: dict[str, Any]) -> list[str]:
    """Return cross-reference and append-only semantic violations."""
    errors: list[str] = []
    ledger = decision["ledger_delta"]
    ledger_ids = {entry["entry_id"] for entry in ledger}
    if len(ledger_ids) != len(ledger):
        errors.append("ledger entry IDs must be unique")

    effective_times = [datetime.fromisoformat(entry["effective_at"]) for entry in ledger]
    if effective_times != sorted(effective_times):
        errors.append("ledger entries must be in causal effective-time order")

    entry_types = {entry["type"] for entry in ledger}
    finality = decision["finality"]
    if "period_revision" in entry_types and finality != "revised":
        errors.append("a period revision requires revised finality")
    if "period_finalization" in entry_types and finality == "provisional":
        errors.append("a provisional decision cannot finalize a period")

    graph = decision["explanation"]
    nodes = graph["nodes"]
    children = {node["node_id"]: node["child_node_ids"] for node in nodes}
    if len(children) != len(nodes):
        errors.append("explanation node IDs must be unique")
        return errors
    root = graph["root_node_id"]
    if root not in children:
        errors.append("explanation root must reference an existing node")
        return errors

    parents = Counter(child for ids in children.values() for child in ids)
    missing = parents.keys() - children.keys()
    if missing:
        errors.append(f"missing explanation children: {sorted(missing)}")
        return errors

    # A finite DAG is root-reachable iff the root is its only node without parents.
    ready = [node for node in children if node not in parents]
    if ready != [root]:
        errors.append("the explanation root must be the only node without parents")
    while ready:
        for child in children[ready.pop()]:
            parents[child] -= 1
            if parents[child] == 0:
                ready.append(child)
    if any(parents.values()):
        errors.append("explanation graph must be acyclic")

    reference_counts = Counter(
        entry_id for node in nodes for entry_id in node["ledger_entry_ids"]
    )
    if reference_counts.keys() != ledger_ids:
        errors.append("explanation must reference every and only emitted ledger entry")
    duplicated = sorted(entry_id for entry_id, count in reference_counts.items() if count != 1)
    if duplicated:
        errors.append(f"ledger entries must be explained exactly once: {duplicated}")

    for entry in ledger:
        if not entry["rule_ids"] or not entry["event_ids"]:
            errors.append(f"{entry['entry_id']} lacks rule or event evidence")
    return errors
