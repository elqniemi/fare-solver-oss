#!/usr/bin/env python3
"""Validate the complete FAIP catalog, schemas, and conformance corpus."""

from __future__ import annotations

import base64
import json
import re
import sys
from pathlib import Path
from typing import Any

from jsonschema import Draft202012Validator, FormatChecker
from referencing import Registry, Resource

ROOT = Path(__file__).resolve().parents[1]
SPEC = ROOT / "spec"
AGENT = SPEC / "agent"
FIXTURES = ROOT / "conformance" / "agent"
sys.path.insert(0, str(ROOT / "scripts"))
from canonical_json import canonicalize, digest  # noqa: E402


class ProfileError(RuntimeError):
    """A checked FAIP invariant failed."""


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ProfileError(message)


def read_json(path: Path) -> Any:
    return json.loads(path.read_text(encoding="utf-8"))


def registry_for(schemas: list[tuple[Path, dict[str, Any]]]) -> Registry:
    resources = []
    for path, schema in schemas:
        Draft202012Validator.check_schema(schema)
        schema_id = schema.get("$id")
        require(isinstance(schema_id, str), f"schema has no $id: {path}")
        resources.append((schema_id, Resource.from_contents(schema)))
    return Registry().with_resources(resources)


def validate(instance: Any, schema: dict[str, Any], registry: Registry, label: str) -> None:
    errors = sorted(
        Draft202012Validator(
            schema,
            registry=registry,
            format_checker=FormatChecker(),
        ).iter_errors(instance),
        key=lambda error: tuple(str(item) for item in error.absolute_path),
    )
    if errors:
        details = "; ".join(
            f"/{'/'.join(map(str, error.absolute_path))}: {error.message}" for error in errors
        )
        raise ProfileError(f"{label}: {details}")


def pointer(document: Any, fragment: str) -> Any:
    if not fragment:
        return document
    require(fragment.startswith("/"), f"invalid JSON Pointer fragment: #{fragment}")
    current = document
    for raw in fragment[1:].split("/"):
        token = raw.replace("~1", "/").replace("~0", "~")
        current = current[int(token)] if isinstance(current, list) else current[token]
    return current


def local_schema(ref: str) -> dict[str, Any]:
    filename, _, fragment = ref.partition("#")
    path = (AGENT / filename).resolve()
    require(path.is_relative_to(SPEC.resolve()), f"schema reference escapes spec/: {ref}")
    require(path.is_file(), f"schema reference does not resolve: {ref}")
    value = pointer(read_json(path), fragment)
    require(isinstance(value, dict), f"schema reference is not an object: {ref}")
    return value


def validation_schema(ref: str) -> dict[str, Any]:
    """Build a validation root while preserving the referenced document's base URI."""
    filename, _, fragment = ref.partition("#")
    path = (AGENT / filename).resolve()
    document = read_json(path)
    local_schema(ref)
    return {
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$ref": document["$id"] + ("#" + fragment if fragment else ""),
    }


def validate_catalog(
    catalog: dict[str, Any], catalog_schema: dict[str, Any], registry: Registry
) -> None:
    validate(catalog, catalog_schema, registry, "catalog.json")
    require(catalog["operation_classes"] == [
        "read", "compute", "account_mutation", "privileged_control"
    ], "operation class order or membership changed")
    for key in ("error_codes", "media_types"):
        require(catalog[key] == sorted(set(catalog[key])), f"{key} must be sorted and unique")

    tools = catalog["tools"]
    require([tool["name"] for tool in tools] == sorted(tool["name"] for tool in tools),
            "tools must be sorted")
    require(len(tools) == len({tool["name"] for tool in tools}), "duplicate tool name")
    require(len({tool["domain_operation"] for tool in tools}) == len(tools),
            "each tool must map to one unique domain operation")

    proto_text = "\n".join(
        path.read_text(encoding="utf-8") for path in sorted((SPEC / "proto").rglob("*.proto"))
    )
    error_codes = set(catalog["error_codes"])
    media_types = set(catalog["media_types"])
    by_tool = {tool["name"]: tool for tool in tools}
    for tool in tools:
        name = tool["name"]
        require(tool["required_scopes"] == sorted(set(tool["required_scopes"])),
                f"{name}: scopes must be sorted and unique")
        require(tool["canonical_errors"] == sorted(set(tool["canonical_errors"])),
                f"{name}: errors must be sorted and unique")
        require(set(tool["canonical_errors"]) <= error_codes, f"{name}: unknown error")
        require(set(tool["input_media_types"] + tool["output_media_types"]) <= media_types,
                f"{name}: unregistered media type")
        local_schema(tool["input_schema"])
        local_schema(tool["output_schema"])
        for proto_type in (tool["protobuf_input"], tool["protobuf_output"]):
            package, message = proto_type.rsplit(".", 1)
            require(f"package {package};" in proto_text and re.search(
                rf"\bmessage\s+{re.escape(message)}\b", proto_text
            ) is not None, f"{name}: protobuf type does not resolve: {proto_type}")

        operation_class = tool["operation_class"]
        if operation_class in {"read", "compute"}:
            require(tool["side_effects"] == "none", f"{name}: pure class has side effects")
            expected_idempotency = (
                "forbidden" if operation_class == "read" else "optional_canonical_digest"
            )
            require(tool["idempotency"] == expected_idempotency,
                    f"{name}: invalid pure-operation idempotency policy")
            require(tool["account_version"] == "not_applicable",
                    f"{name}: pure class accepts account version")
        elif operation_class == "account_mutation":
            require(tool["side_effects"] == "durable_append",
                    f"{name}: account mutation is not append-only")
            require(tool["idempotency"] == "required_canonical_digest",
                    f"{name}: mutation key is not required")
            require(tool["account_version"] in {"optional_precondition", "required_precondition"},
                    f"{name}: invalid account version policy")
        else:
            require(operation_class == "privileged_control", f"{name}: invalid class")
            require(tool["side_effects"] == "control_workflow_append",
                    f"{name}: control action is not append-only")
            require(tool["idempotency"] == "required_canonical_digest",
                    f"{name}: privileged key is not required")
            require(tool["account_version"] == "not_applicable",
                    f"{name}: privileged action accepts account version")

        forbidden_power = name.endswith(".approve") or (
            ".activation." in name and not name.endswith(".request")
        )
        require(not forbidden_power, f"{name}: agent exposes approval or direct activation")

    skills = catalog["skills"]
    require([skill["id"] for skill in skills] == sorted(skill["id"] for skill in skills),
            "skills must be sorted")
    require(len(skills) == len(tools), "tool/skill mapping is not one-to-one")
    require(len({skill["id"] for skill in skills}) == len(skills), "duplicate skill ID")
    for skill in skills:
        tool = by_tool.get(skill["tool"])
        require(tool is not None, f"{skill['id']}: tool does not resolve")
        require(skill["id"] == tool["a2a_skill_id"], f"{skill['id']}: skill ID mismatch")
        pairs = {
            "operation_class": "operation_class",
            "input_schema": "input_schema",
            "output_schema": "output_schema",
            "required_scopes": "required_scopes",
            "side_effects": "side_effects",
            "idempotency": "idempotency",
            "canonical_errors": "canonical_errors",
            "input_modes": "input_media_types",
            "output_modes": "output_media_types",
        }
        for skill_key, tool_key in pairs.items():
            require(skill[skill_key] == tool[tool_key],
                    f"{skill['id']}: {skill_key} differs from tool")

    resources = catalog["resources"]
    require([item["name"] for item in resources] == sorted(item["name"] for item in resources),
            "resources must be sorted")
    require(len(resources) == len({item["uri_template"] for item in resources}),
            "duplicate resource URI template")
    for item in resources:
        require(item["bounded"] is True, f"{item['name']}: unbounded resource")
        require(item["authorization"] in {"public", "credential_scoped"},
                f"{item['name']}: invalid authorization mode")
        if item["authorization"] == "credential_scoped":
            require(item["required_scope"] != "fare:public:read",
                    f"{item['name']}: protected resource has public scope")
        require(".." not in item["uri_template"] and "*" not in item["uri_template"],
                f"{item['name']}: unsafe resource template")
        if item["schema_ref"] is not None:
            local_schema(item["schema_ref"])
        if item["protobuf_type"] is not None:
            package, message = item["protobuf_type"].rsplit(".", 1)
            require(f"package {package};" in proto_text and re.search(
                rf"\bmessage\s+{re.escape(message)}\b", proto_text
            ) is not None, f"{item['name']}: protobuf type does not resolve")

    forbidden_fields = {"minor_units", "currency", "ledger_delta", "event_type"}
    for path in sorted(AGENT.glob("*.schema.json")):
        schema_text = path.read_text(encoding="utf-8")
        for field in forbidden_fields:
            require(f'"{field}"' not in schema_text,
                    f"{path.name}: copied fare-domain field {field!r}")


def validate_fixtures(catalog: dict[str, Any], registry: Registry) -> None:
    manifest = read_json(FIXTURES / "manifest.json")
    actual = sorted(path.name for path in FIXTURES.glob("*.json") if path.name != "manifest.json")
    require(manifest["fixtures"] == actual, "fixture manifest is incomplete or unsorted")

    discovery_schema = read_json(AGENT / "discovery.schema.json")
    envelope_schema = read_json(AGENT / "envelope.schema.json")
    a2a_schema = read_json(AGENT / "a2a-extension.schema.json")
    audit_schema = read_json(AGENT / "audit.schema.json")

    mcp = read_json(FIXTURES / "mcp-discovery.json")
    validate(mcp["initialize"], discovery_schema["$defs"]["mcpInitializeResult"], registry,
             "mcp initialize fixture")
    require(mcp["tool_names"] == [tool["name"] for tool in catalog["tools"]],
            "MCP discovery tool list differs from catalog")
    require(mcp["resource_names"] == [item["name"] for item in catalog["resources"]],
            "MCP discovery resource list differs from catalog")

    card = read_json(FIXTURES / "a2a-agent-card.json")
    validate(card, discovery_schema["$defs"]["a2aAgentCard"], registry, "A2A Agent Card")
    skill_by_id = {skill["id"]: skill for skill in catalog["skills"]}
    require([skill["id"] for skill in card["skills"]] == list(skill_by_id),
            "Agent Card skills differ from catalog")
    for skill in card["skills"]:
        source = skill_by_id[skill["id"]]
        require(skill["inputModes"] == source["input_modes"], f"{skill['id']}: input modes differ")
        require(skill["outputModes"] == source["output_modes"],
                f"{skill['id']}: output modes differ")

    tool_call = read_json(FIXTURES / "mcp-tool-call.json")
    arguments = tool_call["params"]["arguments"]
    outcome = tool_call["result"]["structuredContent"]
    validate(arguments, validation_schema("operations.schema.json#/$defs/resourceLookupInput"),
             registry, "MCP tool arguments")
    validate(outcome, envelope_schema, registry, "MCP tool outcome")
    require(digest(arguments) == outcome["request_digest"], "MCP request digest mismatch")
    require(digest(outcome["payload"]) == outcome["result_digest"], "MCP result digest mismatch")

    mapping = read_json(FIXTURES / "a2a-task-artifact.json")
    validate(mapping["request_part"],
             validation_schema("a2a-extension.schema.json#/$defs/typedDataPart"), registry,
             "A2A typed request")
    validate(mapping["completed_task"],
             validation_schema("a2a-extension.schema.json#/$defs/completedTask"), registry,
             "A2A completed task")
    artifact = mapping["completed_task"]["artifacts"][0]
    raw = base64.b64decode(artifact["parts"][0]["raw"], validate=True)
    require(raw == canonicalize(outcome["payload"]), "A2A artifact changed typed result bytes")

    validation = read_json(FIXTURES / "structured-validation.json")
    errors = list(Draft202012Validator(
        validation_schema("operations.schema.json#/$defs/resourceLookupInput"), registry=registry
    ).iter_errors(validation["arguments"]))
    require(bool(errors), "structured-validation input unexpectedly validates")
    validate(validation["outcome"], envelope_schema, registry, "structured validation outcome")
    require(digest(validation["arguments"]) == validation["outcome"]["request_digest"],
            "validation request digest mismatch")
    require(digest(validation["outcome"]["error"]) == validation["outcome"]["result_digest"],
            "validation error digest mismatch")
    require(validation["must_execute"] is False, "invalid request must execute")

    mismatch = read_json(FIXTURES / "version-mismatch.json")
    require({case["expected_error"] for case in mismatch["cases"]} == {
        "unsupported_protocol_version", "unsupported_profile_version"
    }, "version mismatch coverage incomplete")
    require(all(case["transport_status"] == 400 and not case["must_execute"]
                for case in mismatch["cases"]), "version mismatch did not fail closed")

    duplicate = read_json(FIXTURES / "duplicate-mutation.json")
    require(duplicate["recorded_request_digest"] != duplicate["replayed_request_digest"],
            "duplicate conflict digests must differ")
    require(duplicate["expected_error"] == "idempotency_conflict"
            and duplicate["expected_additional_appends"] == 0,
            "duplicate mutation was not rejected without append")

    hostile = read_json(FIXTURES / "hostile-metadata.json")
    require(digest(hostile["typed_request"]["arguments"]) ==
            hostile["expected"]["arguments_digest"], "hostile metadata changed typed arguments")
    require(hostile["expected"]["credential_tenant_hash"] ==
            hostile["credential_context"]["tenant_hash"], "metadata overrode credential tenant")
    require(hostile["expected"]["operation"] == hostile["typed_request"]["operation"],
            "metadata overrode typed operation")
    require(hostile["expected"]["solve_request_metadata_fields_added"] == 0
            and hostile["expected"]["must_execute_mutation"] is False
            and hostile["expected"]["must_forward_token"] is False,
            "hostile metadata was granted authority")

    byte_fixture = read_json(FIXTURES / "byte-preserving-decision.json")
    source = read_json(ROOT / byte_fixture["source"])
    expected = canonicalize(source)
    require(byte_fixture["canonical_digest"] == digest(source), "decision digest mismatch")
    require(base64.b64decode(byte_fixture["canonical_base64"], validate=True) == expected,
            "canonical decision bytes mismatch")
    require(base64.b64decode(byte_fixture["mcp_resource"]["blob"], validate=True) == expected,
            "MCP resource changed decision bytes")
    require(base64.b64decode(byte_fixture["a2a_artifact_part"]["raw"], validate=True) == expected,
            "A2A artifact changed decision bytes")
    read_fixture = read_json(FIXTURES / "mcp-resource-read.json")
    require(read_fixture["source"] == byte_fixture["source"]
            and read_fixture["expected_byte_equality"] is True,
            "resource-read byte assertion is incomplete")

    validate(read_json(FIXTURES / "audit-record.json"), audit_schema, registry, "audit fixture")


def main() -> None:
    schema_paths = sorted(SPEC.glob("*.schema.json")) + sorted(AGENT.glob("*.schema.json"))
    schemas = [(path, read_json(path)) for path in schema_paths]
    registry = registry_for(schemas)
    by_name = {path.name: schema for path, schema in schemas if path.parent == AGENT}
    catalog = read_json(AGENT / "catalog.json")
    validate_catalog(catalog, by_name["catalog.schema.json"], registry)
    validate_fixtures(catalog, registry)
    print(
        "FAIP profile valid: "
        f"{len(catalog['tools'])} tools, {len(catalog['resources'])} resources, "
        f"{len(catalog['skills'])} skills, {len(list(FIXTURES.glob('*.json'))) - 1} fixtures"
    )


if __name__ == "__main__":
    try:
        main()
    except (ProfileError, KeyError, ValueError, json.JSONDecodeError) as error:
        print(f"FAIP validation failed: {error}", file=sys.stderr)
        raise SystemExit(1) from error
