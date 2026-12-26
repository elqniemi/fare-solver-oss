//! Exact-search conformance, invariants, and independent-oracle tests.

use std::collections::BTreeSet;

use money::{CurrencyCode, Money};
use solver::{
    select, select_by_coverage, solve, CandidateAction, LedgerEntry, Obligation,
    ResourceCertificate, SolveError, SolveRequest,
};

fn currency(code: &str) -> CurrencyCode {
    CurrencyCode::new(code).unwrap_or_else(|error| panic!("fixture currency failed: {error}"))
}

fn as_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or_else(|error| panic!("fixture conversion failed: {error}"))
}

fn as_i64(value: usize) -> i64 {
    i64::try_from(value).unwrap_or_else(|error| panic!("fixture conversion failed: {error}"))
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
        cost: Money::new(amount_minor, currency("EUR")),
        covers: covers.to_vec(),
    }
}

fn request(obligations: usize, candidates: Vec<CandidateAction>) -> SolveRequest {
    SolveRequest {
        currency: currency("EUR"),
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

#[track_caller]
fn solved(request: &SolveRequest) -> solver::SolveResult {
    let result = solve(request).unwrap_or_else(|error| panic!("solve failed: {error:?}"));
    let indices = select(request).unwrap_or_else(|error| panic!("select failed: {error:?}"));
    assert_eq!(select_by_coverage(request), Ok(indices.clone()));
    let ids: Vec<_> = indices
        .iter()
        .map(|&i| request.candidates[i].action_id.as_str())
        .collect();
    assert_eq!(ids, result.selected_action_ids);
    result
}

#[track_caller]
fn rejected(request: &SolveRequest, expected: SolveError) {
    assert_eq!(solve(request), Err(expected.clone()));
    assert_eq!(select_by_coverage(request), Err(expected.clone()));
    assert_eq!(select(request), Err(expected));
}

#[test]
fn normative_objective_resolves_every_tie_component() {
    let fewer_charges = solved(&request(
        2,
        vec![
            action("single_1", "B_SINGLE", 11, "rule", 300, &[0]),
            action("pass", "Z_PASS", 20, "rule", 600, &[0, 1]),
            action("single_2", "B_SINGLE", 11, "rule", 300, &[1]),
        ],
    ));
    assert_eq!(fewer_charges.selected_action_ids, ["pass"]);

    let baseline = action("a", "B", 10, "rule_b", 300, &[0]);
    for (alternative, winner) in [
        (action("z", "Z", 5, "rule_z", 300, &[0]), "z"),
        (action("z", "A", 10, "rule_z", 300, &[0]), "z"),
        (action("z", "B", 10, "rule_a", 300, &[0]), "z"),
        (action("z", "B", 10, "rule_b", 300, &[0]), "a"),
    ] {
        let input = request(1, vec![alternative, baseline.clone()]);
        assert_eq!(solved(&input).selected_action_ids, [winner], "{input:?}");
    }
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
    for pass_price in [0, 100] {
        let input = request(
            2,
            vec![
                action("cover_all", "PASS", 10, "rule", pass_price, &[0, 1]),
                action("free_late", "TRANSFER", 0, "rule", 0, &[1]),
            ],
        );
        let expected = ["cover_all".to_owned(), "free_late".to_owned()];
        assert_eq!(
            brute_force_oracle(2, &input.candidates),
            Some(expected.to_vec())
        );
        assert_eq!(solved(&input).selected_action_ids, expected);
    }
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
    rejected(&input, SolveError::FuelExhausted { consumed: 4 });
    input.fuel = 5;
    let result = solved(&input);
    assert_eq!(result.selected_action_ids, ["a_pass"]);
    assert_eq!(result.fuel_consumed, 5);
}

#[test]
fn all_pairs_of_five_obligation_subsets_match_direct_search() {
    // Charging one unit per index ties exact covers, including noncontiguous ones.
    let bundle = |id: &str, mask: usize| {
        let covers: Vec<_> = (0..5).filter(|i| mask & (1 << i) != 0).collect();
        let product = if mask % 2 == 0 { "A" } else { "Z" };
        action(
            id,
            product,
            as_u32(mask % 3),
            "rule",
            as_i64(covers.len()),
            &covers,
        )
    };
    for left in 1..32 {
        for right in 1..32 {
            let check = |input: &SolveRequest| {
                assert_eq!(select_by_coverage(input), select(input), "{left}, {right}");
            };
            let mut candidates = vec![bundle("z", left), bundle("a", right)];
            candidates.extend((0..5).map(|i| action(&format!("s{i}"), "M", 1, "rule", 1, &[i])));
            let mut input = request(5, candidates);
            check(&input);
            for candidate in &mut input.candidates {
                candidate.cost = Money::new(0, input.currency.clone());
                candidate.product_priority = 1;
            }
            check(&input);
        }
    }
}

#[test]
fn coverage_frontier_shares_prefixes_through_the_high_bit() {
    for (n, price) in [(64, 1), (128, 1), (128, 0)] {
        let windows = (0..n)
            .map(|i| {
                let covers: Vec<_> = (i..(i + 4).min(n)).collect();
                action(&format!("t{i:03}"), "SINGLE", 3, "rule", price, &covers)
            })
            .collect();
        let mut input = request(n, windows);
        // Empty root, one first ticket, four choices at each prefix 4..n.
        input.fuel = 2 + 4 * (n as u64 - 4);
        let expected = (0..n).step_by(4).collect::<Vec<_>>();
        assert_eq!(select_by_coverage(&input), Ok(expected));
        input.fuel -= 1;
        assert_eq!(
            select_by_coverage(&input),
            Err(SolveError::FuelExhausted {
                consumed: input.fuel
            })
        );
    }
}

#[test]
fn a_full_frontier_restarts_with_only_the_remaining_fuel() {
    // Distinct masks cover 0, each omitting 1. Every branch then needs z.
    let mut choices: Vec<_> = (0..1_025)
        .map(|mask| {
            let mut covers = vec![0];
            covers.extend((2..13).filter(|i| mask & (1 << (i - 2)) != 0));
            action(&format!("a{mask:04}"), "A", 0, "rule", 1, &covers)
        })
        .collect();
    choices.push(action("z", "B", 0, "rule", 1, &(1..13).collect::<Vec<_>>()));
    let mut input = request(13, choices);
    // Each search has a root. The ordinary search visits two nodes per branch.
    input.fuel = 1 + 1_025 + 1 + 2 * 1_025;
    assert_eq!(select_by_coverage(&input), Ok(vec![0, 1_025]));
    for consumed in [1_026, input.fuel - 1] {
        input.fuel = consumed;
        assert_eq!(
            select_by_coverage(&input),
            Err(SolveError::FuelExhausted { consumed })
        );
    }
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
    rejected(&input, SolveError::FuelExhausted { consumed: 10 });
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
    rejected(&extended, SolveError::LedgerPrefixMismatch { index: 0 });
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
    rejected(&input, SolveError::ZeroFuel);

    input.fuel = 1;
    input.candidates[0].covers = Vec::new();
    rejected(
        &input,
        SolveError::EmptyCoverage {
            action_id: "action".to_owned(),
        },
    );

    input.candidates[0].covers = vec![0, 0];
    rejected(
        &input,
        SolveError::DuplicateCoverageIndex {
            action_id: "action".to_owned(),
            obligation_index: 0,
        },
    );

    input.candidates[0].covers = vec![1];
    rejected(
        &input,
        SolveError::UnknownObligationIndex {
            action_id: "action".to_owned(),
            obligation_index: 1,
        },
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
    rejected(
        &duplicate_obligation,
        SolveError::DuplicateObligationId {
            obligation_id: "obligation_0".to_owned(),
        },
    );

    let duplicate_action = request(
        1,
        vec![
            action("same", "A", 10, "rule", 1, &[0]),
            action("same", "B", 10, "rule", 1, &[0]),
        ],
    );
    rejected(
        &duplicate_action,
        SolveError::DuplicateActionId {
            action_id: "same".to_owned(),
        },
    );

    let mut mismatched = request(1, vec![action("action", "A", 10, "rule", 1, &[0])]);
    let usd = currency("USD");
    mismatched.candidates[0].cost = Money::new(1, usd.clone());
    rejected(
        &mismatched,
        SolveError::CurrencyMismatch {
            action_id: "action".to_owned(),
            expected: currency("EUR"),
            actual: usd,
        },
    );

    let negative = request(1, vec![action("action", "A", 10, "rule", -1, &[0])]);
    rejected(
        &negative,
        SolveError::NegativeCost {
            action_id: "action".to_owned(),
            amount_minor: -1,
        },
    );

    let infeasible = request(1, Vec::new());
    rejected(
        &infeasible,
        SolveError::Infeasible {
            obligation_id: "obligation_0".to_owned(),
        },
    );

    let overflow = request(
        2,
        vec![
            action("a", "A", 10, "rule", i64::MAX, &[0]),
            action("b", "B", 10, "rule", i64::MAX, &[1]),
        ],
    );
    rejected(&overflow, SolveError::MoneyOverflow);
}

#[test]
fn shuffled_invalid_candidate_sets_choose_the_same_error() {
    let mut bad_currency = action("z_bad_currency", "PRODUCT", 10, "rule", 1, &[0]);
    bad_currency.cost = Money::new(1, currency("USD"));
    let bad_negative = action("a_bad_negative", "PRODUCT", 10, "rule", -1, &[0]);
    let forward = request(1, vec![bad_currency.clone(), bad_negative.clone()]);
    let reverse = request(1, vec![bad_negative, bad_currency]);
    for input in [forward, reverse] {
        rejected(
            &input,
            SolveError::NegativeCost {
                action_id: "a_bad_negative".to_owned(),
                amount_minor: -1,
            },
        );
    }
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
    rejected(
        &input,
        SolveError::CandidateBoundExceeded {
            obligation_index: 0,
            actual: 2,
            certified: 1,
        },
    );
}

#[derive(Default, Eq, Ord, PartialEq, PartialOrd)]
struct OracleObjective<'a> {
    total: u128,
    charge_count: usize,
    priorities: Vec<u32>,
    products: Vec<&'a str>,
    rules: Vec<&'a str>,
    actions: Vec<&'a str>,
}

fn brute_force_oracle(obligations: usize, candidates: &[CandidateAction]) -> Option<Vec<String>> {
    assert!(obligations <= 8);
    assert!(candidates.len() < usize::BITS as usize);
    let required = (0..obligations).collect::<BTreeSet<_>>();
    let mut best = None;
    for mask in 0..(1_usize << candidates.len()) {
        let mut coverage = BTreeSet::new();
        let mut objective = OracleObjective::default();
        for (index, candidate) in candidates.iter().enumerate() {
            if mask & (1 << index) == 0 {
                continue;
            }
            coverage.extend(candidate.covers.iter().copied());
            objective.total += u128::from(candidate.cost.amount_minor().unsigned_abs());
            objective.charge_count += usize::from(candidate.cost.amount_minor() > 0);
            objective.priorities.push(candidate.product_priority);
            objective.products.push(&candidate.product_id);
            objective.rules.push(&candidate.rule_id);
            objective.actions.push(&candidate.action_id);
        }
        if coverage != required {
            continue;
        }
        objective.priorities.sort_unstable();
        objective.products.sort_unstable();
        objective.rules.sort_unstable();
        objective.actions.sort_unstable();
        if best.as_ref().is_none_or(|current| objective < *current) {
            best = Some(objective);
        }
    }
    best.map(|winner| winner.actions.into_iter().map(str::to_owned).collect())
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
        check_subset_oracle(obligation_count, seed, candidates.clone());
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
        check_subset_oracle(obligation_count, seed, candidates);
    }
}

fn check_subset_oracle(n: usize, seed: usize, candidates: Vec<CandidateAction>) {
    let Some(expected) = brute_force_oracle(n, &candidates) else {
        panic!("oracle found no plan for seed {seed}");
    };
    let actual = solved(&request(n, candidates));
    assert_eq!(actual.selected_action_ids, expected, "seed {seed}");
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
            amount: Money::new(25, currency("EUR")),
            obligation_ids: vec!["obligation_0".to_owned()],
        }]
    );
}
