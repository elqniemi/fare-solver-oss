//! Exact, domain-neutral obligation solver for C-01..C-10 and G-01..G-04.
//!
//! This pure kernel crate uses deterministic ordered state and never approximates a result. It
//! consumes only explicit obligations, candidate actions, a resource certificate, a committed
//! ledger prefix, and caller-provided fuel.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fmt;

use money::{CurrencyCode, Money};

/// The crate's semantic API version.
pub const API_VERSION: &str = env!("CARGO_PKG_VERSION");

/// A stable fare obligation that must be covered exactly once or more by the selected actions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Obligation {
    /// Stable obligation identifier.
    pub id: String,
}

/// One finite action available to the exact search.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CandidateAction {
    /// Stable action identifier and final deterministic tie-break.
    pub action_id: String,
    /// Stable product identifier.
    pub product_id: String,
    /// Declared product priority; lower values have precedence.
    pub product_priority: u32,
    /// Stable rule identifier that authorized the action.
    pub rule_id: String,
    /// Exact non-negative charge produced by this action.
    pub cost: Money,
    /// Zero-based indices of obligations covered by the action.
    pub covers: Vec<usize>,
}

/// Static resource limit derived by the policy compiler.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResourceCertificate {
    /// Maximum number of candidates that may cover one obligation.
    pub max_candidates_per_obligation: usize,
}

/// A stable debit projected from one selected positive-cost action.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LedgerEntry {
    /// Stable ledger identifier derived from the action ID.
    pub entry_id: String,
    /// Action that produced this debit.
    pub action_id: String,
    /// Product selected by the action.
    pub product_id: String,
    /// Rule that authorized the action.
    pub rule_id: String,
    /// Exact debit amount.
    pub amount: Money,
    /// Stable obligation identifiers covered by the action.
    pub obligation_ids: Vec<String>,
}

/// Complete explicit input to one exact solve.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SolveRequest {
    /// Currency required for every candidate action.
    pub currency: CurrencyCode,
    /// Ordered obligations.
    pub obligations: Vec<Obligation>,
    /// Finite candidate-action set. Input iteration order has no semantic effect.
    pub candidates: Vec<CandidateAction>,
    /// Compiler-derived resource bound.
    pub certificate: ResourceCertificate,
    /// Immutable ledger entries already committed by an earlier history prefix.
    pub committed_ledger_prefix: Vec<LedgerEntry>,
    /// Positive search-node budget.
    pub fuel: u64,
}

/// Complete exact output. Failures never return this type or any partial plan.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SolveResult {
    /// Selected action IDs in canonical action-ID order.
    pub selected_action_ids: Vec<String>,
    /// Exact total charge.
    pub total: Money,
    /// Full ledger projection, including the verified committed prefix.
    pub ledger: Vec<LedgerEntry>,
    /// Search nodes consumed.
    pub fuel_consumed: u64,
}

/// Stable typed failure from validation, exact search, or ledger projection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SolveError {
    /// Fuel must be positive before evaluation begins.
    ZeroFuel,
    /// Two obligations use the same stable ID.
    DuplicateObligationId {
        /// Repeated obligation ID.
        obligation_id: String,
    },
    /// Two candidates use the same stable action ID.
    DuplicateActionId {
        /// Repeated action ID.
        action_id: String,
    },
    /// A candidate covers no obligation.
    EmptyCoverage {
        /// Invalid action ID.
        action_id: String,
    },
    /// A candidate repeats an obligation index.
    DuplicateCoverageIndex {
        /// Invalid action ID.
        action_id: String,
        /// Repeated zero-based obligation index.
        obligation_index: usize,
    },
    /// A candidate references an obligation outside the request.
    UnknownObligationIndex {
        /// Invalid action ID.
        action_id: String,
        /// Unknown zero-based obligation index.
        obligation_index: usize,
    },
    /// A candidate uses a currency other than the request currency.
    CurrencyMismatch {
        /// Invalid action ID.
        action_id: String,
        /// Expected currency.
        expected: CurrencyCode,
        /// Candidate currency.
        actual: CurrencyCode,
    },
    /// A candidate contains a negative charge.
    NegativeCost {
        /// Invalid action ID.
        action_id: String,
        /// Rejected minor-unit amount.
        amount_minor: i64,
    },
    /// An obligation exceeds the compiler-certified candidate bound.
    CandidateBoundExceeded {
        /// Zero-based obligation index.
        obligation_index: usize,
        /// Actual number of covering candidates.
        actual: usize,
        /// Certified maximum.
        certified: usize,
    },
    /// No action can cover a required obligation.
    Infeasible {
        /// First uncovered obligation in input order.
        obligation_id: String,
    },
    /// The exact result is outside the signed 64-bit money representation.
    MoneyOverflow,
    /// The caller-provided node budget was exhausted.
    FuelExhausted {
        /// Number of nodes visited before exhaustion.
        consumed: u64,
    },
    /// The newly projected ledger does not retain the committed prefix byte-for-byte by value.
    LedgerPrefixMismatch {
        /// First mismatching entry index, or the projected ledger length if the prefix is longer.
        index: usize,
    },
}

impl SolveError {
    /// Stable machine-readable error code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::ZeroFuel => "ZERO_FUEL",
            Self::DuplicateObligationId { .. } => "DUPLICATE_OBLIGATION_ID",
            Self::DuplicateActionId { .. } => "DUPLICATE_ACTION_ID",
            Self::EmptyCoverage { .. } => "EMPTY_COVERAGE",
            Self::DuplicateCoverageIndex { .. } => "DUPLICATE_COVERAGE_INDEX",
            Self::UnknownObligationIndex { .. } => "UNKNOWN_OBLIGATION_INDEX",
            Self::CurrencyMismatch { .. } => "CURRENCY_MISMATCH",
            Self::NegativeCost { .. } => "NEGATIVE_COST",
            Self::CandidateBoundExceeded { .. } => "CANDIDATE_BOUND_EXCEEDED",
            Self::Infeasible { .. } => "INFEASIBLE",
            Self::MoneyOverflow => "MONEY_OVERFLOW",
            Self::FuelExhausted { .. } => "FUEL_EXHAUSTED",
            Self::LedgerPrefixMismatch { .. } => "LEDGER_PREFIX_MISMATCH",
        }
    }
}

impl fmt::Display for SolveError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.code())
    }
}

impl std::error::Error for SolveError {}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Objective {
    total_minor: u128,
    charge_action_count: usize,
    product_priorities: Vec<u32>,
    product_ids: Vec<String>,
    rule_ids: Vec<String>,
    action_ids: Vec<String>,
}

#[derive(Clone, Debug)]
struct BestPlan {
    objective: Objective,
    selected_indices: Vec<usize>,
}

struct Search<'a> {
    obligations: usize,
    candidates: &'a [CandidateAction],
    candidates_by_obligation: Vec<Vec<usize>>,
    covered: Vec<bool>,
    action_selected: Vec<bool>,
    selected: Vec<usize>,
    current_cost: u128,
    best: Option<BestPlan>,
    fuel: u64,
    consumed: u64,
}

/// Finds the unique minimum plan under the normative total objective.
///
/// # Errors
///
/// Returns a typed [`SolveError`] for invalid input, infeasibility, resource exhaustion, money
/// overflow, or a ledger-prefix conflict. No error contains a partial plan or ledger.
pub fn solve(request: &SolveRequest) -> Result<SolveResult, SolveError> {
    let canonical_candidates = canonicalize_candidates(&request.candidates);
    validate(request, &canonical_candidates)?;
    let candidates_by_obligation =
        remap_candidates(request.obligations.len(), &canonical_candidates);

    let mut search = Search {
        obligations: request.obligations.len(),
        candidates: &canonical_candidates,
        candidates_by_obligation,
        covered: vec![false; request.obligations.len()],
        action_selected: vec![false; canonical_candidates.len()],
        selected: Vec::new(),
        current_cost: 0,
        best: None,
        fuel: request.fuel,
        consumed: 0,
    };
    search.visit()?;
    let Some(best) = search.best else {
        let obligation_id = request
            .obligations
            .iter()
            .zip(search.covered.iter())
            .find(|(_, covered)| !**covered)
            .map_or_else(String::new, |(obligation, _)| obligation.id.clone());
        return Err(SolveError::Infeasible { obligation_id });
    };
    let total_minor =
        i64::try_from(best.objective.total_minor).map_err(|_| SolveError::MoneyOverflow)?;
    let mut selected_action_ids: Vec<String> = best
        .selected_indices
        .iter()
        .map(|index| canonical_candidates[*index].action_id.clone())
        .collect();
    selected_action_ids.sort();
    let ledger = project_ledger(
        &request.obligations,
        &canonical_candidates,
        &best.selected_indices,
    );
    verify_prefix(&request.committed_ledger_prefix, &ledger)?;
    Ok(SolveResult {
        selected_action_ids,
        total: Money::new(total_minor, request.currency.clone()),
        ledger,
        fuel_consumed: search.consumed,
    })
}

fn canonicalize_candidates(candidates: &[CandidateAction]) -> Vec<CandidateAction> {
    let mut canonical = candidates.to_vec();
    for candidate in &mut canonical {
        candidate.covers.sort_unstable();
    }
    canonical.sort_by(|left, right| {
        (
            &left.action_id,
            &left.product_id,
            left.product_priority,
            &left.rule_id,
            left.cost.currency().as_str(),
            left.cost.amount_minor(),
            &left.covers,
        )
            .cmp(&(
                &right.action_id,
                &right.product_id,
                right.product_priority,
                &right.rule_id,
                right.cost.currency().as_str(),
                right.cost.amount_minor(),
                &right.covers,
            ))
    });
    canonical
}

fn validate(
    request: &SolveRequest,
    candidates: &[CandidateAction],
) -> Result<Vec<Vec<usize>>, SolveError> {
    if request.fuel == 0 {
        return Err(SolveError::ZeroFuel);
    }
    let mut obligation_ids = BTreeSet::new();
    for obligation in &request.obligations {
        if !obligation_ids.insert(&obligation.id) {
            return Err(SolveError::DuplicateObligationId {
                obligation_id: obligation.id.clone(),
            });
        }
    }
    let mut action_ids = BTreeSet::new();
    let mut by_obligation = vec![Vec::new(); request.obligations.len()];
    for (candidate_index, candidate) in candidates.iter().enumerate() {
        if !action_ids.insert(&candidate.action_id) {
            return Err(SolveError::DuplicateActionId {
                action_id: candidate.action_id.clone(),
            });
        }
        if candidate.cost.currency() != &request.currency {
            return Err(SolveError::CurrencyMismatch {
                action_id: candidate.action_id.clone(),
                expected: request.currency.clone(),
                actual: candidate.cost.currency().clone(),
            });
        }
        if candidate.cost.amount_minor() < 0 {
            return Err(SolveError::NegativeCost {
                action_id: candidate.action_id.clone(),
                amount_minor: candidate.cost.amount_minor(),
            });
        }
        if candidate.covers.is_empty() {
            return Err(SolveError::EmptyCoverage {
                action_id: candidate.action_id.clone(),
            });
        }
        let mut coverage = BTreeSet::new();
        for &obligation_index in &candidate.covers {
            if obligation_index >= request.obligations.len() {
                return Err(SolveError::UnknownObligationIndex {
                    action_id: candidate.action_id.clone(),
                    obligation_index,
                });
            }
            if !coverage.insert(obligation_index) {
                return Err(SolveError::DuplicateCoverageIndex {
                    action_id: candidate.action_id.clone(),
                    obligation_index,
                });
            }
            by_obligation[obligation_index].push(candidate_index);
        }
    }
    for (obligation_index, candidates) in by_obligation.iter().enumerate() {
        if candidates.is_empty() {
            return Err(SolveError::Infeasible {
                obligation_id: request.obligations[obligation_index].id.clone(),
            });
        }
        if candidates.len() > request.certificate.max_candidates_per_obligation {
            return Err(SolveError::CandidateBoundExceeded {
                obligation_index,
                actual: candidates.len(),
                certified: request.certificate.max_candidates_per_obligation,
            });
        }
    }
    Ok(by_obligation)
}

fn remap_candidates(obligations: usize, candidates: &[CandidateAction]) -> Vec<Vec<usize>> {
    let mut remapped = vec![Vec::new(); obligations];
    for (candidate_index, candidate) in candidates.iter().enumerate() {
        for &obligation_index in &candidate.covers {
            remapped[obligation_index].push(candidate_index);
        }
    }
    remapped
}

impl Search<'_> {
    fn visit(&mut self) -> Result<(), SolveError> {
        if self.consumed == self.fuel {
            return Err(SolveError::FuelExhausted {
                consumed: self.consumed,
            });
        }
        self.consumed += 1;
        if let Some(best) = &self.best {
            if self.current_cost > best.objective.total_minor {
                return Ok(());
            }
        }
        let Some(first_uncovered) = self.covered.iter().position(|covered| !covered) else {
            self.record_complete();
            self.extend_with_zero_cost_actions(0)?;
            return Ok(());
        };
        debug_assert!(first_uncovered < self.obligations);
        let options = self.candidates_by_obligation[first_uncovered].clone();
        for candidate_index in options {
            if self.action_selected[candidate_index] {
                continue;
            }
            let candidate = &self.candidates[candidate_index];
            let next_cost =
                self.current_cost + u128::from(candidate.cost.amount_minor().unsigned_abs());
            let changed: Vec<usize> = candidate
                .covers
                .iter()
                .copied()
                .filter(|index| !self.covered[*index])
                .collect();
            for &index in &changed {
                self.covered[index] = true;
            }
            self.action_selected[candidate_index] = true;
            self.selected.push(candidate_index);
            let prior_cost = self.current_cost;
            self.current_cost = next_cost;
            let result = self.visit();
            self.current_cost = prior_cost;
            self.selected.pop();
            self.action_selected[candidate_index] = false;
            for index in changed {
                self.covered[index] = false;
            }
            result?;
        }
        Ok(())
    }

    fn extend_with_zero_cost_actions(&mut self, start: usize) -> Result<(), SolveError> {
        for candidate_index in start..self.candidates.len() {
            if self.action_selected[candidate_index]
                || self.candidates[candidate_index].cost.amount_minor() != 0
            {
                continue;
            }
            if self.consumed == self.fuel {
                return Err(SolveError::FuelExhausted {
                    consumed: self.consumed,
                });
            }
            self.consumed += 1;
            self.action_selected[candidate_index] = true;
            self.selected.push(candidate_index);
            self.record_complete();
            let result = self.extend_with_zero_cost_actions(candidate_index + 1);
            self.selected.pop();
            self.action_selected[candidate_index] = false;
            result?;
        }
        Ok(())
    }

    fn record_complete(&mut self) {
        let objective = objective(self.candidates, &self.selected, self.current_cost);
        if self
            .best
            .as_ref()
            .is_none_or(|best| objective < best.objective)
        {
            self.best = Some(BestPlan {
                objective,
                selected_indices: self.selected.clone(),
            });
        }
    }
}

fn objective(candidates: &[CandidateAction], selected: &[usize], total_minor: u128) -> Objective {
    let mut product_priorities = Vec::with_capacity(selected.len());
    let mut product_ids = Vec::with_capacity(selected.len());
    let mut rule_ids = Vec::with_capacity(selected.len());
    let mut action_ids = Vec::with_capacity(selected.len());
    let mut charge_action_count = 0;
    for &index in selected {
        let candidate = &candidates[index];
        if candidate.cost.amount_minor() > 0 {
            charge_action_count += 1;
        }
        product_priorities.push(candidate.product_priority);
        product_ids.push(candidate.product_id.clone());
        rule_ids.push(candidate.rule_id.clone());
        action_ids.push(candidate.action_id.clone());
    }
    product_priorities.sort_unstable();
    product_ids.sort();
    rule_ids.sort();
    action_ids.sort();
    Objective {
        total_minor,
        charge_action_count,
        product_priorities,
        product_ids,
        rule_ids,
        action_ids,
    }
}

fn project_ledger(
    obligations: &[Obligation],
    candidates: &[CandidateAction],
    selected: &[usize],
) -> Vec<LedgerEntry> {
    let mut causal: Vec<&CandidateAction> = selected
        .iter()
        .map(|index| &candidates[*index])
        .filter(|candidate| candidate.cost.amount_minor() > 0)
        .collect();
    causal.sort_by(|left, right| {
        left.covers
            .iter()
            .min()
            .cmp(&right.covers.iter().min())
            .then_with(|| left.action_id.cmp(&right.action_id))
    });
    causal
        .into_iter()
        .map(|candidate| {
            let mut obligation_ids: Vec<String> = candidate
                .covers
                .iter()
                .map(|index| obligations[*index].id.clone())
                .collect();
            obligation_ids.sort();
            LedgerEntry {
                entry_id: format!("debit:{}", candidate.action_id),
                action_id: candidate.action_id.clone(),
                product_id: candidate.product_id.clone(),
                rule_id: candidate.rule_id.clone(),
                amount: candidate.cost.clone(),
                obligation_ids,
            }
        })
        .collect()
}

fn verify_prefix(prefix: &[LedgerEntry], ledger: &[LedgerEntry]) -> Result<(), SolveError> {
    for (index, committed) in prefix.iter().enumerate() {
        if ledger.get(index) != Some(committed) {
            return Err(SolveError::LedgerPrefixMismatch { index });
        }
    }
    Ok(())
}
