//! Exact, domain-neutral obligation solver for C-01..C-10 and G-01..G-04.
//!
//! This pure kernel crate uses deterministic ordered state and never approximates a result. It
//! consumes only explicit obligations, candidate actions, a resource certificate, a committed
//! ledger prefix, and caller-provided fuel.

#![forbid(unsafe_code)]

mod coverage;

use std::borrow::Cow;
use std::cmp::Ordering;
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

/// Finds the unique minimum plan under the normative total objective.
///
/// # Errors
///
/// Returns a typed [`SolveError`] for invalid input, infeasibility, resource exhaustion, money
/// overflow, or a ledger-prefix conflict. No error contains a partial plan or ledger.
pub fn solve(request: &SolveRequest) -> Result<SolveResult, SolveError> {
    let plan = search(request, false)?;
    let ledger = project_ledger(request, &plan.indices)?;
    Ok(SolveResult {
        selected_action_ids: plan
            .indices
            .iter()
            .map(|&i| request.candidates[i].action_id.clone())
            .collect(),
        total: Money::new(plan.total, request.currency.clone()),
        ledger,
        fuel_consumed: plan.fuel_consumed,
    })
}

/// Returns indices into [`SolveRequest::candidates`] in canonical action-ID order.
///
/// Callers projecting their own ledger can reuse their candidate metadata directly.
///
/// # Errors
///
/// Reports the same failures as [`solve`], including committed ledger-prefix conflicts.
pub fn select(request: &SolveRequest) -> Result<Vec<usize>, SolveError> {
    select_with_fuel(request).map(|(indices, _)| indices)
}

/// Return the same canonical indices as [`select`] and the number of search nodes consumed.
/// This lets callers budget independent problems without projecting a ledger.
///
/// # Errors
///
/// Reports the same failures as [`select`].
pub fn select_with_fuel(request: &SolveRequest) -> Result<(Vec<usize>, u64), SolveError> {
    let plan = search(request, false)?;
    if !request.committed_ledger_prefix.is_empty() {
        project_ledger(request, &plan.indices)?;
    }
    Ok((plan.indices, plan.fuel_consumed))
}

/// Select canonical indices with equal-coverage pruning for up to 128 obligations.
///
/// The root and each candidate expansion consume one unit of fuel. Paths covering
/// the same obligations share all later expansions. Pruning applies to positive
/// prices or all-free actions of equal priority. Other prices, committed ledger
/// prefixes and longer histories retain the ordinary [`select`] search.
///
/// # Errors
///
/// Reports the same typed failures as [`select`]. The number of nodes explored
/// can differ, so a given budget may be sufficient for only one search.
pub fn select_by_coverage(request: &SolveRequest) -> Result<Vec<usize>, SolveError> {
    if !request.committed_ledger_prefix.is_empty()
        || !(1..=u128::BITS as usize).contains(&request.obligations.len())
    {
        return select(request);
    }
    search(request, true).map(|plan| plan.indices)
}

struct Plan {
    indices: Vec<usize>,
    total: i64,
    fuel_consumed: u64,
}

// Only an unsorted coverage list needs a copy. Secondary keys fix validation order
// even for malformed requests containing multiple actions with the same ID.
struct Action<'a> {
    original: usize,
    candidate: &'a CandidateAction,
    covers: Cow<'a, [usize]>,
}

impl Action<'_> {
    fn key(&self) -> impl Ord + '_ {
        let c = self.candidate;
        (
            &c.action_id,
            &c.product_id,
            c.product_priority,
            &c.rule_id,
            c.cost.currency(),
            c.cost.amount_minor(),
            &self.covers,
        )
    }

    fn cost(&self) -> u128 {
        u128::from(self.candidate.cost.amount_minor().unsigned_abs())
    }
}

fn validate(
    request: &SolveRequest,
    actions: &[Action<'_>],
) -> Result<(Vec<Vec<usize>>, Vec<usize>), SolveError> {
    let mut ids = BTreeSet::new();
    for obligation in &request.obligations {
        if !ids.insert(&obligation.id) {
            return Err(SolveError::DuplicateObligationId {
                obligation_id: obligation.id.clone(),
            });
        }
    }
    let mut by_obligation = vec![Vec::new(); request.obligations.len()];
    let mut free = Vec::new();
    let mut last_id = None;
    for (index, action) in actions.iter().enumerate() {
        let candidate = action.candidate;
        let id = &candidate.action_id;
        if last_id.replace(id) == Some(id) {
            return Err(SolveError::DuplicateActionId {
                action_id: id.clone(),
            });
        }
        if candidate.cost.currency() != &request.currency {
            return Err(SolveError::CurrencyMismatch {
                action_id: id.clone(),
                expected: request.currency.clone(),
                actual: candidate.cost.currency().clone(),
            });
        }
        if candidate.cost.amount_minor() < 0 {
            return Err(SolveError::NegativeCost {
                action_id: id.clone(),
                amount_minor: candidate.cost.amount_minor(),
            });
        }
        if candidate.cost.amount_minor() == 0 {
            free.push(index);
        }
        if action.covers.is_empty() {
            return Err(SolveError::EmptyCoverage {
                action_id: id.clone(),
            });
        }
        for &obligation_index in action.covers.iter() {
            let Some(options) = by_obligation.get_mut(obligation_index) else {
                return Err(SolveError::UnknownObligationIndex {
                    action_id: id.clone(),
                    obligation_index,
                });
            };
            if options.last() == Some(&index) {
                return Err(SolveError::DuplicateCoverageIndex {
                    action_id: id.clone(),
                    obligation_index,
                });
            }
            options.push(index);
        }
    }
    for (obligation_index, options) in by_obligation.iter().enumerate() {
        if options.is_empty() {
            return Err(SolveError::Infeasible {
                obligation_id: request.obligations[obligation_index].id.clone(),
            });
        }
        if options.len() > request.certificate.max_candidates_per_obligation {
            return Err(SolveError::CandidateBoundExceeded {
                obligation_index,
                actual: options.len(),
                certified: request.certificate.max_candidates_per_obligation,
            });
        }
    }
    Ok((by_obligation, free))
}

// A stack frame saves the untried siblings and the exact point to resume coverage scanning.
struct Choice<'a> {
    index: usize,
    remaining: &'a [usize],
    cursor: usize,
}

#[derive(Default)]
struct Objective<'a> {
    total: u128,
    charges: usize,
    priorities: Vec<u32>,
    products: Vec<&'a str>,
    rules: Vec<&'a str>,
    // Canonical action indices have the same ordering as action IDs.
    indices: Vec<usize>,
}

impl<'a> Objective<'a> {
    fn reset(&mut self, total: u128) {
        self.total = total;
        self.charges = 0;
        self.priorities.clear();
        self.products.clear();
        self.rules.clear();
        self.indices.clear();
    }

    fn score(&mut self, actions: &[Action<'a>], path: &[Choice<'_>], total: u128) {
        self.reset(total);
        for choice in path {
            self.charges += usize::from(actions[choice.index].cost() > 0);
            self.indices.push(choice.index);
        }
    }

    fn compare(&mut self, other: &mut Self, actions: &[Action<'a>]) -> Ordering {
        let (a, b) = (&mut self.indices, &mut other.indices);
        let priority = |i: usize| actions[i].candidate.product_priority;
        let product = |i: usize| actions[i].candidate.product_id.as_str();
        let rule = |i: usize| actions[i].candidate.rule_id.as_str();
        (self.total, self.charges)
            .cmp(&(other.total, other.charges))
            .then_with(|| by_key(a, b, &mut self.priorities, &mut other.priorities, priority))
            .then_with(|| by_key(a, b, &mut self.products, &mut other.products, product))
            .then_with(|| by_key(a, b, &mut self.rules, &mut other.rules, rule))
            .then_with(|| {
                a.sort_unstable();
                b.sort_unstable();
                a.as_slice().cmp(b.as_slice())
            })
    }

    fn finish(mut self, actions: &[Action<'_>], fuel_consumed: u64) -> Result<Plan, SolveError> {
        self.indices.sort_unstable();
        for index in &mut self.indices {
            *index = actions[*index].original;
        }
        Ok(Plan {
            indices: self.indices,
            total: i64::try_from(self.total).map_err(|_| SolveError::MoneyOverflow)?,
            fuel_consumed,
        })
    }
}

// Build only the tie-break components needed by equal-cost plans.
// The incumbent retains its sorted sequences across comparisons.
fn by_key<T: Ord>(
    current: &[usize],
    best: &[usize],
    left: &mut Vec<T>,
    right: &mut Vec<T>,
    key: impl Fn(usize) -> T,
) -> Ordering {
    if let ([a], [b]) = (current, best) {
        return key(*a).cmp(&key(*b));
    }
    let fill = |out: &mut Vec<T>, indices: &[usize]| {
        if out.is_empty() {
            out.extend(indices.iter().copied().map(&key));
            out.sort_unstable();
        }
    };
    fill(left, current);
    fill(right, best);
    left.as_slice().cmp(right.as_slice())
}

fn visit(consumed: &mut u64, fuel: u64) -> Result<(), SolveError> {
    if *consumed == fuel {
        return Err(SolveError::FuelExhausted {
            consumed: *consumed,
        });
    }
    *consumed += 1;
    Ok(())
}

fn search(request: &SolveRequest, merge_coverage: bool) -> Result<Plan, SolveError> {
    if request.fuel == 0 {
        return Err(SolveError::ZeroFuel);
    }
    let mut actions: Vec<_> = request
        .candidates
        .iter()
        .enumerate()
        .map(|(original, candidate)| {
            let mut covers = Cow::Borrowed(candidate.covers.as_slice());
            if !covers.is_sorted() {
                covers.to_mut().sort_unstable();
            }
            Action {
                original,
                candidate,
                covers,
            }
        })
        .collect();
    actions.sort_unstable_by(|a, b| a.key().cmp(&b.key()));
    let (by_obligation, free) = validate(request, &actions)?;
    let mut consumed = 1; // root
    if merge_coverage
        && coverage::can_merge(&actions, free.len())
        && by_obligation.iter().any(|options| options.len() > 1)
    {
        if let Some(plan) = coverage::search(&actions, &by_obligation, &mut consumed, request.fuel)?
        {
            return Ok(plan);
        }
        // The frontier filled. Charge the fresh root to the same budget.
        visit(&mut consumed, request.fuel)?;
    }
    let mut covered = vec![0_usize; by_obligation.len()];
    let mut selected = vec![false; actions.len()];
    let mut path = Vec::<Choice<'_>>::new();
    let mut cursor = 0;
    let mut total = 0;
    let mut best = Objective::default();
    let mut scratch = Objective::default();
    if !by_obligation.is_empty() {
        best.total = u128::MAX;
    }
    let mut options = by_obligation.first().map_or(&[][..], Vec::as_slice);
    loop {
        let Some((&index, remaining)) = options.split_first() else {
            let Some(choice) = path.pop() else { break };
            cursor = choice.cursor;
            options = choice.remaining;
            selected[choice.index] = false;
            let action = &actions[choice.index];
            total -= action.cost();
            for &i in action.covers.iter() {
                covered[i] -= 1;
            }
            continue;
        };
        options = remaining;
        if selected[index] {
            continue;
        }
        visit(&mut consumed, request.fuel)?;
        let action = &actions[index];
        // At most usize::MAX distinct non-negative i64 prices fit in u128.
        let next = total + action.cost();
        if next > best.total {
            continue;
        }

        path.push(Choice {
            index,
            remaining,
            cursor,
        });
        selected[index] = true;
        total = next;
        for &i in action.covers.iter() {
            covered[i] += 1;
        }
        // Once covered, enumerate every subset of remaining free actions in order.
        let extensions = if cursor == covered.len() {
            remaining
        } else {
            &free
        };
        while covered.get(cursor).is_some_and(|&n| n != 0) {
            cursor += 1;
        }
        if let Some(choices) = by_obligation.get(cursor) {
            options = choices;
        } else {
            scratch.score(&actions, &path, total);
            if scratch.compare(&mut best, &actions).is_lt() {
                std::mem::swap(&mut scratch, &mut best);
            }
            options = extensions;
        }
    }
    best.finish(&actions, consumed)
}

fn project_ledger(
    request: &SolveRequest,
    selected: &[usize],
) -> Result<Vec<LedgerEntry>, SolveError> {
    let mut causal: Vec<_> = selected
        .iter()
        .map(|&i| &request.candidates[i])
        .filter(|candidate| candidate.cost.amount_minor() > 0)
        .collect();
    // Stable sort preserves action-ID order for simultaneous charges.
    causal.sort_by_key(|candidate| candidate.covers.iter().min());
    let ledger: Vec<_> = causal
        .into_iter()
        .map(|candidate| {
            let mut obligation_ids: Vec<String> = candidate
                .covers
                .iter()
                .map(|&i| request.obligations[i].id.clone())
                .collect();
            obligation_ids.sort_unstable();
            LedgerEntry {
                entry_id: format!("debit:{}", candidate.action_id),
                action_id: candidate.action_id.clone(),
                product_id: candidate.product_id.clone(),
                rule_id: candidate.rule_id.clone(),
                amount: candidate.cost.clone(),
                obligation_ids,
            }
        })
        .collect();
    for (index, committed) in request.committed_ledger_prefix.iter().enumerate() {
        if ledger.get(index) != Some(committed) {
            return Err(SolveError::LedgerPrefixMismatch { index });
        }
    }
    Ok(ledger)
}
