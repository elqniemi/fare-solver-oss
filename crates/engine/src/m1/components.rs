//! Exact uncapped M1 choices. See `spec/m1-components.md`.

use solver::{SolveError, SolveRequest};

// Direct search is cheaper for short paid histories. Free tickets can
// already require thousands of subset visits at this size.
const DIRECT_CANDIDATES: usize = 12;

fn can_split(request: &SolveRequest) -> bool {
    let bound = request.certificate.max_candidates_per_obligation;
    // Reduction must never hide an invalid candidate or an exceeded certificate.
    let mut counts = vec![0; request.obligations.len()];
    for action in &request.candidates {
        if action.cost.amount_minor() <= 0
            || action.cost.currency() != &request.currency
            || action.covers.is_empty()
            || !action.covers.windows(2).all(|pair| pair[0] < pair[1])
        {
            return false;
        }
        for &index in &action.covers {
            let Some(count) = counts.get_mut(index) else {
                return false;
            };
            *count += 1;
        }
    }
    counts.iter().all(|&count| (1..=bound).contains(&count))
        && counts.iter().any(|&count| count > 1)
}

/// M1 supplies unique action and obligation IDs. Caps stay on the whole-history path.
pub(super) fn select(request: &SolveRequest) -> Result<Vec<usize>, SolveError> {
    let short_paid = request.candidates.len() <= DIRECT_CANDIDATES
        && request.candidates.iter().all(|c| c.cost.amount_minor() > 0);
    if short_paid
        || request.certificate.max_candidates_per_obligation <= 1
        || request.fuel == 0
        || !request.committed_ledger_prefix.is_empty()
    {
        return solver::select(request);
    }
    let n = request.obligations.len();
    if n <= u128::BITS as usize {
        return solver::select_by_coverage(request);
    }
    if !can_split(request) {
        return solver::select(request);
    }
    // Only the best positive charge can be useful for identical coverage.
    let mut ranked: Vec<_> = request.candidates.iter().enumerate().collect();
    ranked.sort_unstable_by_key(|&(_, action)| {
        (
            &action.covers,
            action.cost.amount_minor(),
            action.product_priority,
            &action.product_id,
            &action.rule_id,
            &action.action_id,
        )
    });
    ranked.dedup_by_key(|(_, action)| &action.covers);

    // If every remaining choice is forced, a single linear search suffices.
    let forced = ranked
        .iter()
        .map(|(_, action)| action.covers.len())
        .sum::<usize>()
        == n;
    let mut pending = ranked.as_slice();
    let mut selected = Vec::new();
    let mut start = 0;
    let mut fuel = request.fuel;
    let mut total = 0_i64;
    while !pending.is_empty() {
        // Grow the interval until no action from inside can cross its right edge.
        let mut end = if forced { n } else { start + 1 };
        let mut len = 0;
        for (_, action) in pending {
            if action.covers[0] >= end {
                break;
            }
            end = end.max(action.covers[action.covers.len() - 1] + 1);
            len += 1;
        }
        if len == request.candidates.len() {
            return solver::select(request);
        }
        let (group, rest) = pending.split_at(len);
        let part = SolveRequest {
            currency: request.currency.clone(),
            obligations: request.obligations[start..end].to_vec(),
            candidates: group
                .iter()
                .map(|&(_, action)| {
                    let mut local = action.clone();
                    for index in &mut local.covers {
                        *index -= start;
                    }
                    local
                })
                .collect(),
            certificate: request.certificate,
            committed_ledger_prefix: Vec::new(),
            fuel,
        };
        let (local, consumed) = match solver::select_with_fuel(&part) {
            Err(SolveError::ZeroFuel | SolveError::FuelExhausted { .. }) => {
                return Err(SolveError::FuelExhausted {
                    consumed: request.fuel,
                });
            }
            result => result?,
        };
        fuel -= consumed;
        for i in local {
            let (index, action) = group[i];
            total = total
                .checked_add(action.cost.amount_minor())
                .ok_or(SolveError::MoneyOverflow)?;
            selected.push(index);
        }
        pending = rest;
        start = end;
    }
    selected.sort_unstable_by_key(|&i| &request.candidates[i].action_id);
    Ok(selected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use money::{CurrencyCode, Money};
    use solver::{CandidateAction, Obligation, ResourceCertificate};

    fn request(n: usize, choices: impl IntoIterator<Item = (i64, Vec<usize>)>) -> SolveRequest {
        let currency = CurrencyCode::new("EUR").unwrap_or_else(|error| panic!("{error}"));
        let candidates = choices
            .into_iter()
            .enumerate()
            .map(|(i, (price, covers))| CandidateAction {
                action_id: format!("action_{i:03}"),
                product_id: "single".into(),
                product_priority: 3,
                rule_id: "rule".into(),
                cost: Money::new(price, currency.clone()),
                covers,
            })
            .collect();
        SolveRequest {
            currency,
            obligations: (0..n)
                .map(|i| Obligation {
                    id: format!("ride_{i}"),
                })
                .collect(),
            candidates,
            certificate: ResourceCertificate {
                max_candidates_per_obligation: 8,
            },
            committed_ledger_prefix: vec![],
            fuel: 1_000_000,
        }
    }

    fn pairs(n: usize) -> SolveRequest {
        request(
            n,
            (0..n)
                .step_by(2)
                .flat_map(|i| [(2, vec![i, i + 1]), (1, vec![i]), (1, vec![i + 1])]),
        )
    }

    #[test]
    fn identical_coverage_preserves_priority_and_original_indices() {
        let mut input = request(128, (0..128).flat_map(|i| [(1, vec![i]), (1, vec![i])]));
        for action in input.candidates.iter_mut().skip(1).step_by(2) {
            action.product_priority = 1;
        }
        assert_eq!(select(&input), Ok((1..256).step_by(2).collect()));
        input.candidates[1].action_id = input.candidates[0].action_id.clone();
        assert_eq!(
            select(&input),
            Err(SolveError::DuplicateActionId {
                action_id: "action_000".into(),
            })
        );
    }

    #[test]
    fn independent_pairs_share_one_budget_including_roots() {
        // Four edges per pair. The mask search has one root and split parts each have one.
        for (n, budget) in [(128, 1 + 64 * 4), (130, 65 * 5)] {
            let mut input = pairs(n);
            input.fuel = budget;
            assert_eq!(select(&input), Ok((0..n * 3 / 2).step_by(3).collect()));
            for consumed in [budget - 5, budget - 1] {
                input.fuel = consumed;
                assert_eq!(select(&input), Err(SolveError::FuelExhausted { consumed }));
            }
        }
    }

    #[test]
    fn dense_zone_transfers_cross_all_service_day_boundaries() {
        // Alternating ABC and AB every 40 minutes. A 90-minute ticket can span
        // three rides, or two AB rides with a gap. Each day needs an ABC pass
        // or at least six 440-unit singles for the ABC rides alone.
        let days = [0..33, 33..69, 69..105, 105..128];
        let passes = days.iter().cloned().map(|day| (1_250, day.collect()));
        let ab_passes = days
            .iter()
            .cloned()
            .map(|day| (800, day.filter(|i| i % 2 == 1).collect()));
        let singles = (0..128).map(|i| (440, (i..(i + 3).min(128)).collect()));
        let ab = (1..128)
            .step_by(2)
            .map(|i| (320, (i..(i + 3).min(128)).step_by(2).collect()));
        let mut input = request(128, passes.chain(ab_passes).chain(singles).chain(ab));
        input.fuel = 4_096;
        assert_eq!(select(&input), Ok(vec![0, 1, 2, 3]));
    }

    #[test]
    fn coverage_gaps_and_interleaved_ties_match_the_whole_search() {
        let singles = (0..8).map(|i| (1, vec![i]));
        let passes = [0, 4].into_iter().flat_map(|i| {
            [
                (2, vec![i, i + 2]),
                (2, vec![i + 1, i + 3]),
                (2, vec![i, i + 1]),
                (2, vec![i + 2, i + 3]),
            ]
        });
        let mut input = request(8, singles.chain(passes));
        for (i, action) in input.candidates.iter_mut().enumerate() {
            action.product_id = format!("product_{}", i % 3);
        }
        input.candidates.reverse();
        assert_eq!(select(&input), solver::select(&input));
    }

    #[test]
    fn free_tickets_choose_the_earliest_tied_renewals() {
        for n in [9, 17] {
            let mut input = request(n, (0..n).map(|i| (0, (i..(i + 4).min(n)).collect())));
            input.fuel = 2 + 4 * (n as u64 - 4);
            let expected = std::iter::once(0).chain((1..n).step_by(4)).collect();
            assert_eq!(select(&input), Ok(expected));
        }
    }

    #[test]
    fn free_actions_can_change_the_global_tie_break() {
        let free = [(0, vec![0]), (0, vec![0])];
        let mut input = request(12, free.into_iter().chain((1..12).map(|i| (1, vec![i]))));
        input.candidates[0].product_priority = 1;
        input.candidates[1].product_priority = 2;
        // [1, 2, 3, ...] beats [1, 3, ...] even though [1] alone beats [1, 2].
        assert_eq!(select(&input), Ok((0..13).collect()));
    }

    #[test]
    fn original_bounds_and_combined_money_range_are_enforced() {
        let mut input = pairs(10);
        let mut extra = input.candidates[0].clone();
        extra.action_id = "extra".into();
        input.candidates.push(extra);
        input.certificate.max_candidates_per_obligation = 2;
        assert_eq!(
            select(&input),
            Err(SolveError::CandidateBoundExceeded {
                obligation_index: 0,
                actual: 3,
                certified: 2,
            })
        );
        input.certificate.max_candidates_per_obligation = 3;
        for action in &mut input.candidates {
            action.cost = Money::new(i64::MAX, input.currency.clone());
        }
        assert_eq!(select(&input), Err(SolveError::MoneyOverflow));
    }
}
