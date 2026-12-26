//! Shared M1 decision projection. Struct fields are in canonical JSON key order.

use explanation::{build_shared_graph, ExplanationGraph};
use serde::Serialize;

use crate::events::Event;
use crate::EngineError;

/// A complete immutable M1 fare decision in canonical field order.
#[derive(Serialize)]
pub struct Outcome {
    pub(super) account_version: u64,
    pub(super) authored_policy_digest: String,
    pub(super) compiled_ir_digest: String,
    coverage_status: &'static str,
    pub(super) decision_id: String,
    pub(super) engine_artifact: &'static str,
    pub(super) entitlements: Vec<Grant>,
    pub(super) explanation: ExplanationGraph,
    finality: &'static str,
    pub(super) ledger_delta: Vec<LedgerItem>,
    pub(super) period_totals: Vec<Period>,
    pub(super) plan: Vec<Step>,
    pub(super) policy_schema_version: &'static str,
    pub(super) price_epoch_digests: Vec<String>,
    pub(super) schema_version: &'static str,
    pub(super) settlement_instruction: Settlement,
    snapshot: &'static str,
    solver_profile: &'static str,
    pub(super) solver_version: &'static str,
    pub(super) tzdb_version: String,
}

impl Outcome {
    /// Settlement amount in minor units.
    #[must_use]
    pub const fn total_minor(&self) -> i64 {
        self.settlement_instruction.amount.minor_units
    }

    /// The policy currency of the settlement.
    #[must_use]
    pub fn currency(&self) -> &str {
        &self.settlement_instruction.amount.currency
    }

    /// The causal proof graph for this decision.
    #[must_use]
    pub const fn explanation(&self) -> &ExplanationGraph {
        &self.explanation
    }

    /// Serialize the complete decision to canonical JSON bytes.
    ///
    /// # Errors
    ///
    /// Returns an engine serialization error if encoding fails.
    pub fn to_json(&self) -> Result<Vec<u8>, EngineError> {
        crate::m1::encode_json(self)
    }
}

#[derive(Serialize)]
pub(super) struct Amount {
    pub currency: String,
    pub minor_units: i64,
}

impl Amount {
    pub fn new(minor_units: i64, currency: &str) -> Self {
        Self {
            currency: currency.to_owned(),
            minor_units,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum EntryKind {
    Debit,
    Credit,
    EntitlementGrant,
    CapReached,
    CapProgress,
}

#[derive(Serialize)]
#[serde(untagged)]
pub(super) enum Details {
    Charge {
        obligation_ref: String,
        product_ref: String,
    },
    Grant {
        entitlement_ref: String,
        valid_from: String,
        valid_until: String,
    },
    Cap {
        accumulated_minor: i64,
        threshold_minor: i64,
    },
}

#[derive(Serialize)]
pub(super) struct LedgerItem {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accumulator_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<Amount>,
    pub details: Details,
    pub effective_at: String,
    pub entry_id: String,
    pub event_ids: [String; 1],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_ref: Option<String>,
    pub rule_ids: [String; 1],
    #[serde(rename = "type")]
    pub kind: EntryKind,
}

impl LedgerItem {
    pub fn new(
        entry_id: String,
        kind: EntryKind,
        event: &Event<'_>,
        rule: &str,
        details: Details,
    ) -> Self {
        Self {
            entry_id,
            kind,
            details,
            effective_at: event.occurred_at.to_owned(),
            event_ids: [event.id.to_owned()],
            rule_ids: [rule.to_owned()],
            accumulator_ref: None,
            product_ref: None,
            amount: None,
        }
    }
}

#[derive(Serialize)]
pub(super) struct Period {
    pub period_ref: String,
    pub total: Amount,
}

#[derive(Serialize)]
pub(super) struct Settlement {
    action: &'static str,
    pub amount: Amount,
}

#[derive(Serialize)]
pub(super) struct Grant {
    pub entitlement_ref: String,
    pub product_ref: String,
    pub valid_from: String,
    pub valid_until: String,
}

#[derive(Serialize)]
pub(super) struct Step {
    pub action: String,
    pub event_ids: [String; 1],
    pub obligation_ref: String,
    pub rule_ids: [String; 1],
}

impl Step {
    pub fn new(obligation_ref: String, action: String, event: &Event<'_>, rule: &str) -> Self {
        Self {
            obligation_ref,
            action,
            event_ids: [event.id.to_owned()],
            rule_ids: [rule.to_owned()],
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Identity<'a> {
    pub currency: &'a str,
    pub tzdb_version: &'a str,
    pub authored: &'a str,
    pub compiled: &'a str,
}

#[derive(Default)]
pub(super) struct Effects {
    pub ledger: Vec<LedgerItem>,
    pub entitlements: Vec<Grant>,
    pub total: i64,
    pub plan: Vec<Step>,
    pub periods: Vec<Period>,
}

// The first occurrence retains its v1 identifier. Later occurrences are
// numbered in canonical replay order, independent of submission order.
pub(super) fn numbered(base: String, prior: usize) -> String {
    if prior == 0 {
        base
    } else {
        format!("{base}_{}", prior + 1)
    }
}

impl Effects {
    pub fn grant(&mut self, entry_id: String, rule: &str, event: &Event<'_>, mut grant: Grant) {
        let prior = self.entitlements.len();
        let entry_id = numbered(entry_id, prior);
        grant.entitlement_ref = numbered(grant.entitlement_ref, prior);
        let details = Details::Grant {
            entitlement_ref: grant.entitlement_ref.clone(),
            valid_from: grant.valid_from.clone(),
            valid_until: grant.valid_until.clone(),
        };
        let mut entry =
            LedgerItem::new(entry_id, EntryKind::EntitlementGrant, event, rule, details);
        entry.product_ref = Some(grant.product_ref.clone());
        self.ledger.push(entry);
        self.entitlements.push(grant);
    }

    pub fn finish(
        self,
        identity: Identity<'_>,
        account_version: usize,
        suffix: &str,
        root: String,
        code: &str,
        causal_events: &[Event<'_>],
    ) -> Result<Outcome, EngineError> {
        let explanation = build_shared_graph(
            root,
            code,
            self.ledger
                .iter()
                .map(|entry| (entry.entry_id.as_str(), entry.rule_ids.as_slice())),
            causal_events.iter().map(|event| event.id),
        )
        .map_err(|error| EngineError::new("INTERNAL", error.to_string()))?;
        Ok(Outcome {
            schema_version: "1",
            decision_id: format!("decision_{suffix}"),
            account_version: account_version as u64,
            coverage_status: "covered",
            finality: "provisional",
            ledger_delta: self.ledger,
            period_totals: self.periods,
            settlement_instruction: Settlement {
                action: if self.total == 0 { "none" } else { "collect" },
                amount: Amount::new(self.total, identity.currency),
            },
            entitlements: self.entitlements,
            plan: self.plan,
            explanation,
            authored_policy_digest: identity.authored.to_owned(),
            compiled_ir_digest: identity.compiled.to_owned(),
            policy_schema_version: "1.0",
            tzdb_version: identity.tzdb_version.to_owned(),
            solver_version: crate::engine_version(),
            solver_profile: "real-time",
            engine_artifact:
                "sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
            price_epoch_digests: Vec::new(),
            snapshot: "AA==",
        })
    }
}
