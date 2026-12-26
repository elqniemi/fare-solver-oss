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
use serde::de::{self, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{map::Entry, Map, Number, Value};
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
        let certificate = ResourceCertificate::deserialize(
            value.get("resource_certificate").ok_or_else(|| {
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
    let mut policy = AuthoredPolicy::deserialize(&value).map_err(|error| {
        CompileError::one(invalid(
            "INVALID_POLICY_SHAPE",
            "",
            format!("authored policy does not match the required shape: {error}"),
            None,
        ))
    })?;
    validate_and_normalize(&mut policy)?;
    let certificate = derive_certificate(&policy)?;
    let authored_policy_digest = digest_bytes(
        &serde_json::to_vec(&Canonical(&value)).map_err(|error| serialization_error(&error))?,
    );

    let ir = write_ir(&policy, &certificate, &authored_policy_digest)
        .map_err(|error| serialization_error(&error))?;
    let compiled_ir_digest = digest_bytes(&ir);
    Ok(CompiledPolicy {
        ir,
        authored_policy_digest,
        compiled_ir_digest,
        certificate,
    })
}

// FSIR keys are fixed ASCII names. The root and each rule below emit fields in JCS order.
// ResourceCertificate also has a public metadata representation with its own field order.
fn write_ir(
    policy: &AuthoredPolicy,
    certificate: &ResourceCertificate,
    authored_digest: &str,
) -> Result<Vec<u8>, serde_json::Error> {
    use serde::ser::SerializeMap;

    let mut ir = Vec::from(IR_PREFIX.as_slice());
    let mut serializer = serde_json::Serializer::new(&mut ir);
    let mut body = serializer.serialize_map(None)?;
    body.serialize_entry("authored_policy_digest", authored_digest)?;
    body.serialize_entry("caps", &policy.caps)?;
    body.serialize_entry("currency", &policy.currency)?;
    body.serialize_entry("ir_version", "1")?;
    body.serialize_entry("policy_id", &policy.policy_id)?;
    body.serialize_entry("price_schedules", &policy.price_schedules)?;
    body.serialize_entry("products", &policy.products)?;
    body.serialize_entry("profile", &certificate.profile)?;
    body.serialize_entry(
        "resource_certificate",
        &Canonical(&serde_json::to_value(certificate)?),
    )?;
    body.serialize_entry("timezone", &policy.timezone)?;
    body.serialize_entry("transfers", &policy.journey_rules.transfers)?;
    body.serialize_entry("tzdb_version", &policy.tzdb_version)?;
    body.serialize_entry("windows", &policy.windows)?;
    body.end()?;
    Ok(ir)
}

/// Parse the strict, integer-only JSON profile used by both policies and edge inputs.
///
/// # Errors
///
/// Rejects invalid JSON, duplicate keys and numbers outside the I-JSON integer range.
pub fn parse_strict_json(source: &[u8]) -> serde_json::Result<Value> {
    serde_json::from_slice::<StrictValue>(source).map(|value| value.0)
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
        SourceFormat::Json => parse_strict_json(source).map_err(|error| error.to_string()),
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
    yaml_to_json(yaml, "")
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

fn yaml_to_json(value: serde_yaml::Value, path: &str) -> Result<Value, String> {
    use serde_yaml::Value as Yaml;
    match value {
        Yaml::Null => Ok(Value::Null),
        Yaml::Bool(b) => Ok(Value::Bool(b)),
        Yaml::String(s) => Ok(Value::String(s)),
        Yaml::Number(n) => n
            .as_i64()
            .filter(|value| (-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(value))
            .map(Value::from)
            .ok_or_else(|| format!("YAML number at {path:?} is not an I-JSON safe integer")),
        Yaml::Sequence(values) => values
            .into_iter()
            .enumerate()
            .map(|(index, item)| yaml_to_json(item, &format!("{path}/{index}")))
            .collect::<Result<_, _>>()
            .map(Value::Array),
        Yaml::Mapping(mapping) => {
            let mut object = Map::new();
            for (key, item) in mapping {
                let Yaml::String(key) = key else {
                    return Err(format!("YAML mapping key at {path:?} is not a string"));
                };
                let value = yaml_to_json(item, &format!("{path}/{}", escape_pointer(&key)))?;
                object.insert(key, value);
            }
            Ok(Value::Object(object))
        }
        Yaml::Tagged(_) => Err(format!("YAML tag at {path:?} is forbidden")),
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
            match values.entry(key) {
                Entry::Vacant(slot) => {
                    slot.insert(mapping.next_value::<StrictValue>()?.0);
                }
                Entry::Occupied(slot) => {
                    let key = slot.key();
                    return Err(de::Error::custom(format!("duplicate object name {key:?}")));
                }
            }
        }
        Ok(StrictValue(Value::Object(values)))
    }
}

// Only schema-valid inputs reach this model. Keep serialized fields in canonical key order.
type ExtraFields = BTreeMap<String, Value>;

#[derive(Deserialize)]
struct AuthoredPolicy {
    #[serde(rename = "schema_version")]
    _schema_version: IgnoredAny,
    policy_id: String,
    currency: String,
    timezone: String,
    tzdb_version: String,
    price_schedules: Vec<PriceScheduleInput>,
    products: Vec<ProductInput>,
    windows: Vec<WindowInput>,
    caps: Vec<CapInput>,
    journey_rules: JourneyRulesInput,
    #[serde(rename = "embedded_tests")]
    _embedded_tests: IgnoredAny,
    #[serde(rename = "service_catalog")]
    _service_catalog: Option<IgnoredAny>,
    #[serde(flatten)]
    extra: ExtraFields,
}

#[derive(Deserialize, Serialize)]
struct PriceScheduleInput {
    base: BasePriceInput,
    id: String,
    #[serde(rename = "composition_precedence", skip_serializing)]
    _composition_precedence: IgnoredAny,
    #[serde(flatten, skip_serializing)]
    extra: ExtraFields,
}

#[derive(Deserialize, Serialize)]
struct BasePriceInput {
    kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    price: Option<MoneyInput>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    zone_prices: Vec<ZonePriceInput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    zone_selection: Option<String>,
    #[serde(flatten, skip_serializing)]
    extra: ExtraFields,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct MoneyInput {
    amount_minor: i64,
    currency: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ZonePriceInput {
    price: MoneyInput,
    zone_ids: Vec<String>,
}

#[derive(Deserialize, Serialize)]
struct ProductInput {
    charging_basis: String,
    eligibility: MatcherInput,
    id: String,
    kind: String,
    price_schedule_id: String,
    priority: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    validity_window_id: Option<String>,
    #[serde(flatten, skip_serializing)]
    extra: ExtraFields,
}

#[derive(Deserialize, Serialize)]
struct MatcherInput {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    mode_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    product_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    zone_ids: Vec<String>,
    #[serde(flatten, skip_serializing)]
    extra: ExtraFields,
}

impl MatcherInput {
    fn normalize(&mut self) {
        self.product_ids.sort_unstable();
        self.mode_ids.sort_unstable();
        self.zone_ids.sort_unstable();
    }
}

#[derive(Deserialize, Serialize)]
struct WindowInput {
    finalization_lateness_seconds: u64,
    grace_seconds: u64,
    id: String,
    start_local_time: Option<String>,
    straddle_rule: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(flatten, skip_serializing)]
    extra: ExtraFields,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CapInput {
    accrual_basis: AccrualBasisInput,
    eligibility: CapEligibilityInput,
    id: String,
    metric: String,
    on_reach: OnReachInput,
    precedence: u64,
    reversal_mode: String,
    scope: ScopeInput,
    threshold: ThresholdInput,
    window_id: String,
    #[serde(skip_serializing)]
    kind: String,
    #[serde(skip_serializing)]
    nested_accumulation: Vec<IgnoredAny>,
    #[serde(skip_serializing)]
    stacking: StackingInput,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct AccrualBasisInput {
    charge_value: String,
    include_penalties: bool,
    include_supplements: bool,
}

#[derive(Deserialize, Serialize)]
struct ScopeInput {
    kind: String,
    #[serde(flatten, skip_serializing)]
    extra: ExtraFields,
}

#[derive(Deserialize, Serialize)]
struct ThresholdInput {
    currency: Option<String>,
    kind: String,
    value: Option<i64>,
    #[serde(flatten, skip_serializing)]
    extra: ExtraFields,
}

#[derive(Deserialize, Serialize)]
struct OnReachInput {
    kind: String,
    product_id: Option<String>,
    #[serde(flatten, skip_serializing)]
    extra: ExtraFields,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CapEligibilityInput {
    accrual_scope: MatcherInput,
    benefit_scope: MatcherInput,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StackingInput {
    suspends_cap_ids: Vec<IgnoredAny>,
    continues_accrual_after_reach: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JourneyRulesInput {
    leg_reconstruction: LegReconstructionInput,
    transfers: Vec<TransferInput>,
    out_of_station_interchanges: Vec<IgnoredAny>,
    incomplete_journey: IncompleteJourneyInput,
    pricing_basis: String,
    stopover: StopoverInput,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegReconstructionInput {
    mode: String,
    #[serde(rename = "timeout_seconds")]
    _timeout_seconds: IgnoredAny,
    interlining: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TransferInput {
    allow_return_trip: bool,
    anchor: String,
    discount: AdjustmentInput,
    duration_seconds: u64,
    id: String,
    maximum_transfers: u64,
    route_change_required: bool,
}

#[derive(Deserialize, Serialize)]
struct AdjustmentInput {
    kind: String,
    price: Option<MoneyInput>,
    #[serde(flatten, skip_serializing)]
    extra: ExtraFields,
}

#[derive(Deserialize)]
struct IncompleteJourneyInput {
    action: String,
    #[serde(rename = "correction_reopens")]
    _correction_reopens: IgnoredAny,
    #[serde(flatten)]
    extra: ExtraFields,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StopoverInput {
    maximum_dwell_seconds: u64,
    #[serde(rename = "on_exceed")]
    _on_exceed: IgnoredAny,
}

fn validate_and_normalize(policy: &mut AuthoredPolicy) -> Result<(), CompileError> {
    let mut issues = Vec::new();
    validate_timezone(policy, &mut issues);
    unsupported_features(&policy.extra, "", &mut issues);

    for (index, schedule) in policy.price_schedules.iter_mut().enumerate() {
        validate_schedule(schedule, index, &policy.currency, &mut issues);
    }

    let schedule_ids = index_ids(
        &policy.price_schedules,
        |value| &value.id,
        "/price_schedules",
        &mut issues,
    );
    let product_ids = index_ids(
        &policy.products,
        |value| &value.id,
        "/products",
        &mut issues,
    );
    let window_ids = index_ids(&policy.windows, |value| &value.id, "/windows", &mut issues);
    index_ids(&policy.caps, |value| &value.id, "/caps", &mut issues);
    index_ids(
        &policy.journey_rules.transfers,
        |value| &value.id,
        "/journey_rules/transfers",
        &mut issues,
    );

    for (index, product) in policy.products.iter().enumerate() {
        validate_product(product, index, &schedule_ids, &window_ids, &mut issues);
    }
    for (index, window) in policy.windows.iter().enumerate() {
        validate_window(window, index, &mut issues);
    }
    for (index, cap) in policy.caps.iter().enumerate() {
        validate_cap(
            cap,
            index,
            &policy.currency,
            &product_ids,
            &window_ids,
            &mut issues,
        );
    }
    validate_journey_rules(&policy.journey_rules, &policy.currency, &mut issues);
    if !issues.is_empty() {
        return Err(CompileError::new(issues));
    }

    // Keep authored indices until every diagnostic has been produced.
    policy
        .price_schedules
        .sort_unstable_by(|a, b| a.id.cmp(&b.id));
    policy.products.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    policy.windows.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    policy.caps.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    policy
        .journey_rules
        .transfers
        .sort_unstable_by(|a, b| a.id.cmp(&b.id));
    for product in &mut policy.products {
        product.eligibility.normalize();
    }
    for cap in &mut policy.caps {
        cap.eligibility.accrual_scope.normalize();
        cap.eligibility.benefit_scope.normalize();
    }
    for schedule in &mut policy.price_schedules {
        order_zone_prices(&mut schedule.base.zone_prices)?;
    }
    Ok(())
}

fn order_zone_prices(prices: &mut Vec<ZonePriceInput>) -> Result<(), CompileError> {
    // FSIR compares full entry bytes, including lexical price order.
    let mut keyed = prices
        .drain(..)
        .map(|entry| serde_json::to_vec(&entry).map(|key| (key, entry)))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| serialization_error(&error))?;
    keyed.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    prices.extend(keyed.into_iter().map(|(_, entry)| entry));
    Ok(())
}

fn validate_timezone(policy: &AuthoredPolicy, issues: &mut Vec<CompileIssue>) {
    let Ok(database) = TimeZoneDatabase::load(&policy.tzdb_version) else {
        issues.push(invalid(
            "UNKNOWN_TZDB_VERSION",
            "/tzdb_version",
            "tzdb_version is not embedded",
            Some("W-01"),
        ));
        return;
    };
    if UtcOffset::from_seconds(0)
        .and_then(|offset| {
            database.offset_at(&policy.timezone, Instant::from_unix_seconds(0, offset))
        })
        .is_err()
    {
        issues.push(invalid(
            "UNKNOWN_TIMEZONE",
            "/timezone",
            "timezone is not embedded in the selected tzdb",
            Some("W-01"),
        ));
    }
}

fn validate_schedule(
    schedule: &mut PriceScheduleInput,
    index: usize,
    currency: &str,
    issues: &mut Vec<CompileIssue>,
) {
    let path = format!("/price_schedules/{index}");
    unsupported_features(&schedule.extra, &path, issues);
    let base = &mut schedule.base;
    let base_path = format!("{path}/base");
    let taxonomy = taxonomy_for_base(&base.kind);
    unsupported_extra(&base.extra, &base_path, |_| taxonomy, issues);
    match base.kind.as_str() {
        "flat" => {
            if let Some(price) = &base.price {
                validate_money(price, &format!("{base_path}/price"), currency, issues);
            }
            if base.zone_selection.is_some() || !base.zone_prices.is_empty() {
                issues.push(invalid(
                    "CONFLICTING_FIELDS",
                    base_path,
                    "flat base price cannot also declare zone pricing fields",
                    Some("P-01"),
                ));
            }
        }
        "zone" => {
            if base.price.is_some() {
                issues.push(invalid(
                    "CONFLICTING_FIELDS",
                    format!("{base_path}/price"),
                    "zone base price cannot also declare a flat price",
                    Some("P-02"),
                ));
            }
            if base.zone_selection.as_deref() != Some("highest_zone") {
                issues.push(unsupported(
                    format!("{base_path}/zone_selection"),
                    "P-02",
                    "M1 supports only highest_zone selection",
                ));
            }
            let mut seen = BTreeSet::new();
            for (entry_index, entry) in base.zone_prices.iter_mut().enumerate() {
                entry.zone_ids.sort_unstable();
                if !seen.insert(entry.zone_ids.as_slice()) {
                    issues.push(invalid(
                        "DUPLICATE_ZONE_PRICE",
                        format!("{base_path}/zone_prices/{entry_index}"),
                        "zone price selector is duplicated",
                        Some("P-02"),
                    ));
                }
                validate_money(
                    &entry.price,
                    &format!("{base_path}/zone_prices/{entry_index}/price"),
                    currency,
                    issues,
                );
            }
        }
        other => issues.push(unsupported(
            format!("{base_path}/kind"),
            taxonomy,
            format!("base price kind {other:?} is outside M1"),
        )),
    }
}

fn validate_product(
    product: &ProductInput,
    index: usize,
    schedule_ids: &IdIndex<'_>,
    window_ids: &IdIndex<'_>,
    issues: &mut Vec<CompileIssue>,
) {
    let path = format!("/products/{index}");
    unsupported_extra(
        &product.extra,
        &path,
        |key| match key {
            "group_terms" => "P-13",
            "penalty_terms" => "P-16",
            "balance_terms" => "P-18",
            "supplement_product_ids" => "P-06",
            "through_operator_ids" => "P-20",
            "settlement_party_id" => "P-21",
            _ => "G-03",
        },
        issues,
    );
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
    if !schedule_ids.contains_key(product.price_schedule_id.as_str()) {
        issues.push(invalid(
            "UNKNOWN_REFERENCE",
            format!("{path}/price_schedule_id"),
            "product references an unknown price schedule",
            Some("P-01"),
        ));
    }
    if product.kind == "pass"
        && product
            .validity_window_id
            .as_deref()
            .is_some_and(|id| !window_ids.contains_key(id))
    {
        issues.push(invalid(
            "UNKNOWN_REFERENCE",
            format!("{path}/validity_window_id"),
            "pass references an unknown validity window",
            Some("P-17"),
        ));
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
    unsupported_extra(&window.extra, &path, |_| "W-01", issues);
    if window.kind != "service_day" {
        issues.push(unsupported(
            format!("{path}/type"),
            taxonomy_for_window(&window.kind),
            format!("window type {:?} is outside M1", window.kind),
        ));
    }
    if window.start_local_time.is_none() {
        issues.push(invalid(
            "MISSING_FIELD",
            format!("{path}/start_local_time"),
            "service-day window requires start_local_time",
            Some("W-01"),
        ));
    }
}

fn validate_cap_profile(cap: &CapInput, path: &str, issues: &mut Vec<CompileIssue>) {
    unsupported_extra(
        &cap.scope.extra,
        &format!("{path}/scope"),
        |_| "C-03",
        issues,
    );
    unsupported_extra(
        &cap.threshold.extra,
        &format!("{path}/threshold"),
        |_| "C-06",
        issues,
    );
    unsupported_extra(
        &cap.on_reach.extra,
        &format!("{path}/on_reach"),
        |_| "C-05",
        issues,
    );

    let mut reject = |field: &str, taxonomy: &str, message: &str| {
        issues.push(unsupported(format!("{path}/{field}"), taxonomy, message));
    };
    if cap.kind != "cap" {
        reject("kind", "C-10", "deductibles are outside M1");
    }
    if cap.metric != "spend" {
        reject("metric", "C-01", "M1 caps measure spend");
    }
    if cap.accrual_basis.charge_value != "paid"
        || cap.accrual_basis.include_penalties
        || !cap.accrual_basis.include_supplements
    {
        reject(
            "accrual_basis",
            "C-02",
            "M1 cap accrual is paid value, excludes penalties, and includes supplements",
        );
    }
    if cap.scope.kind != "fare_account" {
        reject("scope/kind", "C-03", "M1 cap scope is fare_account");
    }
    if !cap.nested_accumulation.is_empty() {
        reject("nested_accumulation", "C-04", "nested caps are outside M1");
    }
    if cap.threshold.kind != "fixed" {
        reject("threshold/kind", "C-06", "threshold levels are outside M1");
    }
    if cap.on_reach.kind != "grant_product" {
        reject("on_reach/kind", "C-05", "M1 cap action is grant_product");
    }
    if cap.reversal_mode != "replay_until_finalized" {
        reject(
            "reversal_mode",
            "C-08",
            "post-finalization revision is outside M1",
        );
    }
    if !cap.stacking.suspends_cap_ids.is_empty() || cap.stacking.continues_accrual_after_reach {
        reject(
            "stacking",
            "C-09",
            "cap stacking interactions are outside M1",
        );
    }
}

fn validate_cap(
    cap: &CapInput,
    index: usize,
    currency: &str,
    product_ids: &IdIndex<'_>,
    window_ids: &IdIndex<'_>,
    issues: &mut Vec<CompileIssue>,
) {
    let path = format!("/caps/{index}");
    validate_cap_profile(cap, &path, issues);
    if !window_ids.contains_key(cap.window_id.as_str()) {
        issues.push(invalid(
            "UNKNOWN_REFERENCE",
            format!("{path}/window_id"),
            "cap references an unknown window",
            Some("W-01"),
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
    match cap.on_reach.product_id.as_deref() {
        Some(id) if product_ids.contains_key(id) => {}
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
    for (role, matcher) in [
        ("accrual", &cap.eligibility.accrual_scope),
        ("benefit", &cap.eligibility.benefit_scope),
    ] {
        let scope = format!("{path}/eligibility/{role}_scope");
        validate_matcher(matcher, &scope, issues);
        for (index, id) in matcher.product_ids.iter().enumerate() {
            if !product_ids.contains_key(id.as_str()) {
                issues.push(invalid(
                    "UNKNOWN_REFERENCE",
                    format!("{scope}/product_ids/{index}"),
                    format!("cap {role} scope references an unknown product"),
                    Some("C-07"),
                ));
            }
        }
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

fn validate_journey_rules(
    journey: &JourneyRulesInput,
    currency: &str,
    issues: &mut Vec<CompileIssue>,
) {
    if journey.leg_reconstruction.mode != "single_tap" || journey.leg_reconstruction.interlining {
        issues.push(unsupported(
            "/journey_rules/leg_reconstruction",
            "J-02",
            "M1 reconstruction is non-interlined single_tap",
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
        |_| "J-05",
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
    if journey.stopover.maximum_dwell_seconds != 0 {
        issues.push(unsupported(
            "/journey_rules/stopover",
            "J-07",
            "M1 stopover behavior splits immediately",
        ));
    }
    for (index, transfer) in journey.transfers.iter().enumerate() {
        let path = format!("/journey_rules/transfers/{index}");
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
            |_| "J-03",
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

fn derive_certificate(policy: &AuthoredPolicy) -> Result<ResourceCertificate, CompileError> {
    let product_count = count_u32(policy.products.len())?;
    let cap_count = count_u32(policy.caps.len())?;
    // The M1 profile admits exactly one grant action per cap.
    let grant_action_count = cap_count;
    let zone_price_entry_count = policy
        .price_schedules
        .iter()
        .try_fold(0_usize, |count, schedule| {
            count.checked_add(schedule.base.zone_prices.len())
        })
        .ok_or_else(resource_overflow)?;
    let transfers = &policy.journey_rules.transfers;
    let transfer_state_entries = transfers
        .iter()
        .try_fold(0_u64, |total, transfer| {
            total.checked_add(transfer.maximum_transfers.checked_add(1)?)
        })
        .ok_or_else(resource_overflow)?;
    let max_ledger_entries_per_event = 1_u32
        .checked_add(cap_count)
        .and_then(|value| value.checked_add(grant_action_count))
        .ok_or_else(resource_overflow)?;
    Ok(ResourceCertificate {
        profile: "real-time-m1".to_owned(),
        price_schedule_count: count_u32(policy.price_schedules.len())?,
        product_count,
        zone_price_entry_count: count_u32(zone_price_entry_count)?,
        window_count: count_u32(policy.windows.len())?,
        cap_count,
        transfer_rule_count: count_u32(transfers.len())?,
        grant_action_count,
        max_candidates_per_obligation: product_count,
        max_transfer_state_entries: u32::try_from(transfer_state_entries)
            .map_err(|_| resource_overflow())?,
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
    unsupported_extra(
        &matcher.extra,
        path,
        |key| match key {
            "operator_ids" | "network_ids" => "P-20",
            "route_ids" | "service_classes" => "P-07",
            "rider_category_ids" => "P-12",
            "media_ids" => "P-14",
            "directions" => "P-09",
            _ => "G-03",
        },
        issues,
    );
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

type IdIndex<'a> = BTreeMap<&'a str, usize>;

fn index_ids<'a, T>(
    values: &'a [T],
    id: impl Fn(&T) -> &str,
    path: &str,
    issues: &mut Vec<CompileIssue>,
) -> IdIndex<'a> {
    let mut seen = BTreeMap::new();
    for (index, value) in values.iter().enumerate() {
        let identifier = id(value);
        if let Some(first) = seen.insert(identifier, index) {
            issues.push(invalid(
                "DUPLICATE_ID",
                format!("{path}/{index}/id"),
                format!("identifier {identifier:?} duplicates {path}/{first}/id"),
                None,
            ));
        }
    }
    seen
}

fn unsupported_features(fields: &ExtraFields, base: &str, issues: &mut Vec<CompileIssue>) {
    for (field, value) in fields {
        if value.as_array().is_some_and(Vec::is_empty) {
            continue;
        }
        let taxonomy = match field.as_str() {
            "service_modifiers" => "P-06",
            "holiday_calendars" => "P-08",
            "dynamic_source" => "P-10",
            "rider_categories" | "category_pricing" => "P-12",
            "media_pricing" => "P-14",
            "promotions" => "P-15",
            "clearing_rules" => "P-20",
            _ => "G-03",
        };
        issues.push(unsupported(
            format!("{base}/{field}"),
            taxonomy,
            "construct is outside the M1 profile",
        ));
    }
}

fn unsupported_extra(
    fields: &ExtraFields,
    base: &str,
    taxonomy: impl Fn(&str) -> &'static str,
    issues: &mut Vec<CompileIssue>,
) {
    for key in fields.keys() {
        issues.push(unsupported(
            format!("{base}/{}", escape_pointer(key)),
            taxonomy(key),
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

fn taxonomy_for_base(kind: &str) -> &'static str {
    match kind {
        "flat" => "P-01",
        "zone" => "P-02",
        "od_matrix" => "P-03",
        "distance" => "P-04",
        "stop_count" => "P-05",
        _ => "G-03",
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

fn escape_pointer(value: &str) -> String {
    value.replace('~', "~0").replace('/', "~1")
}

// Authored values already contain only I-JSON integers. The compiler adds only
// strings and u32 certificate counts. RFC 8785 orders object names by UTF-16.
struct Canonical<'a>(&'a Value);

impl Serialize for Canonical<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Value::Object(object) => {
                let entries = object.iter().map(|(key, value)| (key, Canonical(value)));
                if object
                    .keys()
                    .is_sorted_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()).is_le())
                {
                    serializer.collect_map(entries)
                } else {
                    let mut entries: Vec<_> = entries.collect();
                    entries
                        .sort_unstable_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
                    serializer.collect_map(entries)
                }
            }
            Value::Array(values) => serializer.collect_seq(values.iter().map(Canonical)),
            primitive => primitive.serialize(serializer),
        }
    }
}

fn serialization_error(error: &serde_json::Error) -> CompileError {
    CompileError::one(invalid(
        "INTERNAL_IR_SERIALIZATION",
        "",
        error.to_string(),
        None,
    ))
}

fn digest_bytes(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn valid_digest(value: &str) -> bool {
    value.len() == 71
        && value.starts_with("sha256:")
        && value[7..]
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::Canonical;

    #[test]
    fn canonical_keys_use_utf16_order_recursively() -> Result<(), serde_json::Error> {
        let value = serde_json::json!([{"\u{e000}": 1, "🚟": 2, "a": 3}]);
        assert_eq!(
            serde_json::to_string(&Canonical(&value))?,
            "[{\"a\":3,\"🚟\":2,\"\u{e000}\":1}]"
        );
        Ok(())
    }
}
