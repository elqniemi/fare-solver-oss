//! Domain-neutral proof graph for ledger and solver decisions under G-01.
//!
//! Graph construction is deterministic and depends only on explicit solver evidence.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::error::Error;
use std::fmt::{self, Display, Formatter};

use serde::Serialize;

/// The crate's semantic API version.
pub const API_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Causal evidence for one projected ledger entry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LedgerEvidence {
    ledger_entry_id: String,
    rule_ids: Vec<String>,
    event_ids: Vec<String>,
}

impl LedgerEvidence {
    /// Construct evidence that links one ledger entry to its authorizing rules and source events.
    ///
    /// # Errors
    ///
    /// Returns [`BuildError`] if the ledger ID, rule set, or event set is empty.
    pub fn new(
        ledger_entry_id: impl Into<String>,
        rule_ids: Vec<String>,
        event_ids: Vec<String>,
    ) -> Result<Self, BuildError> {
        let ledger_entry_id = ledger_entry_id.into();
        if ledger_entry_id.is_empty() {
            return Err(BuildError::EmptyLedgerEntryId);
        }
        if rule_ids.is_empty() || rule_ids.iter().any(String::is_empty) {
            return Err(BuildError::MissingRuleEvidence { ledger_entry_id });
        }
        if event_ids.is_empty() || event_ids.iter().any(String::is_empty) {
            return Err(BuildError::MissingEventEvidence { ledger_entry_id });
        }
        Ok(Self {
            ledger_entry_id,
            rule_ids: ordered_unique(rule_ids),
            event_ids: ordered_unique(event_ids),
        })
    }
}

/// A deterministic proof graph included in a Decision.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ExplanationGraph {
    // Struct fields follow canonical JSON key order, including nested nodes.
    nodes: Vec<ExplanationNode>,
    root_node_id: String,
}

impl ExplanationGraph {
    /// Root proof-node identifier.
    #[must_use]
    pub fn root_node_id(&self) -> &str {
        &self.root_node_id
    }

    /// Proof nodes in stable graph order.
    #[must_use]
    pub fn nodes(&self) -> &[ExplanationNode] {
        &self.nodes
    }

    /// Serialize as compact canonical JSON bytes.
    ///
    /// # Errors
    ///
    /// Returns an error only if the statically serializable graph cannot be represented as JSON.
    pub fn canonical_json(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec(self)
    }
}

/// One typed node in a deterministic explanation graph.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ExplanationNode {
    child_node_ids: Vec<String>,
    code: String,
    event_ids: Vec<String>,
    ledger_entry_ids: Vec<String>,
    node_id: String,
    rule_ids: Vec<String>,
}

impl ExplanationNode {
    /// Stable node identifier.
    #[must_use]
    pub fn node_id(&self) -> &str {
        &self.node_id
    }

    /// Stable machine-readable explanation code.
    #[must_use]
    pub fn code(&self) -> &str {
        &self.code
    }

    /// Direct child node identifiers.
    #[must_use]
    pub fn child_node_ids(&self) -> &[String] {
        &self.child_node_ids
    }

    /// Rules reachable from this node.
    #[must_use]
    pub fn rule_ids(&self) -> &[String] {
        &self.rule_ids
    }

    /// Events reachable from this node.
    #[must_use]
    pub fn event_ids(&self) -> &[String] {
        &self.event_ids
    }

    /// Ledger entries proved by this node.
    #[must_use]
    pub fn ledger_entry_ids(&self) -> &[String] {
        &self.ledger_entry_ids
    }
}

/// Stable typed failure while constructing a proof graph.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BuildError {
    /// The requested root node ID was empty.
    EmptyRootNodeId,
    /// The requested root explanation code was empty.
    EmptyCode,
    /// One evidence record omitted its ledger entry ID.
    EmptyLedgerEntryId,
    /// One ledger entry had no usable authorizing rule.
    MissingRuleEvidence {
        /// Ledger entry without rule evidence.
        ledger_entry_id: String,
    },
    /// One ledger entry had no usable causal event.
    MissingEventEvidence {
        /// Ledger entry without event evidence.
        ledger_entry_id: String,
    },
    /// Two evidence records named the same ledger entry.
    DuplicateLedgerEntry {
        /// Repeated ledger entry identifier.
        ledger_entry_id: String,
    },
}

impl Display for BuildError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyRootNodeId => formatter.write_str("explanation root node ID is empty"),
            Self::EmptyCode => formatter.write_str("explanation code is empty"),
            Self::EmptyLedgerEntryId => formatter.write_str("ledger entry ID is empty"),
            Self::MissingRuleEvidence { ledger_entry_id } => {
                write!(
                    formatter,
                    "ledger entry {ledger_entry_id} has no rule evidence"
                )
            }
            Self::MissingEventEvidence { ledger_entry_id } => {
                write!(
                    formatter,
                    "ledger entry {ledger_entry_id} has no event evidence"
                )
            }
            Self::DuplicateLedgerEntry { ledger_entry_id } => {
                write!(
                    formatter,
                    "ledger entry {ledger_entry_id} has duplicate evidence"
                )
            }
        }
    }
}

impl Error for BuildError {}

/// Build a single-root proof graph over a canonically ordered ledger projection.
///
/// Every accepted ledger entry is reachable from the root together with at least one rule and one
/// event. The caller's ledger order is retained; duplicate rule and event IDs retain first-use
/// order so the same explicit evidence always produces byte-identical graph JSON.
///
/// # Errors
///
/// Returns [`BuildError`] for an empty root/code or duplicate ledger evidence.
#[allow(clippy::needless_pass_by_value)] // Preserve the public owned-evidence signature.
pub fn build_graph(
    root_node_id: impl Into<String>,
    code: impl Into<String>,
    evidence: Vec<LedgerEvidence>,
) -> Result<ExplanationGraph, BuildError> {
    build_shared_graph(
        root_node_id,
        code,
        evidence
            .iter()
            .map(|e| (e.ledger_entry_id.as_str(), e.rule_ids.as_slice())),
        evidence
            .iter()
            .flat_map(|e| e.event_ids.iter().map(String::as_str)),
    )
}

/// Build a single-root graph when the whole ledger shares one causal event history.
/// IDs retain first-use order. The history is consumed once, regardless of ledger size.
///
/// # Errors
///
/// Returns [`BuildError`] for an empty root/code, missing evidence, or duplicate ledger IDs.
pub fn build_shared_graph<'a>(
    root_node_id: impl Into<String>,
    code: impl Into<String>,
    ledger: impl IntoIterator<Item = (&'a str, &'a [String])>,
    events: impl IntoIterator<Item = &'a str>,
) -> Result<ExplanationGraph, BuildError> {
    let root_node_id = root_node_id.into();
    if root_node_id.is_empty() {
        return Err(BuildError::EmptyRootNodeId);
    }
    let code = code.into();
    if code.is_empty() {
        return Err(BuildError::EmptyCode);
    }

    let mut seen_entries = BTreeSet::new();
    let mut seen_rules = BTreeSet::new();
    let mut seen_events = BTreeSet::new();
    let mut ledger_entry_ids = Vec::new();
    let mut rule_ids = Vec::new();
    let event_ids: Vec<_> = events
        .into_iter()
        .filter(|id| seen_events.insert(*id))
        .map(str::to_owned)
        .collect();
    let missing_events = event_ids.is_empty() || seen_events.contains("");
    for (id, rules) in ledger {
        if id.is_empty() {
            return Err(BuildError::EmptyLedgerEntryId);
        }
        if rules.is_empty() || rules.iter().any(String::is_empty) {
            return Err(BuildError::MissingRuleEvidence {
                ledger_entry_id: id.to_owned(),
            });
        }
        if missing_events {
            return Err(BuildError::MissingEventEvidence {
                ledger_entry_id: id.to_owned(),
            });
        }
        if !seen_entries.insert(id) {
            return Err(BuildError::DuplicateLedgerEntry {
                ledger_entry_id: id.to_owned(),
            });
        }
        ledger_entry_ids.push(id.to_owned());
        rule_ids.extend(
            rules
                .iter()
                .filter(|rule| seen_rules.insert(*rule))
                .cloned(),
        );
    }

    Ok(ExplanationGraph {
        root_node_id: root_node_id.clone(),
        nodes: vec![ExplanationNode {
            node_id: root_node_id,
            code,
            child_node_ids: Vec::new(),
            rule_ids,
            event_ids,
            ledger_entry_ids,
        }],
    })
}

fn ordered_unique(mut values: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    values.retain(|value| seen.insert(value.clone()));
    values
}

#[cfg(test)]
mod tests {
    use super::{build_graph, BuildError, LedgerEvidence};
    use std::error::Error;

    #[test]
    fn every_ledger_entry_reaches_rule_and_event_evidence() -> Result<(), Box<dyn Error>> {
        let graph = build_graph(
            "node_root",
            "FARE_PLAN_SELECTED",
            vec![
                LedgerEvidence::new(
                    "entry_1",
                    vec!["rule_flat".to_owned()],
                    vec!["event_1".to_owned()],
                )?,
                LedgerEvidence::new(
                    "entry_2",
                    vec!["rule_cap".to_owned(), "rule_flat".to_owned()],
                    vec!["event_2".to_owned()],
                )?,
            ],
        )?;

        let root = &graph.nodes()[0];
        assert_eq!(root.ledger_entry_ids(), ["entry_1", "entry_2"]);
        assert_eq!(root.rule_ids(), ["rule_flat", "rule_cap"]);
        assert_eq!(root.event_ids(), ["event_1", "event_2"]);
        assert!(root.child_node_ids().is_empty());
        assert_eq!(root.node_id(), graph.root_node_id());
        assert_eq!(root.code(), "FARE_PLAN_SELECTED");
        Ok(())
    }

    #[test]
    fn shared_history_retains_first_use_order() -> Result<(), BuildError> {
        let rules = ["z".to_owned(), "a".to_owned()];
        let graph = super::build_shared_graph(
            "root",
            "code",
            [("second", rules.as_slice()), ("first", &rules[..1])],
            ["event_b", "event_a", "event_b"],
        )?;
        let root = &graph.nodes()[0];
        assert_eq!(root.ledger_entry_ids(), ["second", "first"]);
        assert_eq!(root.event_ids(), ["event_b", "event_a"]);
        assert_eq!(root.rule_ids(), ["z", "a"]);
        assert!(matches!(
            super::build_shared_graph("root", "code", [("entry", rules.as_slice())], []),
            Err(BuildError::MissingEventEvidence { .. })
        ));
        Ok(())
    }

    #[test]
    fn canonical_json_is_stable_and_recursively_key_ordered() -> Result<(), Box<dyn Error>> {
        let graph = build_graph(
            "node_root",
            "FLAT_FARE_SELECTED",
            vec![LedgerEvidence::new(
                "entry_1",
                vec!["rule_1".to_owned()],
                vec!["event_1".to_owned()],
            )?],
        )?;

        let bytes = graph.canonical_json()?;
        assert_eq!(bytes, graph.canonical_json()?);
        assert_eq!(
            std::str::from_utf8(&bytes)?,
            r#"{"nodes":[{"child_node_ids":[],"code":"FLAT_FARE_SELECTED","event_ids":["event_1"],"ledger_entry_ids":["entry_1"],"node_id":"node_root","rule_ids":["rule_1"]}],"root_node_id":"node_root"}"#
        );
        Ok(())
    }

    #[test]
    fn rejects_missing_or_duplicate_causal_evidence() -> Result<(), Box<dyn Error>> {
        assert_eq!(
            LedgerEvidence::new("entry_1", Vec::new(), vec!["event_1".to_owned()]),
            Err(BuildError::MissingRuleEvidence {
                ledger_entry_id: "entry_1".to_owned()
            })
        );
        let duplicate = LedgerEvidence::new(
            "entry_1",
            vec!["rule_1".to_owned()],
            vec!["event_1".to_owned()],
        )?;
        assert_eq!(
            build_graph("node_root", "CODE", vec![duplicate.clone(), duplicate]),
            Err(BuildError::DuplicateLedgerEntry {
                ledger_entry_id: "entry_1".to_owned()
            })
        );
        Ok(())
    }
}
