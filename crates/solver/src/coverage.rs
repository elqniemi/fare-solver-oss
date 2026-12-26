//! Bounded equal-coverage search (G-01).

use std::collections::BTreeMap;

use super::{visit, Action, Objective, Plan, SolveError};

const MAX_PENDING: usize = 1_024;

// In either case fewer actions win at equal cost. For paid actions this is
// the charge count. For free actions of one priority the shorter sequence
// wins, so the same count can stand in for the priority comparison.
pub(super) fn can_merge(actions: &[Action<'_>], free: usize) -> bool {
    free == 0
        || (free == actions.len()
            && actions.windows(2).all(|pair| {
                pair[0].candidate.product_priority == pair[1].candidate.product_priority
            }))
}

// Each extension sets a new bit, so numeric mask order is topological.
// Equal masks admit exactly the same useful remaining actions. Tied counts
// give equal-length sequences, whose order survives sorted merges.
pub(super) fn search(
    actions: &[Action<'_>],
    by_obligation: &[Vec<usize>],
    consumed: &mut u64,
    fuel: u64,
) -> Result<Option<Plan>, SolveError> {
    // Validation guarantees 1..=128 obligations and in-range indices.
    let complete = u128::MAX >> (u128::BITS as usize - by_obligation.len());
    let masks: Vec<_> = actions
        .iter()
        .map(|action| action.covers.iter().fold(0_u128, |bits, i| bits | (1 << i)))
        .collect();
    let mut pending = BTreeMap::from([(0_u128, Objective::default())]);
    let mut ceiling = u128::MAX;
    let mut trial = Objective::default();
    let mut shared = Vec::new();
    while let Some((covered, mut prefix)) = pending.pop_first() {
        // Every remaining continuation shares this prefix. Compare only suffixes.
        if pending.is_empty() {
            shared.append(&mut prefix.indices);
            prefix.charges = 0;
        }
        let Some(options) = by_obligation.get(covered.trailing_ones() as usize) else {
            // The complete mask is the largest possible key and always pops last.
            prefix.indices = shared;
            return prefix.finish(actions, *consumed).map(Some);
        };
        if prefix.total > ceiling {
            continue;
        }
        for &index in options {
            visit(consumed, fuel)?;
            // A path contains at most 128 nonnegative i64 costs.
            let total = prefix.total + actions[index].cost();
            if total > ceiling {
                continue;
            }
            let mask = covered | masks[index];
            if mask == complete {
                ceiling = total;
            }
            if pending.len() == MAX_PENDING && !pending.contains_key(&mask) {
                return Ok(None);
            }
            let best = pending.entry(mask).or_insert_with(|| Objective {
                total: u128::MAX,
                ..Objective::default()
            });
            let charges = prefix.charges + 1;
            if (total, charges) > (best.total, best.charges) {
                continue;
            }
            trial.reset(total);
            trial.charges = charges;
            trial.indices.reserve(charges);
            trial.indices.extend_from_slice(&prefix.indices);
            trial.indices.push(index);
            if trial.compare(best, actions).is_lt() {
                std::mem::swap(&mut trial, best);
            }
        }
    }
    Ok(None)
}
