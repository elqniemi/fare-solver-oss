//! Exact-search conformance, invariants, and independent-oracle tests.

use std::collections::BTreeSet;

use money::{CurrencyCode, Money};
use solver::{
    select, solve, CandidateAction, LedgerEntry, Obligation, ResourceCertificate, SolveError,
    SolveRequest,
};

fn eur() -> CurrencyCode {
    match CurrencyCode::new("EUR") {
        Ok(currency) => currency,
        Err(error) => panic!("fixture currency failed: {error}"),
    }
}

fn as_u32(value: usize) -> u32 {
    match u32::try_from(value) {
        Ok(value) => value,
        Err(error) => panic!("fixture u32 conversion failed: {error}"),
    }
}

fn as_i64(value: usize) -> i64 {
    match i64::try_from(value) {
        Ok(value) => value,
        Err(error) => panic!("fixture i64 conversion failed: {error}"),
    }
}

fn action(
    action_id: &str,
    product_id: &str,
    priority: u32,
    rule_id: &str,
    amount_minor: i64,
    covers: &[usize],
) -> CandidateAction {
    CandidateAction {
        action_id: action_id.to_owned(),
        product_id: product_id.to_owned(),
        product_priority: priority,
        rule_id: rule_id.to_owned(),
        cost: Money::new(amount_minor, eur()),
        covers: covers.to_vec(),
    }
}

fn request(obligations: usize, candidates: Vec<CandidateAction>) -> SolveRequest {
    SolveRequest {
        currency: eur(),
        obligations: (0..obligations)
            .map(|index| Obligation {
                id: format!("obligation_{index}"),
            })
            .collect(),
        certificate: ResourceCertificate {
            max_candidates_per_obligation: candidates.len(),
        },
        candidates,
        committed_ledger_prefix: Vec::new(),
        fuel: 1_000_000,
    }
}

fn solved(request: &SolveRequest) -> solver::SolveResult {
    match solve(request) {
        Ok(result) => result,
        Err(error) => panic!("solve failed: {error:?}"),
    }
}

#[test]
fn normative_objective_resolves_every_tie_component() {
    let fewer_charges = solved(&request(
        2,
        vec![
            action("single_1", "B_SINGLE", 11, "rule", 300, &[0]),
            action("pass", "A_PASS", 10, "rule", 600, &[0, 1]),
            action("single_2", "B_SINGLE", 11, "rule", 300, &[1]),
        ],
    ));
    assert_eq!(fewer_charges.selected_action_ids, ["pass"]);

    let priority = solved(&request(
        1,
        vec![
            action("action_a", "B_PRODUCT", 20, "rule", 300, &[0]),
            action("action_z", "Z_PRODUCT", 10, "rule", 300, &[0]),
        ],
    ));
    assert_eq!(priority.selected_action_ids, ["action_z"]);

    let product_id = solved(&request(
        1,
        vec![
            action("action_a", "B_PRODUCT", 10, "rule", 300, &[0]),
            action("action_z", "A_PRODUCT", 10, "rule", 300, &[0]),
        ],
    ));
    assert_eq!(product_id.selected_action_ids, ["action_z"]);

    let rule_id = solved(&request(
        1,
        vec![
            action("action_a", "PRODUCT", 10, "rule_b", 300, &[0]),
            action("action_z", "PRODUCT", 10, "rule_a", 300, &[0]),
        ],
    ));
    assert_eq!(rule_id.selected_action_ids, ["action_z"]);

    let action_id = solved(&request(
        1,
        vec![
            action("action_z", "PRODUCT", 10, "rule", 300, &[0]),
            action("action_a", "PRODUCT", 10, "rule", 300, &[0]),
        ],
    ));
    assert_eq!(action_id.selected_action_ids, ["action_a"]);
}

#[test]
fn tie_breaks_follow_each_new_best_plan() {
    let input = request(
        1,
        vec![
            action("a", "A", 10, "a", 100, &[0]),
            action("b", "A", 10, "a", 100, &[0]),
            action("c", "Z", 5, "z", 100, &[0]),
            action("d", "B", 5, "z", 100, &[0]),
            action("e", "B", 5, "b", 100, &[0]),
            action("f", "B", 5, "b", 100, &[0]),
        ],
    );
    assert_eq!(solved(&input).selected_action_ids, ["e"]);
}

#[test]
fn redundant_zero_cost_actions_remain_reachable_after_complete_coverage() {
    let input = request(
        2,
        vec![
            action("cover_all", "PASS", 10, "rule", 100, &[0, 1]),
            action("free_late", "TRANSFER", 0, "rule", 0, &[1]),
        ],
    );
    let expected = brute_force_oracle(2, &input.candidates);
    assert_eq!(
        expected,
        Some(vec!["cover_all".to_owned(), "free_late".to_owned()])
    );
    assert_eq!(
        solved(&input).selected_action_ids,
        expected.unwrap_or_default()
    );
}

#[test]
fn shuffled_candidate_iteration_is_byte_for_byte_irrelevant() {
    let candidates = vec![
        action("single_1", "SINGLE", 10, "rule", 300, &[0]),
        action("single_2", "SINGLE", 10, "rule", 300, &[1]),
        action("day_pass", "PASS", 10, "rule", 600, &[0, 1]),
        action("free_reuse", "PASS", 10, "rule", 0, &[1]),
    ];
    let expected = solved(&request(2, candidates.clone()));
    for permutation in [
        vec![2, 0, 3, 1],
        vec![3, 2, 1, 0],
        vec![1, 3, 0, 2],
        vec![0, 1, 2, 3],
    ] {
        let shuffled = permutation
            .into_iter()
            .map(|index| candidates[index].clone())
            .collect();
        assert_eq!(solved(&request(2, shuffled)), expected);
    }
}

#[test]
fn fuel_exhaustion_discards_an_already_found_plan() {
    let mut input = request(
        2,
        vec![
            action("a_pass", "PASS", 10, "rule", 600, &[0, 1]),
            action("b_single_1", "SINGLE", 10, "rule", 300, &[0]),
            action("c_single_2", "SINGLE", 10, "rule", 300, &[1]),
        ],
    );
    input.fuel = 4;
    assert_eq!(
        solve(&input),
        Err(SolveError::FuelExhausted { consumed: 4 })
    );
    input.fuel = 5;
    let result = solved(&input);
    assert_eq!(result.selected_action_ids, ["a_pass"]);
    assert_eq!(result.fuel_consumed, 5);
}

#[test]
fn overlapping_free_actions_preserve_fuel_and_original_indices() {
    let mut input = request(
        2,
        vec![
            action("c", "C", 0, "rule", 0, &[1]),
            action("d", "Z", 10, "rule", 100, &[0]),
            action("a", "A", 10, "rule", 100, &[1, 0]),
            action("b", "B", 0, "rule", 0, &[1]),
        ],
    );
    // Root, four subsets under a, then d with a pruned and two free branches of two nodes.
    input.fuel = 1 + 4 + (1 + 1 + 2 + 2);
    let result = solved(&input);
    assert_eq!(result.fuel_consumed, input.fuel);
    assert_eq!(result.selected_action_ids, ["a", "b", "c"]);
    assert_eq!(select(&input), Ok(vec![2, 3, 0]));
    input.fuel -= 1;
    assert_eq!(
        select(&input),
        Err(SolveError::FuelExhausted { consumed: 10 })
    );
}

#[test]
fn long_single_choice_history_uses_bounded_call_stack() {
    let count = 16_384;
    let candidates = (0..count)
        .map(|index| action(&format!("{index:05}"), "SINGLE", 0, "rule", 1, &[index]))
        .collect();
    assert_eq!(
        select(&request(count, candidates)),
        Ok((0..count).collect())
    );
}

#[test]
fn ledger_prefix_is_append_only_or_fails_loudly() {
    let original = solved(&request(
        1,
        vec![action("a_old", "SINGLE", 10, "rule", 300, &[0])],
    ));
    let mut extended = request(
        2,
        vec![
            action("a_old", "SINGLE", 10, "rule", 300, &[0]),
            action("b_new", "SINGLE", 10, "rule", 300, &[1]),
        ],
    );
    extended.committed_ledger_prefix = original.ledger.clone();
    let appended = solved(&extended);
    assert_eq!(&appended.ledger[..original.ledger.len()], original.ledger);
    assert_eq!(appended.ledger.len(), 2);

    extended
        .candidates
        .push(action("all_replacement", "PASS", 1, "rule", 100, &[0, 1]));
    extended.certificate.max_candidates_per_obligation = extended.candidates.len();
    assert_eq!(
        solve(&extended),
        Err(SolveError::LedgerPrefixMismatch { index: 0 })
    );
    assert_eq!(
        select(&extended),
        Err(SolveError::LedgerPrefixMismatch { index: 0 })
    );
}

#[test]
fn ledger_prefix_monotonicity_holds_for_generated_history_extensions() {
    for history_len in 1..=8 {
        let candidates: Vec<CandidateAction> = (0..history_len)
            .map(|index| {
                action(
                    &format!("action_{index:02}"),
                    "SINGLE",
                    10,
                    "rule",
                    as_i64((index * 53) % 211 + 1),
                    &[index],
                )
            })
            .collect();
        let full = solved(&request(history_len, candidates.clone()));
        for prefix_len in 1..=history_len {
            let prefix_candidates = candidates[..prefix_len].to_vec();
            let prefix = solved(&request(prefix_len, prefix_candidates));
            assert_eq!(
                &full.ledger[..prefix.ledger.len()],
                prefix.ledger,
                "history {history_len}, prefix {prefix_len}"
            );
            let mut verified = request(history_len, candidates.clone());
            verified.committed_ledger_prefix = prefix.ledger;
            assert_eq!(solved(&verified), full);
        }
    }
}

#[test]
fn ledger_projection_is_causal_and_omits_zero_cost_actions() {
    let result = solved(&request(
        3,
        vec![
            action("later", "SINGLE", 10, "rule", 200, &[2]),
            action("early_z", "SINGLE", 10, "rule", 100, &[0]),
            action("early_a", "SINGLE", 10, "rule", 100, &[0, 1]),
            action("free", "TRANSFER", 10, "rule", 0, &[1]),
        ],
    ));
    assert_eq!(result.selected_action_ids, ["early_a", "later"]);
    assert_eq!(
        result
            .ledger
            .iter()
            .map(|entry| entry.action_id.as_str())
            .collect::<Vec<_>>(),
        ["early_a", "later"]
    );
    assert_eq!(result.total.amount_minor(), 300);
}

#[test]
fn invalid_inputs_report_stable_typed_failures() {
    let mut input = request(1, vec![action("action", "PRODUCT", 10, "rule", 1, &[0])]);
    input.fuel = 0;
    assert_eq!(solve(&input), Err(SolveError::ZeroFuel));

    input.fuel = 1;
    input.candidates[0].covers = Vec::new();
    assert_eq!(
        solve(&input),
        Err(SolveError::EmptyCoverage {
            action_id: "action".to_owned()
        })
    );

    input.candidates[0].covers = vec![0, 0];
    assert_eq!(
        solve(&input),
        Err(SolveError::DuplicateCoverageIndex {
            action_id: "action".to_owned(),
            obligation_index: 0
        })
    );

    input.candidates[0].covers = vec![1];
    assert_eq!(
        solve(&input),
        Err(SolveError::UnknownObligationIndex {
            action_id: "action".to_owned(),
            obligation_index: 1
        })
    );
}

#[test]
fn identity_currency_cost_and_feasibility_failures_are_typed() {
    let mut duplicate_obligation = request(
        2,
        vec![
            action("a", "PRODUCT", 10, "rule", 1, &[0]),
            action("b", "PRODUCT", 10, "rule", 1, &[1]),
        ],
    );
    duplicate_obligation.obligations[1].id = "obligation_0".to_owned();
    assert_eq!(
        solve(&duplicate_obligation),
        Err(SolveError::DuplicateObligationId {
            obligation_id: "obligation_0".to_owned()
        })
    );

    let duplicate_action = request(
        1,
        vec![
            action("same", "A", 10, "rule", 1, &[0]),
            action("same", "B", 10, "rule", 1, &[0]),
        ],
    );
    assert_eq!(
        solve(&duplicate_action),
        Err(SolveError::DuplicateActionId {
            action_id: "same".to_owned()
        })
    );

    let mut currency = request(1, vec![action("action", "A", 10, "rule", 1, &[0])]);
    let usd = match CurrencyCode::new("USD") {
        Ok(currency) => currency,
        Err(error) => panic!("fixture currency failed: {error}"),
    };
    currency.candidates[0].cost = Money::new(1, usd.clone());
    assert_eq!(
        solve(&currency),
        Err(SolveError::CurrencyMismatch {
            action_id: "action".to_owned(),
            expected: eur(),
            actual: usd,
        })
    );

    let negative = request(1, vec![action("action", "A", 10, "rule", -1, &[0])]);
    assert_eq!(
        solve(&negative),
        Err(SolveError::NegativeCost {
            action_id: "action".to_owned(),
            amount_minor: -1,
        })
    );

    let infeasible = request(1, Vec::new());
    assert_eq!(
        solve(&infeasible),
        Err(SolveError::Infeasible {
            obligation_id: "obligation_0".to_owned()
        })
    );

    let overflow = request(
        2,
        vec![
            action("a", "A", 10, "rule", i64::MAX, &[0]),
            action("b", "B", 10, "rule", i64::MAX, &[1]),
        ],
    );
    assert_eq!(solve(&overflow), Err(SolveError::MoneyOverflow));
    assert_eq!(select(&overflow), Err(SolveError::MoneyOverflow));
}

#[test]
fn shuffled_invalid_candidate_sets_choose_the_same_error() {
    let usd = match CurrencyCode::new("USD") {
        Ok(currency) => currency,
        Err(error) => panic!("fixture currency failed: {error}"),
    };
    let bad_currency = CandidateAction {
        action_id: "z_bad_currency".to_owned(),
        product_id: "PRODUCT".to_owned(),
        product_priority: 10,
        rule_id: "rule".to_owned(),
        cost: Money::new(1, usd),
        covers: vec![0],
    };
    let bad_negative = action("a_bad_negative", "PRODUCT", 10, "rule", -1, &[0]);
    let forward = request(1, vec![bad_currency.clone(), bad_negative.clone()]);
    let reverse = request(1, vec![bad_negative, bad_currency]);
    assert_eq!(solve(&forward), solve(&reverse));
    assert_eq!(
        solve(&forward),
        Err(SolveError::NegativeCost {
            action_id: "a_bad_negative".to_owned(),
            amount_minor: -1,
        })
    );
}

#[test]
fn certified_candidate_bound_is_enforced_before_search() {
    let mut input = request(
        1,
        vec![
            action("a", "A", 10, "rule", 1, &[0]),
            action("b", "B", 10, "rule", 1, &[0]),
        ],
    );
    input.certificate.max_candidates_per_obligation = 1;
    assert_eq!(
        solve(&input),
        Err(SolveError::CandidateBoundExceeded {
            obligation_index: 0,
            actual: 2,
            certified: 1
        })
    );
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct OracleObjective {
    total: u128,
    charge_count: usize,
    priorities: Vec<u32>,
    products: Vec<String>,
    rules: Vec<String>,
    actions: Vec<String>,
}

fn brute_force_oracle(obligations: usize, candidates: &[CandidateAction]) -> Option<Vec<String>> {
    assert!(obligations <= 8);
    assert!(candidates.len() < usize::BITS as usize);
    let mut best: Option<(OracleObjective, Vec<String>)> = None;
    for mask in 0..(1_usize << candidates.len()) {
        let mut coverage = BTreeSet::new();
        let mut total = 0_u128;
        let mut priorities = Vec::new();
        let mut products = Vec::new();
        let mut rules = Vec::new();
        let mut actions = Vec::new();
        let mut charge_count = 0;
        for (index, candidate) in candidates.iter().enumerate() {
            if mask & (1 << index) == 0 {
                continue;
            }
            coverage.extend(candidate.covers.iter().copied());
            total += u128::from(candidate.cost.amount_minor().unsigned_abs());
            charge_count += usize::from(candidate.cost.amount_minor() > 0);
            priorities.push(candidate.product_priority);
            products.push(candidate.product_id.clone());
            rules.push(candidate.rule_id.clone());
            actions.push(candidate.action_id.clone());
        }
        if coverage != (0..obligations).collect() {
            continue;
        }
        priorities.sort_unstable();
        products.sort();
        rules.sort();
        actions.sort();
        let objective = OracleObjective {
            total,
            charge_count,
            priorities,
            products,
            rules,
            actions: actions.clone(),
        };
        if best
            .as_ref()
            .is_none_or(|(current, _)| objective < *current)
        {
            best = Some((objective, actions));
        }
    }
    best.map(|(_, actions)| actions)
}

#[test]
fn exact_search_matches_independent_subset_oracle_through_eight_obligations() {
    for seed in 0..32_usize {
        let obligation_count = seed % 8 + 1;
        let mut candidates: Vec<CandidateAction> = (0..obligation_count)
            .map(|index| {
                action(
                    &format!("single_{index}"),
                    &format!("PRODUCT_{}", (index + seed) % 3),
                    as_u32((index + seed) % 4),
                    &format!("rule_{}", index % 2),
                    as_i64((index * 37 + seed * 11) % 400 + 1),
                    &[index],
                )
            })
            .collect();
        candidates.push(action(
            "all",
            "PASS",
            as_u32(seed % 5),
            "rule_pass",
            as_i64(obligation_count * 170 + seed % 7),
            &(0..obligation_count).collect::<Vec<_>>(),
        ));
        if obligation_count > 1 {
            candidates.push(action(
                "prefix",
                "BUNDLE",
                2,
                "rule_bundle",
                as_i64(obligation_count * 90 + seed % 13),
                &(0..=(obligation_count / 2)).collect::<Vec<_>>(),
            ));
        }
        candidates.push(action(
            "free_late",
            "TRANSFER",
            as_u32(seed % 3),
            "rule_transfer",
            0,
            &[obligation_count - 1],
        ));
        candidates.push(action(
            "free_redundant",
            "PROMOTION",
            as_u32(seed % 2),
            "rule_promotion",
            0,
            &(0..obligation_count).collect::<Vec<_>>(),
        ));
        let Some(expected) = brute_force_oracle(obligation_count, &candidates) else {
            panic!("oracle found no plan for seed {seed}");
        };
        let actual = solved(&request(obligation_count, candidates));
        assert_eq!(actual.selected_action_ids, expected, "seed {seed}");
    }
}

#[test]
fn empty_obligation_set_has_the_exact_empty_plan() {
    let result = solved(&request(0, Vec::new()));
    assert!(result.selected_action_ids.is_empty());
    assert!(result.ledger.is_empty());
    assert_eq!(result.total.amount_minor(), 0);
    assert_eq!(result.fuel_consumed, 1);
}

#[test]
fn ledger_prefix_value_shape_is_stable() {
    let result = solved(&request(
        1,
        vec![action("action", "PRODUCT", 10, "rule", 25, &[0])],
    ));
    assert_eq!(
        result.ledger,
        [LedgerEntry {
            entry_id: "debit:action".to_owned(),
            action_id: "action".to_owned(),
            product_id: "PRODUCT".to_owned(),
            rule_id: "rule".to_owned(),
            amount: Money::new(25, eur()),
            obligation_ids: vec!["obligation_0".to_owned()],
        }]
    );
}
