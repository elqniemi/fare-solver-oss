//! Domain-neutral M1 policy compiler for P-01, P-02, J-03, W-01, and C-05.
//!
//! Compilation is deterministic and operates only on caller-supplied bytes and embedded data. It
//! performs no filesystem, network, environment, random, or wall-clock access.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[cfg(feature = "compiler")]
mod compiler;
mod json;

#[cfg(feature = "compiler")]
pub use compiler::{
    compile, compile_json, compile_yaml, CompileError, CompileIssue, CompiledPolicy, IssueKind,
    SourceFormat,
};
pub use json::parse_strict as parse_strict_json;

/// Largest exact integer permitted by the v1 JSON profile.
pub const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
/// Major-version prefix of a compiler-produced M1 artifact.
pub const IR_PREFIX: &[u8; 6] = b"FSIR\0\x01";
/// The crate's semantic API version.
pub const API_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Read a typed projection of a named FSIR object. Callers validate the
/// identity and rules needed for their operation separately.
///
/// # Errors
///
/// Reports an invalid wire prefix, JSON shape or field type.
pub fn read_ir<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, String> {
    let body = bytes
        .strip_prefix(IR_PREFIX)
        .ok_or("compiled IR prefix is invalid")?;
    // Serde structs also accept positional arrays. FSIR fields are named.
    if body.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
        return Err("compiled IR must be an object".into());
    }
    serde_json::from_slice(body).map_err(|error| error.to_string())
}

/// Canonical digest of the supplied bytes, including the algorithm label.
#[must_use]
pub fn digest_bytes(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

/// Stream a validated integer-only JSON value into its RFC 8785 digest.
///
/// # Errors
///
/// Reports a serialization error without returning a partial digest.
pub fn digest_json(value: &serde_json::Value) -> serde_json::Result<String> {
    let mut hash = Sha256::new();
    serde_json::to_writer(&mut hash, &json::Canonical(value))?;
    Ok(format!("sha256:{:x}", hash.finalize()))
}

/// Whether a digest has the required lowercase SHA-256 wire representation.
#[must_use]
pub fn valid_digest(value: &str) -> bool {
    value.len() == 71
        && value.starts_with("sha256:")
        && value[7..]
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

/// Spend-cap inputs shared by authored policies and executable M1 rules.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AccrualBasis {
    charge_value: String,
    include_penalties: bool,
    include_supplements: bool,
}

impl AccrualBasis {
    /// M1 accrues paid value including supplements and excluding penalties.
    #[must_use]
    pub fn is_m1(&self) -> bool {
        self.charge_value == "paid" && !self.include_penalties && self.include_supplements
    }
}

/// Solver resource bounds derived from one compiled policy.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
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
    /// Derive the exact M1 limits from one zone-row count per schedule, policy
    /// collection sizes and one maximum transfer count per transfer rule.
    /// Returns `None` if any limit would exceed the unsigned 32-bit wire format.
    #[must_use]
    pub fn derive(
        mut rows: impl ExactSizeIterator<Item = usize>,
        products: usize,
        windows: usize,
        caps: usize,
        mut transfers: impl ExactSizeIterator<Item = u64>,
    ) -> Option<Self> {
        let product_count = u32::try_from(products).ok()?;
        let cap_count = u32::try_from(caps).ok()?;
        let price_schedule_count = u32::try_from(rows.len()).ok()?;
        let transfer_rule_count = u32::try_from(transfers.len()).ok()?;
        let zone_price_entry_count =
            rows.try_fold(0_u32, |sum, n| sum.checked_add(n.try_into().ok()?))?;
        let max_transfer_state_entries = transfers.try_fold(0_u32, |sum, n| {
            sum.checked_add(u32::try_from(n).ok()?)?.checked_add(1)
        })?;
        Some(Self {
            profile: "real-time-m1".to_owned(),
            price_schedule_count,
            product_count,
            zone_price_entry_count,
            window_count: windows.try_into().ok()?,
            cap_count,
            transfer_rule_count,
            grant_action_count: cap_count,
            max_candidates_per_obligation: product_count,
            max_transfer_state_entries,
            max_ledger_entries_per_event: cap_count.checked_mul(2)?.checked_add(1)?,
        })
    }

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

    /// Bound for a debit and cap effects. Allow an extra grant for an uncapped pass.
    #[must_use]
    pub const fn max_ledger_entries_per_event(&self) -> u32 {
        self.max_ledger_entries_per_event
    }
}
