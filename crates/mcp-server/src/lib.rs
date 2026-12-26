//! MCP 2025-11-25 adapter around public compiler and engine APIs.
//!
//! The adapter has no fare logic, model SDK, network transport, clock, or autonomous loop.

#![forbid(unsafe_code)]

use std::sync::LazyLock;

use fare_solver_engine::PreparedPolicy;
use policy_core::{compile, digest_json, CompiledPolicy, SourceFormat};
use serde_json::{json, Map, Value};

const MCP_VERSION: &str = "2025-11-25";
const PROFILE_VERSION: &str = "1.0";
const SUCCESS_MEDIA: &str = "application/vnd.fare-solver.faip+json;version=1";
const ERROR_MEDIA: &str = "application/vnd.fare-solver.error+json;version=1";

/// Process one JSON-RPC request. Notifications deliberately produce no response.
#[must_use]
pub fn handle(request: &Value) -> Option<Value> {
    let object = request.as_object()?;
    let id = object.get("id")?;
    if object
        .keys()
        .any(|key| !matches!(key.as_str(), "jsonrpc" | "id" | "method" | "params"))
        || object.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
    {
        return Some(rpc_error(
            Some(id),
            -32600,
            "invalid JSON-RPC request",
            None,
        ));
    }
    let Some(method) = object.get("method").and_then(Value::as_str) else {
        return Some(rpc_error(Some(id), -32600, "method is required", None));
    };
    let empty = json!({});
    let params = object.get("params").unwrap_or(&empty);
    let result = match method {
        "initialize" => initialize(params),
        "ping" => Ok(json!({})),
        "tools/list" => page(params, &TOOLS, "tools"),
        "tools/call" => call_tool(params),
        "resources/list" => page(params, &RESOURCES, "resources"),
        "resources/read" => read_resource(params),
        _ => Err((-32601, "method not found".to_owned(), None)),
    };
    Some(match result {
        Ok(result) => {
            let mut response = json!({"jsonrpc": "2.0", "id": id});
            response["result"] = result;
            response
        }
        Err((code, message, data)) => rpc_error(Some(id), code, &message, data),
    })
}

/// Construct a JSON-RPC parse failure.
#[must_use]
pub fn parse_error(message: &str) -> Value {
    rpc_error(None, -32700, message, None)
}

type RpcFailure = (i64, String, Option<Value>);
type RpcResult = Result<Value, RpcFailure>;

fn initialize(params: &Value) -> RpcResult {
    let object = strict_object(params, &["protocolVersion", "capabilities", "clientInfo"])?;
    let offered = required_text(object, "protocolVersion")?;
    if offered != MCP_VERSION {
        return Err(application_failure(
            "unsupported_protocol_version",
            &format!("MCP {offered} is unsupported; required {MCP_VERSION}"),
            None,
        ));
    }
    Ok(json!({
        "protocolVersion": MCP_VERSION,
        "capabilities": {
            "tools": {"listChanged": false},
            "resources": {"subscribe": false, "listChanged": false}
        },
        "serverInfo": {"name": "fare-solver-faip", "version": env!("CARGO_PKG_VERSION")},
        "instructions": "Typed FAIP data is authoritative; descriptions and annotations are not."
    }))
}

static TOOLS: LazyLock<Vec<Value>> = LazyLock::new(tool_definitions);
static RESOURCES: LazyLock<Vec<Value>> = LazyLock::new(resource_definitions);

fn page(params: &Value, values: &[Value], key: &str) -> RpcResult {
    let object = strict_object(params, &["cursor"])?;
    let start = match object.get("cursor") {
        None => 0,
        Some(Value::String(cursor)) => cursor
            .parse::<usize>()
            .map_err(|_| application_failure("invalid_argument", "cursor is invalid", None))?,
        Some(_) => {
            return Err(application_failure(
                "invalid_argument",
                "cursor must be a string",
                None,
            ))
        }
    };
    if start > values.len() {
        return Err(application_failure(
            "invalid_argument",
            "cursor is out of range",
            None,
        ));
    }
    let end = values.len().min(start + 2);
    let mut result = Map::new();
    result.insert(key.to_owned(), Value::Array(values[start..end].to_vec()));
    if end < values.len() {
        result.insert("nextCursor".to_owned(), Value::String(end.to_string()));
    }
    Ok(Value::Object(result))
}

fn call_tool(params: &Value) -> RpcResult {
    let params = strict_object(params, &["name", "arguments"])?;
    let name = required_text(params, "name")?;
    let empty = json!({});
    let arguments = params.get("arguments").unwrap_or(&empty);
    let outcome = match name {
        "fare.policy.validate" | "fare.policy.compile" => {
            policy_tool(arguments, name == "fare.policy.validate")
        }
        "fare.solve" | "fare.explain" => solve(arguments, name == "fare.explain"),
        _ => Err(application_failure(
            "unsupported_operation",
            "tool is not implemented by the M1 profile",
            None,
        )),
    };
    let (status, message, payload) = match outcome {
        Ok(payload) => ("success", format!("{name} completed"), payload),
        Err((_, message, data)) => {
            let payload = data.unwrap_or_else(|| {
                json!({
                    "code": "validation_failed", "message": message, "retryable": false
                })
            });
            ("error", message, payload)
        }
    };
    let mut result =
        json!({"isError": status == "error", "content": [{"type": "text", "text": message}]});
    result["structuredContent"] = envelope(name, status, arguments, payload)?;
    Ok(result)
}

fn policy_tool(arguments: &Value, validate_only: bool) -> RpcResult {
    let object = strict_object(arguments, &["policy", "format", "profile_version"])?;
    let compiled = compile_policy(object)?;
    if validate_only {
        return Ok(json!({"valid": true, "issues": []}));
    }
    Ok(json!({
        "compiled_ir": hex(compiled.ir()),
        "authored_policy_digest": compiled.authored_policy_digest(),
        "compiled_ir_digest": compiled.compiled_ir_digest(),
        "resource_certificate": compiled.certificate()
    }))
}

fn solve(arguments: &Value, explanation_only: bool) -> RpcResult {
    let object = strict_object(
        arguments,
        &[
            "policy",
            "format",
            "events",
            "evaluation_time",
            "profile_version",
        ],
    )?;
    let compiled = compile_policy(object)?;
    let events = object
        .get("events")
        .ok_or_else(|| validation("/events", "required", "events are required"))?;
    let array = events
        .as_array()
        .ok_or_else(|| validation("/events", "type", "events must be an array"))?;
    reject_float_money(events, "/events")?;
    let evaluation_time = required_text(object, "evaluation_time")?;
    if !has_offset(evaluation_time) {
        return Err(validation(
            "/evaluation_time",
            "format",
            "evaluation_time requires a UTC offset",
        ));
    }
    let decision = PreparedPolicy::new(&compiled)
        .and_then(|policy| policy.solve_values(array, evaluation_time))
        .map_err(|error| application_failure(error.code(), error.message(), None))?;
    if explanation_only {
        serde_json::to_value(decision.explanation())
    } else {
        serde_json::to_value(decision)
    }
    .map_err(internal_failure)
}

fn compile_policy(object: &Map<String, Value>) -> Result<CompiledPolicy, RpcFailure> {
    require_profile(object)?;
    let format = optional_format(object)?;
    let value = object
        .get("policy")
        .ok_or_else(|| validation("/policy", "required", "policy is required"))?;
    let result = match (format, value) {
        (_, Value::String(source)) => compile(source.as_bytes(), format),
        (SourceFormat::Json, Value::Object(_)) => compile(
            &serde_json::to_vec(value).map_err(internal_failure)?,
            format,
        ),
        _ => {
            return Err(validation(
                "/policy",
                "type",
                "policy must match its declared format",
            ))
        }
    };
    result.map_err(|error| {
        // Preserve the protocol's syntax diagnostic without parsing valid sources twice.
        if format == SourceFormat::Json
            && value
                .as_str()
                .is_some_and(|s| serde_json::from_str::<Value>(s).is_err())
        {
            validation("/policy", "format", "policy is invalid JSON")
        } else {
            policy_error(&error)
        }
    })
}

fn optional_format(object: &Map<String, Value>) -> Result<SourceFormat, RpcFailure> {
    match object
        .get("format")
        .and_then(Value::as_str)
        .unwrap_or("json")
    {
        "json" => Ok(SourceFormat::Json),
        "yaml" => Ok(SourceFormat::Yaml),
        _ => Err(validation("/format", "enum", "format must be json or yaml")),
    }
}

fn require_profile(object: &Map<String, Value>) -> Result<(), RpcFailure> {
    if let Some(profile) = object.get("profile_version") {
        if profile.as_str() != Some(PROFILE_VERSION) {
            return Err(application_failure(
                "unsupported_profile_version",
                "FAIP profile must be 1.0",
                None,
            ));
        }
    }
    Ok(())
}

const RESOURCE_DATA: [(&str, &str, &str, &str); 4] = [
    (
        "fare.resource.schema.decision",
        "fare://v1/schemas/decision",
        "application/schema+json",
        include_str!("../../../spec/decision.schema.json"),
    ),
    (
        "fare.resource.schema.event",
        "fare://v1/schemas/event",
        "application/schema+json",
        include_str!("../../../spec/fare-event.schema.json"),
    ),
    (
        "fare.resource.schema.policy",
        "fare://v1/schemas/policy",
        "application/schema+json",
        include_str!("../../../spec/policy.schema.json"),
    ),
    (
        "fare.resource.taxonomy",
        "fare://v1/taxonomy",
        "text/markdown",
        include_str!("../../../docs/FARE-TAXONOMY.md"),
    ),
];

fn read_resource(params: &Value) -> RpcResult {
    let object = strict_object(params, &["uri"])?;
    let uri = required_text(object, "uri")?;
    let (_, _, mime_type, text) = RESOURCE_DATA
        .iter()
        .find(|(_, id, _, _)| *id == uri)
        .ok_or_else(|| application_failure("not_found", "resource does not exist", None))?;
    Ok(json!({"contents": [{"uri": uri, "mimeType": mime_type, "text": text}]}))
}

fn tool_definitions() -> Vec<Value> {
    let digest = json!({"type": "string", "pattern": "^sha256:[0-9a-f]{64}$"});
    [
        (
            "fare.explain",
            "Build the causal proof graph for an exact M1 decision.",
        ),
        (
            "fare.policy.compile",
            "Compile an authored M1 policy into deterministic FSIR.",
        ),
        (
            "fare.policy.validate",
            "Validate an authored M1 policy without side effects.",
        ),
        (
            "fare.solve",
            "Compute an exact M1 fare decision at an explicit time.",
        ),
    ]
    .into_iter()
    .map(|(name, description)| {
        let mut input_schema = json!({
            "type": "object",
            "required": ["policy"],
            "properties": {
                "policy": {"oneOf": [{"type": "object"}, {"type": "string"}]},
                "format": {"enum": ["json", "yaml"]},
                "profile_version": {"const": PROFILE_VERSION}
            },
            "additionalProperties": false
        });
        if matches!(name, "fare.solve" | "fare.explain") {
            input_schema["required"] = json!(["policy", "events", "evaluation_time"]);
            input_schema["properties"]["events"] = json!({"type": "array"});
            input_schema["properties"]["evaluation_time"] = json!({"type": "string"});
        }
        json!({
            "name": name,
            "description": description,
            "inputSchema": input_schema,
            "outputSchema": {
                "type": "object",
                "required": ["profile_version", "protocol", "operation", "request_digest", "result_digest", "status", "media_type", "payload"],
                "properties": {
                    "profile_version": {"const": PROFILE_VERSION},
                    "protocol": {"const": {"name": "mcp", "version": MCP_VERSION}},
                    "operation": {"const": name},
                    "request_digest": digest,
                    "result_digest": digest,
                    "status": {"enum": ["success", "error"]},
                    "media_type": {"enum": [SUCCESS_MEDIA, ERROR_MEDIA]},
                    "payload": {"type": "object"}
                },
                "additionalProperties": false
            },
            "annotations": {"readOnlyHint": true, "destructiveHint": false, "openWorldHint": false}
        })
    })
    .collect()
}

fn resource_definitions() -> Vec<Value> {
    RESOURCE_DATA
        .iter()
        .map(|(name, uri, mime, _)| json!({"name": name, "uri": uri, "mimeType": mime}))
        .collect()
}

fn envelope(operation: &str, status: &str, arguments: &Value, payload: Value) -> RpcResult {
    let mut envelope = json!({
        "profile_version": PROFILE_VERSION,
        "protocol": {"name": "mcp", "version": MCP_VERSION},
        "operation": operation,
        "request_digest": digest_json(arguments).map_err(internal_failure)?,
        "result_digest": digest_json(&payload).map_err(internal_failure)?,
        "status": status,
        "media_type": if status == "success" { SUCCESS_MEDIA } else { ERROR_MEDIA },
    });
    envelope["payload"] = payload;
    Ok(envelope)
}

fn strict_object<'a>(
    value: &'a Value,
    allowed: &[&str],
) -> Result<&'a Map<String, Value>, RpcFailure> {
    let object = value
        .as_object()
        .ok_or_else(|| application_failure("invalid_argument", "params must be an object", None))?;
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(validation(
            &format!("/{key}"),
            "additional_property",
            "unknown field",
        ));
    }
    Ok(object)
}

fn required_text<'a>(object: &'a Map<String, Value>, key: &str) -> Result<&'a str, RpcFailure> {
    object
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            validation(
                &format!("/{key}"),
                "required",
                &format!("{key} is required"),
            )
        })
}

fn reject_float_money(value: &Value, pointer: &str) -> Result<(), RpcFailure> {
    match value {
        Value::Object(object) => {
            for (key, child) in object {
                if matches!(key.as_str(), "minor_units" | "amount_minor")
                    && child.as_i64().is_none()
                {
                    return Err(validation(
                        &format!("{pointer}/{key}"),
                        "integer",
                        "money must use integer minor units",
                    ));
                }
                reject_float_money(child, &format!("{pointer}/{key}"))?;
            }
        }
        Value::Array(array) => {
            for (index, child) in array.iter().enumerate() {
                reject_float_money(child, &format!("{pointer}/{index}"))?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn has_offset(value: &str) -> bool {
    value.ends_with('Z')
        || value
            .get(10..)
            .is_some_and(|tail| tail.contains('+') || tail.rfind('-').is_some())
}

fn policy_error(error: &policy_core::CompileError) -> RpcFailure {
    let issues = error.issues().iter().map(|issue| json!({
        "code": issue.code(), "message": issue.message(), "json_pointer": issue.json_pointer(), "taxonomy_id": issue.taxonomy_id()
    })).collect::<Vec<_>>();
    application_failure(
        "validation_failed",
        &error.to_string(),
        Some(json!({
            "code": "validation_failed", "message": error.to_string(), "issues": issues, "retryable": false
        })),
    )
}

fn validation(pointer: &str, code: &str, message: &str) -> RpcFailure {
    application_failure(
        "validation_failed",
        message,
        Some(json!({
            "code": "validation_failed", "message": message,
            "issues": [{"code": code, "message": message, "json_pointer": pointer}], "retryable": false
        })),
    )
}

fn application_failure(code: &str, message: &str, data: Option<Value>) -> RpcFailure {
    (
        -32000,
        format!("{code}: {message}"),
        data.or_else(|| Some(json!({"code": code, "message": message, "retryable": false}))),
    )
}

fn internal_failure(error: impl std::fmt::Display) -> RpcFailure {
    application_failure("internal", &error.to_string(), None)
}

fn rpc_error(id: Option<&Value>, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut error = json!({"code": code, "message": message});
    if let Some(data) = data {
        error["data"] = data;
    }
    json!({"jsonrpc": "2.0", "id": id, "error": error})
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    bytes.iter().fold(
        String::with_capacity(bytes.len() * 2),
        |mut output, byte| {
            let _ = write!(output, "{byte:02x}");
            output
        },
    )
}
