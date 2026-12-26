//! Domain-neutral M1 policy compiler for P-01, P-02, J-03, W-01, and C-05.
//!
//! Compilation is deterministic and operates only on caller-supplied bytes and embedded data. It
//! performs no filesystem, network, environment, random, or wall-clock access.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::sync::LazyLock;

use jsonschema::error::ValidationErrorKind;
use jsonschema::Draft;
use money::CurrencyCode;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Number, Value};
use sha2::{Digest, Sha256};
use timebase::{Instant, TimeZoneDatabase, UtcOffset};
use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser};
use yaml_rust2::scanner::Marker;

const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
const IR_PREFIX: &[u8; 6] = b"FSIR\0\x01";
const POLICY_SCHEMA: &str = include_str!("../../../spec/policy.schema.json");

/// The crate's semantic API version.
pub const API_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Authored source representation supplied to the pure compiler.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceFormat {
    /// Strict UTF-8 JSON using the Fare Solver canonical-JSON numeric profile.
    Json,
    /// YAML decoded into the strict authored JSON data model.
    Yaml,
}

/// Stable category for a policy compilation issue.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueKind {
    /// Malformed source, invalid value, or failed semantic validation.
    InvalidPolicy,
    /// Valid authored construct outside the `real-time-m1` compiler profile.
    UnsupportedFeature,
}

/// One stable machine-readable policy compilation issue.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct CompileIssue {
    code: String,
    kind: IssueKind,
    message: String,
    json_pointer: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    taxonomy_id: Option<String>,
}

impl CompileIssue {
    /// Stable uppercase issue code.
    #[must_use]
    pub fn code(&self) -> &str {
        &self.code
    }

    /// Broad issue category.
    #[must_use]
    pub const fn kind(&self) -> IssueKind {
        self.kind
    }

    /// Human-readable issue description.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// RFC 6901 pointer into the authored policy.
    #[must_use]
    pub fn json_pointer(&self) -> &str {
        &self.json_pointer
    }

    /// Relevant fare taxonomy ID, when applicable.
    #[must_use]
    pub fn taxonomy_id(&self) -> Option<&str> {
        self.taxonomy_id.as_deref()
    }
}

/// Exact, ordered compilation failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompileError {
    issues: Vec<CompileIssue>,
}

impl CompileError {
    /// Issues ordered by JSON pointer and then stable code.
    #[must_use]
    pub fn issues(&self) -> &[CompileIssue] {
        &self.issues
    }

    /// Serialize the error envelope as compact deterministic JSON.
    ///
    /// # Errors
    ///
    /// Returns an error only if the statically serializable envelope cannot be represented.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(&ErrorEnvelope {
            error: "policy_compile_failed",
            issues: &self.issues,
        })
    }

    fn new(mut issues: Vec<CompileIssue>) -> Self {
        issues.sort_by(|left, right| {
            (&left.json_pointer, &left.code, &left.message).cmp(&(
                &right.json_pointer,
                &right.code,
                &right.message,
            ))
        });
        issues.dedup();
        Self { issues }
    }

    fn one(issue: CompileIssue) -> Self {
        Self::new(vec![issue])
    }
}

impl Display for CompileError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "policy compilation failed with {} issue(s)",
            self.issues.len()
        )
    }
}

impl Error for CompileError {}

#[derive(Serialize)]
struct ErrorEnvelope<'a> {
    error: &'static str,
    issues: &'a [CompileIssue],
}

/// Solver resource bounds derived from one compiled policy.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ResourceCertificate {
    profile: String,
    price_schedule_count: u32,
    product_count: u32,
    zone_price_entry_count: u32,
    window_count: u32,
    cap_count: u32,
    transfer_rule_count: u32,
    grant_action_count: u32,
    max_candidates_per_obligation: u32,
    max_transfer_state_entries: u32,
    max_ledger_entries_per_event: u32,
}

impl ResourceCertificate {
    /// Certified solver profile.
    #[must_use]
    pub fn profile(&self) -> &str {
        &self.profile
    }

    /// Exact number of compiled price schedules.
    #[must_use]
    pub const fn price_schedule_count(&self) -> u32 {
        self.price_schedule_count
    }

    /// Exact number of candidate products.
    #[must_use]
    pub const fn product_count(&self) -> u32 {
        self.product_count
    }

    /// Exact number of compiled zone-price entries.
    #[must_use]
    pub const fn zone_price_entry_count(&self) -> u32 {
        self.zone_price_entry_count
    }

    /// Exact number of stateful policy windows.
    #[must_use]
    pub const fn window_count(&self) -> u32 {
        self.window_count
    }

    /// Exact number of active cap rules.
    #[must_use]
    pub const fn cap_count(&self) -> u32 {
        self.cap_count
    }

    /// Exact number of transfer rules.
    #[must_use]
    pub const fn transfer_rule_count(&self) -> u32 {
        self.transfer_rule_count
    }

    /// Exact number of cap actions that can grant an entitlement.
    #[must_use]
    pub const fn grant_action_count(&self) -> u32 {
        self.grant_action_count
    }

    /// Maximum products considered for one obligation.
    #[must_use]
    pub const fn max_candidates_per_obligation(&self) -> u32 {
        self.max_candidates_per_obligation
    }

    /// Maximum retained transfer-state entries across all J-03 rules.
    #[must_use]
    pub const fn max_transfer_state_entries(&self) -> u32 {
        self.max_transfer_state_entries
    }

    /// Maximum ledger entries one ordinary event can generate in this profile.
    #[must_use]
    pub const fn max_ledger_entries_per_event(&self) -> u32 {
        self.max_ledger_entries_per_event
    }
}

/// Successfully compiled immutable policy artifact.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompiledPolicy {
    ir: Vec<u8>,
    authored_policy_digest: String,
    compiled_ir_digest: String,
    certificate: ResourceCertificate,
}

impl CompiledPolicy {
    /// Load and validate a self-identifying deterministic FSIR artifact.
    ///
    /// # Errors
    ///
    /// Returns a machine-readable policy error when the prefix, authored digest, or embedded
    /// resource certificate is absent or malformed.
    pub fn from_ir(ir: &[u8]) -> Result<Self, CompileError> {
        let body = ir.strip_prefix(IR_PREFIX).ok_or_else(|| {
            CompileError::one(invalid(
                "INVALID_COMPILED_IR",
                "",
                "compiled IR prefix is invalid",
                None,
            ))
        })?;
        let value: Value = serde_json::from_slice(body).map_err(|error| {
            CompileError::one(invalid("INVALID_COMPILED_IR", "", error.to_string(), None))
        })?;
        let authored_policy_digest = value
            .get("authored_policy_digest")
            .and_then(Value::as_str)
            .filter(|digest| valid_digest(digest))
            .ok_or_else(|| {
                CompileError::one(invalid(
                    "INVALID_COMPILED_IR",
                    "/authored_policy_digest",
                    "compiled IR authored policy digest is invalid",
                    None,
                ))
            })?
            .to_owned();
        let certificate: ResourceCertificate = serde_json::from_value(
            value.get("resource_certificate").cloned().ok_or_else(|| {
                CompileError::one(invalid(
                    "INVALID_COMPILED_IR",
                    "/resource_certificate",
                    "compiled IR resource certificate is absent",
                    None,
                ))
            })?,
        )
        .map_err(|error| {
            CompileError::one(invalid(
                "INVALID_COMPILED_IR",
                "/resource_certificate",
                error.to_string(),
                None,
            ))
        })?;
        Ok(Self {
            ir: ir.to_vec(),
            authored_policy_digest,
            compiled_ir_digest: digest_bytes(ir),
            certificate,
        })
    }

    /// Exact deterministic compiled IR bytes.
    #[must_use]
    pub fn ir(&self) -> &[u8] {
        &self.ir
    }

    /// SHA-256 of the validated canonical authored policy.
    #[must_use]
    pub fn authored_policy_digest(&self) -> &str {
        &self.authored_policy_digest
    }

    /// SHA-256 of the exact compiled IR bytes.
    #[must_use]
    pub fn compiled_ir_digest(&self) -> &str {
        &self.compiled_ir_digest
    }

    /// Derived resource certificate embedded in the IR.
    #[must_use]
    pub const fn certificate(&self) -> &ResourceCertificate {
        &self.certificate
    }

    /// Serialize digests, byte length, and certificate for CLI/API boundaries.
    ///
    /// # Errors
    ///
    /// Returns an error only if the statically serializable metadata cannot be represented.
    pub fn metadata_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(&MetadataEnvelope {
            authored_policy_digest: &self.authored_policy_digest,
            compiled_ir_digest: &self.compiled_ir_digest,
            ir_bytes: self.ir.len(),
            resource_certificate: &self.certificate,
        })
    }
}

#[derive(Serialize)]
struct MetadataEnvelope<'a> {
    authored_policy_digest: &'a str,
    compiled_ir_digest: &'a str,
    ir_bytes: usize,
    resource_certificate: &'a ResourceCertificate,
}

/// Compile strict JSON policy bytes into M1 IR.
///
/// # Errors
///
/// Returns ordered typed issues for malformed, semantically invalid, or unsupported policies.
pub fn compile_json(source: &[u8]) -> Result<CompiledPolicy, CompileError> {
    compile(source, SourceFormat::Json)
}

/// Compile YAML policy bytes into M1 IR after strict JSON-data-model decoding.
///
/// # Errors
///
/// Returns ordered typed issues for malformed, semantically invalid, or unsupported policies.
pub fn compile_yaml(source: &[u8]) -> Result<CompiledPolicy, CompileError> {
    compile(source, SourceFormat::Yaml)
}

/// Compile policy bytes of an explicit source format into M1 IR.
///
/// # Errors
///
/// Returns ordered typed issues for malformed, semantically invalid, or unsupported policies.
pub fn compile(source: &[u8], format: SourceFormat) -> Result<CompiledPolicy, CompileError> {
    let value = parse_source(source, format)?;
    validate_policy_schema(&value)?;
    let policy: AuthoredPolicy = serde_json::from_value(value.clone()).map_err(|error| {
        CompileError::one(invalid(
            "INVALID_POLICY_SHAPE",
            "",
            format!("authored policy does not match the required shape: {error}"),
            None,
        ))
    })?;
    let normalized = normalize_policy(&policy)?;
    let authored_bytes = canonical_json(&value).map_err(CompileError::one)?;
    let authored_policy_digest = digest_bytes(&authored_bytes);
    let certificate = derive_certificate(&normalized)?;
    let mut ir_value = normalized.ir_value;
    let Value::Object(ref mut object) = ir_value else {
        return Err(CompileError::one(invalid(
            "INTERNAL_IR_SHAPE",
            "",
            "compiled IR root is not an object",
            None,
        )));
    };
    object.insert(
        "authored_policy_digest".to_owned(),
        Value::String(authored_policy_digest.clone()),
    );
    object.insert(
        "resource_certificate".to_owned(),
        serde_json::to_value(&certificate).map_err(|error| {
            CompileError::one(invalid(
                "INTERNAL_IR_SERIALIZATION",
                "",
                error.to_string(),
                None,
            ))
        })?,
    );
    let mut ir = Vec::from(IR_PREFIX.as_slice());
    ir.extend(canonical_json(&ir_value).map_err(CompileError::one)?);
    let compiled_ir_digest = digest_bytes(&ir);
    Ok(CompiledPolicy {
        ir,
        authored_policy_digest,
        compiled_ir_digest,
        certificate,
    })
}

fn parse_source(source: &[u8], format: SourceFormat) -> Result<Value, CompileError> {
    if source.starts_with(&[0xef, 0xbb, 0xbf]) {
        return Err(CompileError::one(invalid(
            "INVALID_SOURCE_ENCODING",
            "",
            "UTF-8 byte-order mark is forbidden",
            None,
        )));
    }
    let parsed = match format {
        SourceFormat::Json => serde_json::from_slice::<StrictValue>(source)
            .map(|value| value.0)
            .map_err(|error| error.to_string()),
        SourceFormat::Yaml => parse_yaml(source),
    };
    parsed.map_err(|message| {
        CompileError::one(invalid(
            "INVALID_SOURCE",
            "",
            format!("policy source cannot be decoded: {message}"),
            None,
        ))
    })
}

fn parse_yaml(source: &[u8]) -> Result<Value, String> {
    let text = std::str::from_utf8(source).map_err(|error| error.to_string())?;
    let mut tag_detector = YamlTagDetector::default();
    Parser::new_from_str(text)
        .load(&mut tag_detector, true)
        .map_err(|error| error.to_string())?;
    if let Some((line, column)) = tag_detector.first_tag {
        return Err(format!(
            "YAML tags are forbidden (tag at line {line}, column {column})"
        ));
    }
    let yaml =
        serde_yaml::from_slice::<serde_yaml::Value>(source).map_err(|error| error.to_string())?;
    validate_yaml_value(&yaml, "")?;
    serde_yaml::from_slice::<StrictValue>(source)
        .map(|value| value.0)
        .map_err(|error| error.to_string())
}

#[derive(Default)]
struct YamlTagDetector {
    first_tag: Option<(usize, usize)>,
}

impl MarkedEventReceiver for YamlTagDetector {
    fn on_event(&mut self, event: Event, marker: Marker) {
        let has_tag = match event {
            Event::Scalar(_, _, _, tag)
            | Event::SequenceStart(_, tag)
            | Event::MappingStart(_, tag) => tag.is_some(),
            _ => false,
        };
        if has_tag && self.first_tag.is_none() {
            self.first_tag = Some((marker.line(), marker.col()));
        }
    }
}

fn validate_yaml_value(value: &serde_yaml::Value, path: &str) -> Result<(), String> {
    match value {
        serde_yaml::Value::Null | serde_yaml::Value::Bool(_) | serde_yaml::Value::String(_) => {
            Ok(())
        }
        serde_yaml::Value::Number(number) => {
            let valid = number
                .as_i64()
                .is_some_and(|value| (-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&value))
                || number
                    .as_u64()
                    .is_some_and(|value| value <= MAX_SAFE_INTEGER as u64);
            if valid {
                Ok(())
            } else {
                Err(format!(
                    "YAML number at {path:?} is not an I-JSON safe integer"
                ))
            }
        }
        serde_yaml::Value::Sequence(values) => {
            for (index, item) in values.iter().enumerate() {
                validate_yaml_value(item, &format!("{path}/{index}"))?;
            }
            Ok(())
        }
        serde_yaml::Value::Mapping(mapping) => {
            for (key, item) in mapping {
                let serde_yaml::Value::String(key) = key else {
                    return Err(format!("YAML mapping key at {path:?} is not a string"));
                };
                validate_yaml_value(item, &format!("{path}/{}", escape_pointer(key)))?;
            }
            Ok(())
        }
        serde_yaml::Value::Tagged(_) => Err(format!("YAML tag at {path:?} is forbidden")),
    }
}

fn build_policy_validator() -> Result<jsonschema::Validator, CompileError> {
    let schema: Value = serde_json::from_str(POLICY_SCHEMA).map_err(|error| {
        CompileError::one(invalid(
            "INTERNAL_POLICY_SCHEMA",
            "",
            format!("embedded policy schema cannot be decoded: {error}"),
            None,
        ))
    })?;
    jsonschema::options()
        .with_draft(Draft::Draft202012)
        .should_validate_formats(true)
        .build(&schema)
        .map_err(|error| {
            CompileError::one(invalid(
                "INTERNAL_POLICY_SCHEMA",
                "",
                format!("embedded policy schema cannot be compiled: {error}"),
                None,
            ))
        })
}

fn validate_policy_schema(value: &Value) -> Result<(), CompileError> {
    static VALIDATOR: LazyLock<Result<jsonschema::Validator, CompileError>> =
        LazyLock::new(build_policy_validator);
    let validator = VALIDATOR.as_ref().map_err(Clone::clone)?;
    // Keep diagnostics off the successful path. Only the embedded schema is shared.
    if validator.is_valid(value) {
        return Ok(());
    }

    let mut issues = Vec::new();
    if let Err(errors) = validator.validate(value) {
        for error in errors {
            let base = error.instance_path.to_string();
            match &error.kind {
                ValidationErrorKind::AdditionalProperties { unexpected }
                | ValidationErrorKind::UnevaluatedProperties { unexpected } => {
                    for property in unexpected {
                        issues.push(invalid(
                            "POLICY_SCHEMA_VIOLATION",
                            format!("{base}/{}", escape_pointer(property)),
                            format!("property {property:?} is not allowed by policy.schema.json"),
                            None,
                        ));
                    }
                }
                ValidationErrorKind::Required { property } => {
                    let pointer = property.as_str().map_or_else(
                        || base.clone(),
                        |property| format!("{base}/{}", escape_pointer(property)),
                    );
                    issues.push(invalid(
                        "POLICY_SCHEMA_VIOLATION",
                        pointer,
                        format!("required property is missing: {property}"),
                        None,
                    ));
                }
                _ => issues.push(invalid(
                    "POLICY_SCHEMA_VIOLATION",
                    base,
                    format!("authored policy violates policy.schema.json: {error}"),
                    None,
                )),
            }
        }
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(CompileError::new(issues))
    }
}

struct StrictValue(Value);

impl<'de> Deserialize<'de> for StrictValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(StrictValueVisitor)
    }
}

struct StrictValueVisitor;

impl<'de> Visitor<'de> for StrictValueVisitor {
    type Value = StrictValue;

    fn expecting(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str("strict integer-only JSON data")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::Bool(value)))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        if (-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&value) {
            Ok(StrictValue(Value::Number(Number::from(value))))
        } else {
            Err(E::custom("integer lies outside the I-JSON safe range"))
        }
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        if value > MAX_SAFE_INTEGER as u64 {
            Err(E::custom("integer lies outside the I-JSON safe range"))
        } else {
            Ok(StrictValue(Value::Number(Number::from(value))))
        }
    }

    fn visit_f64<E>(self, _value: f64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Err(E::custom("floating-point numbers are forbidden"))
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(StrictValue(Value::String(value.to_owned())))
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::String(value)))
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::Null))
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(StrictValue(Value::Null))
    }

    fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut values = Vec::new();
        while let Some(value) = sequence.next_element::<StrictValue>()? {
            values.push(value.0);
        }
        Ok(StrictValue(Value::Array(values)))
    }

    fn visit_map<A>(self, mut mapping: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut values = Map::new();
        while let Some(key) = mapping.next_key::<String>()? {
            if values.contains_key(&key) {
                return Err(de::Error::custom(format!("duplicate object name {key:?}")));
            }
            let value = mapping.next_value::<StrictValue>()?;
            values.insert(key, value.0);
        }
        Ok(StrictValue(Value::Object(values)))
    }
}

#[derive(Deserialize)]
struct AuthoredPolicy {
    schema_version: String,
    policy_id: String,
    currency: String,
    timezone: String,
    tzdb_version: String,
    price_schedules: Vec<PriceScheduleInput>,
    products: Vec<ProductInput>,
    windows: Vec<WindowInput>,
    caps: Vec<CapInput>,
    journey_rules: JourneyRulesInput,
    embedded_tests: Vec<Value>,
    #[serde(default)]
    service_catalog: Option<Value>,
    #[serde(default)]
    rider_categories: Vec<Value>,
    #[serde(default)]
    holiday_calendars: Vec<Value>,
    #[serde(default)]
    promotions: Vec<Value>,
    #[serde(default)]
    clearing_rules: Vec<Value>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct PriceScheduleInput {
    id: String,
    base: BasePriceInput,
    composition_precedence: Vec<String>,
    #[serde(default)]
    service_modifiers: Vec<Value>,
    #[serde(default)]
    dynamic_source: Option<Value>,
    #[serde(default)]
    category_pricing: Option<Value>,
    #[serde(default)]
    media_pricing: Vec<Value>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct BasePriceInput {
    kind: String,
    #[serde(default)]
    price: Option<MoneyInput>,
    #[serde(default)]
    zone_selection: Option<String>,
    #[serde(default)]
    zone_prices: Vec<ZonePriceInput>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Clone, Deserialize, Serialize)]
struct MoneyInput {
    amount_minor: i64,
    currency: String,
    #[serde(flatten, skip_serializing)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct ZonePriceInput {
    zone_ids: Vec<String>,
    price: MoneyInput,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct ProductInput {
    id: String,
    kind: String,
    price_schedule_id: String,
    charging_basis: String,
    priority: u64,
    eligibility: MatcherInput,
    #[serde(default)]
    validity_window_id: Option<String>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
struct MatcherInput {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    product_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    mode_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    zone_ids: Vec<String>,
    #[serde(flatten, skip_serializing)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct WindowInput {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    start_local_time: Option<String>,
    straddle_rule: String,
    finalization_lateness_seconds: u64,
    grace_seconds: u64,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct CapInput {
    id: String,
    kind: String,
    window_id: String,
    metric: String,
    accrual_basis: AccrualBasisInput,
    scope: ScopeInput,
    nested_accumulation: Vec<Value>,
    threshold: ThresholdInput,
    on_reach: OnReachInput,
    eligibility: CapEligibilityInput,
    reversal_mode: String,
    precedence: u64,
    stacking: StackingInput,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize, Serialize)]
struct AccrualBasisInput {
    charge_value: String,
    include_penalties: bool,
    include_supplements: bool,
    #[serde(flatten, skip_serializing)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize, Serialize)]
struct ScopeInput {
    kind: String,
    #[serde(flatten, skip_serializing)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize, Serialize)]
struct ThresholdInput {
    kind: String,
    value: Option<i64>,
    currency: Option<String>,
    #[serde(flatten, skip_serializing)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize, Serialize)]
struct OnReachInput {
    kind: String,
    product_id: Option<String>,
    #[serde(flatten, skip_serializing)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize, Serialize)]
struct CapEligibilityInput {
    accrual_scope: MatcherInput,
    benefit_scope: MatcherInput,
    #[serde(flatten, skip_serializing)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize, Serialize)]
struct StackingInput {
    suspends_cap_ids: Vec<String>,
    continues_accrual_after_reach: bool,
    #[serde(flatten, skip_serializing)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct JourneyRulesInput {
    leg_reconstruction: LegReconstructionInput,
    transfers: Vec<TransferInput>,
    out_of_station_interchanges: Vec<Value>,
    incomplete_journey: IncompleteJourneyInput,
    pricing_basis: String,
    stopover: StopoverInput,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct LegReconstructionInput {
    mode: String,
    timeout_seconds: u64,
    interlining: bool,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct TransferInput {
    id: String,
    duration_seconds: u64,
    anchor: String,
    maximum_transfers: u64,
    discount: AdjustmentInput,
    allow_return_trip: bool,
    route_change_required: bool,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize, Serialize)]
struct AdjustmentInput {
    kind: String,
    price: Option<MoneyInput>,
    #[serde(flatten, skip_serializing)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct IncompleteJourneyInput {
    action: String,
    correction_reopens: bool,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
struct StopoverInput {
    maximum_dwell_seconds: u64,
    on_exceed: String,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

struct NormalizedPolicy {
    ir_value: Value,
    price_schedule_count: usize,
    product_count: usize,
    zone_price_entry_count: usize,
    window_count: usize,
    cap_count: usize,
    transfer_rule_count: usize,
    grant_action_count: usize,
    transfer_state_entries: u64,
}

#[allow(clippy::too_many_lines)]
fn normalize_policy(policy: &AuthoredPolicy) -> Result<NormalizedPolicy, CompileError> {
    let mut issues = Vec::new();
    validate_header(policy, &mut issues);
    validate_top_level_profile(policy, &mut issues);
    validate_unique_ids(
        &policy.price_schedules,
        |value| &value.id,
        "/price_schedules",
        &mut issues,
    );
    validate_unique_ids(
        &policy.products,
        |value| &value.id,
        "/products",
        &mut issues,
    );
    validate_unique_ids(&policy.windows, |value| &value.id, "/windows", &mut issues);
    validate_unique_ids(&policy.caps, |value| &value.id, "/caps", &mut issues);
    validate_unique_ids(
        &policy.journey_rules.transfers,
        |value| &value.id,
        "/journey_rules/transfers",
        &mut issues,
    );

    let schedule_ids: BTreeSet<&str> = policy
        .price_schedules
        .iter()
        .map(|value| value.id.as_str())
        .collect();
    let product_ids: BTreeSet<&str> = policy
        .products
        .iter()
        .map(|value| value.id.as_str())
        .collect();
    let window_ids: BTreeSet<&str> = policy
        .windows
        .iter()
        .map(|value| value.id.as_str())
        .collect();

    let mut schedules = Vec::new();
    let mut zone_price_entry_count = 0_usize;
    for (index, schedule) in policy.price_schedules.iter().enumerate() {
        validate_schedule(schedule, index, &policy.currency, &mut issues);
        zone_price_entry_count = zone_price_entry_count
            .checked_add(schedule.base.zone_prices.len())
            .ok_or_else(resource_overflow)?;
        schedules.push(normalize_schedule(schedule));
    }
    schedules.sort_by(value_id_order);

    let mut products = Vec::new();
    for (index, product) in policy.products.iter().enumerate() {
        validate_product(product, index, &schedule_ids, &window_ids, &mut issues);
        products.push(normalize_product(product));
    }
    products.sort_by(value_id_order);

    let mut windows = Vec::new();
    for (index, window) in policy.windows.iter().enumerate() {
        validate_window(window, index, &mut issues);
        windows.push(normalize_window(window));
    }
    windows.sort_by(value_id_order);

    let mut caps = Vec::new();
    for (index, cap) in policy.caps.iter().enumerate() {
        validate_cap(
            cap,
            index,
            &policy.currency,
            &product_ids,
            &window_ids,
            &mut issues,
        );
        caps.push(normalize_cap(cap));
    }
    caps.sort_by(value_id_order);

    validate_journey_rules(&policy.journey_rules, &policy.currency, &mut issues);
    let mut transfers: Vec<Value> = policy
        .journey_rules
        .transfers
        .iter()
        .map(normalize_transfer)
        .collect();
    transfers.sort_by(value_id_order);

    if !issues.is_empty() {
        return Err(CompileError::new(issues));
    }

    let transfer_state_entries = policy
        .journey_rules
        .transfers
        .iter()
        .try_fold(0_u64, |total, transfer| {
            total.checked_add(transfer.maximum_transfers.checked_add(1)?)
        })
        .ok_or_else(resource_overflow)?;

    let ir_value = serde_json::json!({
        "ir_version": "1",
        "profile": "real-time-m1",
        "policy_id": policy.policy_id,
        "currency": policy.currency,
        "timezone": policy.timezone,
        "tzdb_version": policy.tzdb_version,
        "price_schedules": schedules,
        "products": products,
        "windows": windows,
        "caps": caps,
        "transfers": transfers,
    });
    Ok(NormalizedPolicy {
        ir_value,
        price_schedule_count: policy.price_schedules.len(),
        product_count: policy.products.len(),
        zone_price_entry_count,
        window_count: policy.windows.len(),
        cap_count: policy.caps.len(),
        transfer_rule_count: policy.journey_rules.transfers.len(),
        grant_action_count: policy.caps.len(),
        transfer_state_entries,
    })
}

fn validate_header(policy: &AuthoredPolicy, issues: &mut Vec<CompileIssue>) {
    if policy.schema_version != "1.0" {
        issues.push(invalid(
            "UNSUPPORTED_SCHEMA_VERSION",
            "/schema_version",
            "M1 compiler requires schema_version 1.0",
            None,
        ));
    }
    if CurrencyCode::new(policy.currency.clone()).is_err() {
        issues.push(invalid(
            "INVALID_CURRENCY",
            "/currency",
            "currency must contain exactly three uppercase ASCII letters",
            Some("P-01"),
        ));
    }
    let database = if let Ok(database) = TimeZoneDatabase::load(&policy.tzdb_version) {
        Some(database)
    } else {
        issues.push(invalid(
            "UNKNOWN_TZDB_VERSION",
            "/tzdb_version",
            "tzdb_version is not embedded",
            Some("W-01"),
        ));
        None
    };
    if let Some(database) = database {
        let offset = UtcOffset::from_seconds(0);
        if let Ok(offset) = offset {
            let probe = Instant::from_unix_seconds(0, offset);
            if database.instant_to_local(&policy.timezone, probe).is_err() {
                issues.push(invalid(
                    "UNKNOWN_TIMEZONE",
                    "/timezone",
                    "timezone is not embedded in the selected tzdb",
                    Some("W-01"),
                ));
            }
        }
    }
    if !valid_identifier(&policy.policy_id) {
        issues.push(invalid(
            "INVALID_IDENTIFIER",
            "/policy_id",
            "policy_id has invalid wire shape",
            None,
        ));
    }
    if policy.price_schedules.is_empty() {
        issues.push(invalid(
            "MISSING_RULE",
            "/price_schedules",
            "policy requires at least one price schedule",
            Some("P-01"),
        ));
    }
    if policy.products.is_empty() {
        issues.push(invalid(
            "MISSING_RULE",
            "/products",
            "policy requires at least one product",
            Some("P-01"),
        ));
    }
    if policy.embedded_tests.is_empty() {
        issues.push(invalid(
            "MISSING_EMBEDDED_TEST",
            "/embedded_tests",
            "policy requires at least one embedded test",
            None,
        ));
    }
}

fn validate_top_level_profile(policy: &AuthoredPolicy, issues: &mut Vec<CompileIssue>) {
    unsupported_values(
        &policy.rider_categories,
        "/rider_categories",
        "P-12",
        issues,
    );
    unsupported_values(
        &policy.holiday_calendars,
        "/holiday_calendars",
        "P-08",
        issues,
    );
    unsupported_values(&policy.promotions, "/promotions", "P-15", issues);
    unsupported_values(&policy.clearing_rules, "/clearing_rules", "P-20", issues);
    unsupported_extra(&policy.extra, "", None, issues);
    let _ = (&policy.embedded_tests, &policy.service_catalog);
}

#[allow(clippy::too_many_lines)]
fn validate_schedule(
    schedule: &PriceScheduleInput,
    index: usize,
    currency: &str,
    issues: &mut Vec<CompileIssue>,
) {
    let path = format!("/price_schedules/{index}");
    unsupported_values(
        &schedule.service_modifiers,
        &format!("{path}/service_modifiers"),
        "P-06",
        issues,
    );
    unsupported_option(
        schedule.dynamic_source.as_ref(),
        &format!("{path}/dynamic_source"),
        "P-10",
        issues,
    );
    unsupported_option(
        schedule.category_pricing.as_ref(),
        &format!("{path}/category_pricing"),
        "P-12",
        issues,
    );
    unsupported_values(
        &schedule.media_pricing,
        &format!("{path}/media_pricing"),
        "P-14",
        issues,
    );
    unsupported_extra(&schedule.extra, &path, None, issues);
    let expected_precedence = [
        "base",
        "service",
        "dynamic",
        "rider_media_group",
        "promotion",
    ];
    if schedule
        .composition_precedence
        .iter()
        .map(String::as_str)
        .ne(expected_precedence)
    {
        issues.push(invalid(
            "INVALID_COMPOSITION_PRECEDENCE",
            format!("{path}/composition_precedence"),
            "composition precedence must be the schema-declared total order",
            None,
        ));
    }
    let base_path = format!("{path}/base");
    unsupported_extra(
        &schedule.base.extra,
        &base_path,
        taxonomy_for_base(&schedule.base.kind),
        issues,
    );
    match schedule.base.kind.as_str() {
        "flat" => match &schedule.base.price {
            Some(price) => {
                validate_money(price, &format!("{base_path}/price"), currency, issues);
                if schedule.base.zone_selection.is_some() || !schedule.base.zone_prices.is_empty() {
                    issues.push(invalid(
                        "CONFLICTING_FIELDS",
                        base_path.clone(),
                        "flat base price cannot also declare zone pricing fields",
                        Some("P-01"),
                    ));
                }
            }
            None => issues.push(invalid(
                "MISSING_FIELD",
                format!("{base_path}/price"),
                "flat base price requires price",
                Some("P-01"),
            )),
        },
        "zone" => {
            if schedule.base.price.is_some() {
                issues.push(invalid(
                    "CONFLICTING_FIELDS",
                    format!("{base_path}/price"),
                    "zone base price cannot also declare a flat price",
                    Some("P-02"),
                ));
            }
            if schedule.base.zone_selection.as_deref() != Some("highest_zone") {
                issues.push(unsupported(
                    format!("{base_path}/zone_selection"),
                    "P-02",
                    "M1 supports only highest_zone selection",
                ));
            }
            if schedule.base.zone_prices.is_empty() {
                issues.push(invalid(
                    "MISSING_FIELD",
                    format!("{base_path}/zone_prices"),
                    "zone pricing requires at least one entry",
                    Some("P-02"),
                ));
            }
            let mut seen = BTreeSet::new();
            for (entry_index, entry) in schedule.base.zone_prices.iter().enumerate() {
                let entry_path = format!("{base_path}/zone_prices/{entry_index}");
                unsupported_extra(&entry.extra, &entry_path, Some("P-02"), issues);
                validate_id_set(&entry.zone_ids, &format!("{entry_path}/zone_ids"), issues);
                let mut zones = entry.zone_ids.clone();
                zones.sort();
                if !seen.insert(zones) {
                    issues.push(invalid(
                        "DUPLICATE_ZONE_PRICE",
                        entry_path.clone(),
                        "zone price selector is duplicated",
                        Some("P-02"),
                    ));
                }
                validate_money(
                    &entry.price,
                    &format!("{entry_path}/price"),
                    currency,
                    issues,
                );
            }
        }
        other => issues.push(unsupported(
            format!("{base_path}/kind"),
            taxonomy_for_base(other).unwrap_or("P-01"),
            format!("base price kind {other:?} is outside M1"),
        )),
    }
}

fn validate_product(
    product: &ProductInput,
    index: usize,
    schedule_ids: &BTreeSet<&str>,
    window_ids: &BTreeSet<&str>,
    issues: &mut Vec<CompileIssue>,
) {
    let path = format!("/products/{index}");
    for key in product.extra.keys() {
        let taxonomy = match key.as_str() {
            "group_terms" => "P-13",
            "penalty_terms" => "P-16",
            "balance_terms" => "P-18",
            "supplement_product_ids" => "P-06",
            "through_operator_ids" => "P-20",
            "settlement_party_id" => "P-21",
            _ => "G-03",
        };
        issues.push(unsupported(
            format!("{path}/{}", escape_pointer(key)),
            taxonomy,
            format!("field {key:?} is outside the M1 profile"),
        ));
    }
    validate_matcher(&product.eligibility, &format!("{path}/eligibility"), issues);
    if !matches!(product.kind.as_str(), "single" | "pass") {
        issues.push(unsupported(
            format!("{path}/kind"),
            taxonomy_for_product(&product.kind),
            format!("product kind {:?} is outside M1", product.kind),
        ));
    }
    if (product.kind == "single" && product.charging_basis != "boarding")
        || (product.kind == "pass" && product.charging_basis != "journey")
    {
        issues.push(unsupported(
            format!("{path}/charging_basis"),
            "J-06",
            "M1 single/pass charging basis is boarding/journey respectively",
        ));
    }
    if !schedule_ids.contains(product.price_schedule_id.as_str()) {
        issues.push(invalid(
            "UNKNOWN_REFERENCE",
            format!("{path}/price_schedule_id"),
            "product references an unknown price schedule",
            Some("P-01"),
        ));
    }
    if product.kind == "pass" {
        match product.validity_window_id.as_deref() {
            Some(id) if window_ids.contains(id) => {}
            Some(_) => issues.push(invalid(
                "UNKNOWN_REFERENCE",
                format!("{path}/validity_window_id"),
                "pass references an unknown validity window",
                Some("P-17"),
            )),
            None => issues.push(invalid(
                "MISSING_FIELD",
                format!("{path}/validity_window_id"),
                "pass requires a validity window",
                Some("P-17"),
            )),
        }
    }
    if product.priority > u64::from(u32::MAX) {
        issues.push(invalid(
            "RESOURCE_LIMIT_EXCEEDED",
            format!("{path}/priority"),
            "priority exceeds the M1 IR representation",
            None,
        ));
    }
}

fn validate_window(window: &WindowInput, index: usize, issues: &mut Vec<CompileIssue>) {
    let path = format!("/windows/{index}");
    unsupported_extra(&window.extra, &path, Some("W-01"), issues);
    if window.kind != "service_day" {
        issues.push(unsupported(
            format!("{path}/type"),
            taxonomy_for_window(&window.kind),
            format!("window type {:?} is outside M1", window.kind),
        ));
    }
    match window.start_local_time.as_deref() {
        Some(value) if valid_local_time(value) => {}
        Some(_) => issues.push(invalid(
            "INVALID_LOCAL_TIME",
            format!("{path}/start_local_time"),
            "service-day start must be HH:MM or HH:MM:SS",
            Some("W-01"),
        )),
        None => issues.push(invalid(
            "MISSING_FIELD",
            format!("{path}/start_local_time"),
            "service-day window requires start_local_time",
            Some("W-01"),
        )),
    }
    if !matches!(
        window.straddle_rule.as_str(),
        "obligation_start" | "obligation_end" | "split"
    ) {
        issues.push(invalid(
            "INVALID_STRADDLE_RULE",
            format!("{path}/straddle_rule"),
            "unknown straddle rule",
            Some("W-12"),
        ));
    }
}

#[allow(clippy::too_many_lines)]
fn validate_cap(
    cap: &CapInput,
    index: usize,
    currency: &str,
    product_ids: &BTreeSet<&str>,
    window_ids: &BTreeSet<&str>,
    issues: &mut Vec<CompileIssue>,
) {
    let path = format!("/caps/{index}");
    unsupported_extra(&cap.extra, &path, Some("C-05"), issues);
    if cap.kind != "cap" {
        issues.push(unsupported(
            format!("{path}/kind"),
            "C-10",
            "deductibles are outside M1",
        ));
    }
    if cap.metric != "spend" {
        issues.push(unsupported(
            format!("{path}/metric"),
            "C-01",
            "M1 caps measure spend",
        ));
    }
    unsupported_extra(
        &cap.accrual_basis.extra,
        &format!("{path}/accrual_basis"),
        Some("C-02"),
        issues,
    );
    if cap.accrual_basis.charge_value != "paid"
        || cap.accrual_basis.include_penalties
        || !cap.accrual_basis.include_supplements
    {
        issues.push(unsupported(
            format!("{path}/accrual_basis"),
            "C-02",
            "M1 cap accrual is paid value, excludes penalties, and includes supplements",
        ));
    }
    unsupported_extra(
        &cap.scope.extra,
        &format!("{path}/scope"),
        Some("C-03"),
        issues,
    );
    if cap.scope.kind != "fare_account" {
        issues.push(unsupported(
            format!("{path}/scope/kind"),
            "C-03",
            "M1 cap scope is fare_account",
        ));
    }
    if !cap.nested_accumulation.is_empty() {
        issues.push(unsupported(
            format!("{path}/nested_accumulation"),
            "C-04",
            "nested caps are outside M1",
        ));
    }
    if !window_ids.contains(cap.window_id.as_str()) {
        issues.push(invalid(
            "UNKNOWN_REFERENCE",
            format!("{path}/window_id"),
            "cap references an unknown window",
            Some("W-01"),
        ));
    }
    unsupported_extra(
        &cap.threshold.extra,
        &format!("{path}/threshold"),
        Some("C-06"),
        issues,
    );
    if cap.threshold.kind != "fixed" {
        issues.push(unsupported(
            format!("{path}/threshold/kind"),
            "C-06",
            "threshold levels are outside M1",
        ));
    }
    if cap.threshold.value.is_none_or(|value| value < 0) {
        issues.push(invalid(
            "INVALID_THRESHOLD",
            format!("{path}/threshold/value"),
            "fixed spend threshold must be a non-negative integer",
            Some("C-06"),
        ));
    }
    if cap.threshold.currency.as_deref() != Some(currency) {
        issues.push(invalid(
            "CURRENCY_MISMATCH",
            format!("{path}/threshold/currency"),
            "cap threshold currency differs from policy currency",
            Some("C-06"),
        ));
    }
    unsupported_extra(
        &cap.on_reach.extra,
        &format!("{path}/on_reach"),
        Some("C-05"),
        issues,
    );
    if cap.on_reach.kind != "grant_product" {
        issues.push(unsupported(
            format!("{path}/on_reach/kind"),
            "C-05",
            "M1 cap action is grant_product",
        ));
    }
    match cap.on_reach.product_id.as_deref() {
        Some(id) if product_ids.contains(id) => {}
        Some(_) => issues.push(invalid(
            "UNKNOWN_REFERENCE",
            format!("{path}/on_reach/product_id"),
            "grant action references an unknown product",
            Some("C-05"),
        )),
        None => issues.push(invalid(
            "MISSING_FIELD",
            format!("{path}/on_reach/product_id"),
            "grant_product requires product_id",
            Some("C-05"),
        )),
    }
    unsupported_extra(
        &cap.eligibility.extra,
        &format!("{path}/eligibility"),
        Some("C-07"),
        issues,
    );
    validate_matcher(
        &cap.eligibility.accrual_scope,
        &format!("{path}/eligibility/accrual_scope"),
        issues,
    );
    validate_matcher(
        &cap.eligibility.benefit_scope,
        &format!("{path}/eligibility/benefit_scope"),
        issues,
    );
    for (product_index, id) in cap.eligibility.accrual_scope.product_ids.iter().enumerate() {
        if !product_ids.contains(id.as_str()) {
            issues.push(invalid(
                "UNKNOWN_REFERENCE",
                format!("{path}/eligibility/accrual_scope/product_ids/{product_index}"),
                "cap accrual scope references an unknown product",
                Some("C-07"),
            ));
        }
    }
    for (product_index, id) in cap.eligibility.benefit_scope.product_ids.iter().enumerate() {
        if !product_ids.contains(id.as_str()) {
            issues.push(invalid(
                "UNKNOWN_REFERENCE",
                format!("{path}/eligibility/benefit_scope/product_ids/{product_index}"),
                "cap benefit scope references an unknown product",
                Some("C-07"),
            ));
        }
    }
    if cap.reversal_mode != "replay_until_finalized" {
        issues.push(unsupported(
            format!("{path}/reversal_mode"),
            "C-08",
            "post-finalization revision is outside M1",
        ));
    }
    unsupported_extra(
        &cap.stacking.extra,
        &format!("{path}/stacking"),
        Some("C-09"),
        issues,
    );
    if !cap.stacking.suspends_cap_ids.is_empty() || cap.stacking.continues_accrual_after_reach {
        issues.push(unsupported(
            format!("{path}/stacking"),
            "C-09",
            "cap stacking interactions are outside M1",
        ));
    }
    if cap.precedence > u64::from(u32::MAX) {
        issues.push(invalid(
            "RESOURCE_LIMIT_EXCEEDED",
            format!("{path}/precedence"),
            "precedence exceeds the M1 IR representation",
            None,
        ));
    }
}

#[allow(clippy::too_many_lines)]
fn validate_journey_rules(
    journey: &JourneyRulesInput,
    currency: &str,
    issues: &mut Vec<CompileIssue>,
) {
    unsupported_extra(&journey.extra, "/journey_rules", Some("J-03"), issues);
    unsupported_extra(
        &journey.leg_reconstruction.extra,
        "/journey_rules/leg_reconstruction",
        Some("J-02"),
        issues,
    );
    if journey.leg_reconstruction.mode != "single_tap" || journey.leg_reconstruction.interlining {
        issues.push(unsupported(
            "/journey_rules/leg_reconstruction",
            "J-02",
            "M1 reconstruction is non-interlined single_tap",
        ));
    }
    if journey.leg_reconstruction.timeout_seconds == 0 {
        issues.push(invalid(
            "INVALID_DURATION",
            "/journey_rules/leg_reconstruction/timeout_seconds",
            "timeout must be positive",
            Some("J-02"),
        ));
    }
    if !journey.out_of_station_interchanges.is_empty() {
        issues.push(unsupported(
            "/journey_rules/out_of_station_interchanges",
            "J-04",
            "out-of-station interchanges are outside M1",
        ));
    }
    unsupported_extra(
        &journey.incomplete_journey.extra,
        "/journey_rules/incomplete_journey",
        Some("J-05"),
        issues,
    );
    if journey.incomplete_journey.action != "reject" {
        issues.push(unsupported(
            "/journey_rules/incomplete_journey/action",
            "J-05",
            "M1 rejects incomplete journeys",
        ));
    }
    if journey.pricing_basis != "boarding" {
        issues.push(unsupported(
            "/journey_rules/pricing_basis",
            "J-06",
            "M1 pricing basis is boarding",
        ));
    }
    unsupported_extra(
        &journey.stopover.extra,
        "/journey_rules/stopover",
        Some("J-07"),
        issues,
    );
    if journey.stopover.on_exceed != "split_journey" || journey.stopover.maximum_dwell_seconds != 0
    {
        issues.push(unsupported(
            "/journey_rules/stopover",
            "J-07",
            "M1 stopover behavior splits immediately",
        ));
    }
    let _ = journey.incomplete_journey.correction_reopens;
    for (index, transfer) in journey.transfers.iter().enumerate() {
        let path = format!("/journey_rules/transfers/{index}");
        unsupported_extra(&transfer.extra, &path, Some("J-03"), issues);
        if transfer.duration_seconds == 0 {
            issues.push(invalid(
                "INVALID_DURATION",
                format!("{path}/duration_seconds"),
                "transfer duration must be positive",
                Some("J-03"),
            ));
        }
        if transfer.anchor != "first_validation" {
            issues.push(unsupported(
                format!("{path}/anchor"),
                "J-03",
                "M1 transfer anchor is first_validation",
            ));
        }
        unsupported_extra(
            &transfer.discount.extra,
            &format!("{path}/discount"),
            Some("J-03"),
            issues,
        );
        if transfer.discount.kind != "set_price" {
            issues.push(unsupported(
                format!("{path}/discount/kind"),
                "J-03",
                "M1 transfer discount is set_price",
            ));
        }
        match &transfer.discount.price {
            Some(price) => {
                validate_money(price, &format!("{path}/discount/price"), currency, issues);
            }
            None => issues.push(invalid(
                "MISSING_FIELD",
                format!("{path}/discount/price"),
                "set_price transfer discount requires price",
                Some("J-03"),
            )),
        }
    }
}

fn normalize_schedule(schedule: &PriceScheduleInput) -> Value {
    let base = if schedule.base.kind == "flat" {
        serde_json::json!({"kind": "flat", "price": schedule.base.price})
    } else {
        let mut entries: Vec<Value> = schedule
            .base
            .zone_prices
            .iter()
            .map(|entry| {
                let mut zones = entry.zone_ids.clone();
                zones.sort();
                zones.dedup();
                serde_json::json!({"zone_ids": zones, "price": entry.price})
            })
            .collect();
        entries.sort_by_key(canonical_json);
        serde_json::json!({
            "kind": "zone",
            "zone_selection": "highest_zone",
            "zone_prices": entries,
        })
    };
    serde_json::json!({"id": schedule.id, "base": base})
}

fn normalize_product(product: &ProductInput) -> Value {
    let mut object = Map::new();
    object.insert("id".to_owned(), Value::String(product.id.clone()));
    object.insert("kind".to_owned(), Value::String(product.kind.clone()));
    object.insert(
        "price_schedule_id".to_owned(),
        Value::String(product.price_schedule_id.clone()),
    );
    object.insert(
        "charging_basis".to_owned(),
        Value::String(product.charging_basis.clone()),
    );
    object.insert(
        "priority".to_owned(),
        Value::Number(Number::from(product.priority)),
    );
    object.insert(
        "eligibility".to_owned(),
        normalize_matcher(&product.eligibility),
    );
    if let Some(id) = &product.validity_window_id {
        object.insert("validity_window_id".to_owned(), Value::String(id.clone()));
    }
    Value::Object(object)
}

fn normalize_window(window: &WindowInput) -> Value {
    serde_json::json!({
        "id": window.id,
        "type": window.kind,
        "start_local_time": window.start_local_time,
        "straddle_rule": window.straddle_rule,
        "finalization_lateness_seconds": window.finalization_lateness_seconds,
        "grace_seconds": window.grace_seconds,
    })
}

fn normalize_cap(cap: &CapInput) -> Value {
    serde_json::json!({
        "id": cap.id,
        "window_id": cap.window_id,
        "metric": "spend",
        "accrual_basis": cap.accrual_basis,
        "scope": cap.scope,
        "threshold": cap.threshold,
        "on_reach": cap.on_reach,
        "eligibility": {
            "accrual_scope": normalize_matcher(&cap.eligibility.accrual_scope),
            "benefit_scope": normalize_matcher(&cap.eligibility.benefit_scope),
        },
        "reversal_mode": cap.reversal_mode,
        "precedence": cap.precedence,
    })
}

fn normalize_transfer(transfer: &TransferInput) -> Value {
    serde_json::json!({
        "id": transfer.id,
        "duration_seconds": transfer.duration_seconds,
        "anchor": transfer.anchor,
        "maximum_transfers": transfer.maximum_transfers,
        "discount": transfer.discount,
        "allow_return_trip": transfer.allow_return_trip,
        "route_change_required": transfer.route_change_required,
    })
}

fn normalize_matcher(matcher: &MatcherInput) -> Value {
    let mut normalized = matcher.clone();
    for values in [
        &mut normalized.product_ids,
        &mut normalized.mode_ids,
        &mut normalized.zone_ids,
    ] {
        values.sort();
        values.dedup();
    }
    let mut object = Map::new();
    if !normalized.product_ids.is_empty() {
        object.insert(
            "product_ids".to_owned(),
            serde_json::json!(normalized.product_ids),
        );
    }
    if !normalized.mode_ids.is_empty() {
        object.insert(
            "mode_ids".to_owned(),
            serde_json::json!(normalized.mode_ids),
        );
    }
    if !normalized.zone_ids.is_empty() {
        object.insert(
            "zone_ids".to_owned(),
            serde_json::json!(normalized.zone_ids),
        );
    }
    Value::Object(object)
}

fn derive_certificate(policy: &NormalizedPolicy) -> Result<ResourceCertificate, CompileError> {
    let price_schedule_count = count_u32(policy.price_schedule_count)?;
    let product_count = count_u32(policy.product_count)?;
    let zone_price_entry_count = count_u32(policy.zone_price_entry_count)?;
    let window_count = count_u32(policy.window_count)?;
    let cap_count = count_u32(policy.cap_count)?;
    let transfer_rule_count = count_u32(policy.transfer_rule_count)?;
    let grant_action_count = count_u32(policy.grant_action_count)?;
    let max_transfer_state_entries =
        u32::try_from(policy.transfer_state_entries).map_err(|_| resource_overflow())?;
    let max_ledger_entries_per_event = 1_u32
        .checked_add(cap_count)
        .and_then(|value| value.checked_add(grant_action_count))
        .ok_or_else(resource_overflow)?;
    Ok(ResourceCertificate {
        profile: "real-time-m1".to_owned(),
        price_schedule_count,
        product_count,
        zone_price_entry_count,
        window_count,
        cap_count,
        transfer_rule_count,
        grant_action_count,
        max_candidates_per_obligation: product_count,
        max_transfer_state_entries,
        max_ledger_entries_per_event,
    })
}

fn count_u32(value: usize) -> Result<u32, CompileError> {
    u32::try_from(value).map_err(|_| resource_overflow())
}

fn validate_money(
    money: &MoneyInput,
    path: &str,
    policy_currency: &str,
    issues: &mut Vec<CompileIssue>,
) {
    unsupported_extra(&money.extra, path, Some("P-01"), issues);
    if money.amount_minor < 0 {
        issues.push(invalid(
            "INVALID_MONEY",
            format!("{path}/amount_minor"),
            "fare price must be non-negative",
            Some("P-01"),
        ));
    }
    if money.currency != policy_currency {
        issues.push(invalid(
            "CURRENCY_MISMATCH",
            format!("{path}/currency"),
            "money currency differs from policy currency",
            Some("P-01"),
        ));
    }
}

fn validate_matcher(matcher: &MatcherInput, path: &str, issues: &mut Vec<CompileIssue>) {
    for key in matcher.extra.keys() {
        let taxonomy = match key.as_str() {
            "operator_ids" | "network_ids" => "P-20",
            "route_ids" | "service_classes" => "P-07",
            "rider_category_ids" => "P-12",
            "media_ids" => "P-14",
            "directions" => "P-09",
            _ => "G-03",
        };
        issues.push(unsupported(
            format!("{path}/{}", escape_pointer(key)),
            taxonomy,
            format!("field {key:?} is outside the M1 profile"),
        ));
    }
    validate_id_set(&matcher.product_ids, &format!("{path}/product_ids"), issues);
    validate_id_set(&matcher.mode_ids, &format!("{path}/mode_ids"), issues);
    validate_id_set(&matcher.zone_ids, &format!("{path}/zone_ids"), issues);
    if matcher.product_ids.is_empty() && matcher.mode_ids.is_empty() && matcher.zone_ids.is_empty()
    {
        issues.push(invalid(
            "EMPTY_MATCHER",
            path,
            "matcher must contain at least one supported selector",
            None,
        ));
    }
}

fn validate_id_set(values: &[String], path: &str, issues: &mut Vec<CompileIssue>) {
    let mut seen = BTreeSet::new();
    for (index, value) in values.iter().enumerate() {
        if !valid_identifier(value) {
            issues.push(invalid(
                "INVALID_IDENTIFIER",
                format!("{path}/{index}"),
                format!("identifier {value:?} has invalid wire shape"),
                None,
            ));
        }
        if !seen.insert(value) {
            issues.push(invalid(
                "DUPLICATE_ID",
                format!("{path}/{index}"),
                format!("identifier {value:?} is duplicated"),
                None,
            ));
        }
    }
}

fn validate_unique_ids<T, F>(values: &[T], id: F, path: &str, issues: &mut Vec<CompileIssue>)
where
    F: Fn(&T) -> &str,
{
    let mut seen = BTreeMap::new();
    for (index, value) in values.iter().enumerate() {
        let identifier = id(value);
        if !valid_identifier(identifier) {
            issues.push(invalid(
                "INVALID_IDENTIFIER",
                format!("{path}/{index}/id"),
                format!("identifier {identifier:?} has invalid wire shape"),
                None,
            ));
        }
        if let Some(first) = seen.insert(identifier, index) {
            issues.push(invalid(
                "DUPLICATE_ID",
                format!("{path}/{index}/id"),
                format!("identifier {identifier:?} duplicates {path}/{first}/id"),
                None,
            ));
        }
    }
}

fn unsupported_values(
    values: &[Value],
    path: &str,
    taxonomy: &str,
    issues: &mut Vec<CompileIssue>,
) {
    if !values.is_empty() {
        issues.push(unsupported(
            path,
            taxonomy,
            "construct is outside the M1 profile",
        ));
    }
}

fn unsupported_option(
    value: Option<&Value>,
    path: &str,
    taxonomy: &str,
    issues: &mut Vec<CompileIssue>,
) {
    if value.is_some() {
        issues.push(unsupported(
            path,
            taxonomy,
            "construct is outside the M1 profile",
        ));
    }
}

fn unsupported_extra(
    values: &BTreeMap<String, Value>,
    base: &str,
    taxonomy: Option<&str>,
    issues: &mut Vec<CompileIssue>,
) {
    for key in values.keys() {
        issues.push(unsupported(
            format!("{base}/{}", escape_pointer(key)),
            taxonomy.unwrap_or("G-03"),
            format!("field {key:?} is outside the M1 profile"),
        ));
    }
}

fn unsupported(
    pointer: impl Into<String>,
    taxonomy: impl Into<String>,
    message: impl Into<String>,
) -> CompileIssue {
    CompileIssue {
        code: "UNSUPPORTED_FEATURE".to_owned(),
        kind: IssueKind::UnsupportedFeature,
        message: message.into(),
        json_pointer: pointer.into(),
        taxonomy_id: Some(taxonomy.into()),
    }
}

fn invalid(
    code: impl Into<String>,
    pointer: impl Into<String>,
    message: impl Into<String>,
    taxonomy: Option<&str>,
) -> CompileIssue {
    CompileIssue {
        code: code.into(),
        kind: IssueKind::InvalidPolicy,
        message: message.into(),
        json_pointer: pointer.into(),
        taxonomy_id: taxonomy.map(str::to_owned),
    }
}

fn resource_overflow() -> CompileError {
    CompileError::one(invalid(
        "RESOURCE_CERTIFICATE_OVERFLOW",
        "",
        "policy resource bounds exceed the M1 certificate representation",
        Some("G-03"),
    ))
}

fn taxonomy_for_base(kind: &str) -> Option<&'static str> {
    match kind {
        "flat" => Some("P-01"),
        "zone" => Some("P-02"),
        "od_matrix" => Some("P-03"),
        "distance" => Some("P-04"),
        "stop_count" => Some("P-05"),
        _ => None,
    }
}

fn taxonomy_for_window(kind: &str) -> &'static str {
    match kind {
        "service_day" => "W-01",
        "calendar_week" => "W-02",
        "calendar_month" => "W-03",
        "calendar_period" => "W-04",
        "rolling_fixed" => "W-05",
        "first_use" => "W-06",
        "set_date" => "W-07",
        "billing_cycle" => "W-08",
        "n_of_m" => "W-09",
        "nested" => "W-10",
        "rolling_calendar" => "W-11",
        _ => "G-03",
    }
}

fn taxonomy_for_product(kind: &str) -> &'static str {
    match kind {
        "supplement" => "P-06",
        "pass" => "P-17",
        "bundle" | "stored_value" => "P-18",
        "group" => "P-13",
        "penalty" => "P-16",
        "through_fare" => "P-20",
        _ => "G-03",
    }
}

fn valid_local_time(value: &str) -> bool {
    let mut parts = value.split(':');
    let hour_text = parts.next();
    let minute_text = parts.next();
    let second_text = parts.next();
    let hour = hour_text.and_then(|part| part.parse::<u8>().ok());
    let minute = minute_text.and_then(|part| part.parse::<u8>().ok());
    let second = second_text.map(|part| part.parse::<u8>().ok());
    parts.next().is_none()
        && hour_text.is_some_and(|part| part.len() == 2)
        && minute_text.is_some_and(|part| part.len() == 2)
        && second_text.is_none_or(|part| part.len() == 2)
        && hour.is_some_and(|value| value < 24)
        && minute.is_some_and(|value| value < 60)
        && second.is_none_or(|value| value.is_some_and(|value| value < 60))
}

fn valid_identifier(value: &str) -> bool {
    let mut bytes = value.bytes();
    value.len() <= 128
        && bytes
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
}

fn value_id_order(left: &Value, right: &Value) -> std::cmp::Ordering {
    let left_id = left.get("id").and_then(Value::as_str).unwrap_or("");
    let right_id = right.get("id").and_then(Value::as_str).unwrap_or("");
    left_id.cmp(right_id)
}

fn escape_pointer(value: &str) -> String {
    value.replace('~', "~0").replace('/', "~1")
}

fn canonical_json(value: &Value) -> Result<Vec<u8>, CompileIssue> {
    let mut output = Vec::new();
    write_canonical(value, &mut output)?;
    Ok(output)
}

fn write_canonical(value: &Value, output: &mut Vec<u8>) -> Result<(), CompileIssue> {
    match value {
        Value::Null => output.extend(b"null"),
        Value::Bool(true) => output.extend(b"true"),
        Value::Bool(false) => output.extend(b"false"),
        Value::Number(number) => {
            let integer = number
                .as_i64()
                .or_else(|| number.as_u64().and_then(|value| i64::try_from(value).ok()));
            let Some(integer) = integer else {
                return Err(invalid(
                    "INVALID_NUMBER",
                    "",
                    "canonical JSON permits only safe integers",
                    None,
                ));
            };
            if !(-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&integer) {
                return Err(invalid(
                    "INVALID_NUMBER",
                    "",
                    "integer lies outside the I-JSON safe range",
                    None,
                ));
            }
            output.extend(integer.to_string().as_bytes());
        }
        Value::String(string) => {
            let encoded = serde_json::to_string(string)
                .map_err(|error| invalid("INVALID_STRING", "", error.to_string(), None))?;
            output.extend(encoded.as_bytes());
        }
        Value::Array(values) => {
            output.push(b'[');
            for (index, item) in values.iter().enumerate() {
                if index > 0 {
                    output.push(b',');
                }
                write_canonical(item, output)?;
            }
            output.push(b']');
        }
        Value::Object(values) => {
            output.push(b'{');
            let mut keys: Vec<&String> = values.keys().collect();
            keys.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
            for (index, key) in keys.iter().enumerate() {
                if index > 0 {
                    output.push(b',');
                }
                write_canonical(&Value::String((*key).clone()), output)?;
                output.push(b':');
                if let Some(item) = values.get(*key) {
                    write_canonical(item, output)?;
                }
            }
            output.push(b'}');
        }
    }
    Ok(())
}

fn digest_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut result = String::with_capacity(71);
    result.push_str("sha256:");
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(result, "{byte:02x}");
    }
    result
}

fn valid_digest(value: &str) -> bool {
    value.len() == 71
        && value.starts_with("sha256:")
        && value[7..]
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}
