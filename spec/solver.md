# Exact solver kernel v1

The solver receives an ordered obligation list, an explicit finite candidate-action list, and a
positive fuel budget. It performs no I/O, clock access, randomness, hashing with unstable
iteration order, or approximation.

Each candidate action declares a stable action ID, product ID, product priority, rule ID, non-negative integer
minor-unit cost in the policy currency, and the nonempty set of obligation indices it covers. An
action can be selected at most once. A plan is feasible only when every obligation is covered.
Candidate references outside the obligation range, duplicate IDs, duplicate coverage indices,
currency mismatches, and empty coverage are typed input failures.

## Objective

Feasible plans are compared by this complete lexicographic objective:

1. minimum total integer-minor-unit cost;
2. minimum number of selected charge-producing actions;
3. ascending selected product-priority sequence;
4. ascending selected product-ID sequence;
5. ascending selected rule-ID sequence; and
6. ascending selected action-ID sequence.

The ID sequences contain one entry per selected action and are sorted before comparison. This is
a total deterministic order. Input iteration order never participates in the objective.

## Search and fuel

The exact branch search chooses the first uncovered obligation and explores every candidate that
covers it in canonical action order. A dominance bound may discard a branch only when its current
cost already exceeds the best complete cost; equal-cost branches remain reachable for later
objective components. Once coverage is complete, the search also explores every subset of
unselected zero-cost actions because one can still change a later lexicographic objective
component. Positive-cost redundant actions cannot improve the first two components and are
discarded. Each visited search node consumes exactly one unit of caller-supplied fuel.
If the next node cannot be visited, evaluation returns `FUEL_EXHAUSTED` and no plan or ledger.

The resource certificate bounds candidate count before evaluation. Policies outside a certified
bound fail before search. A separately implemented exhaustive subset oracle covers up to eight
obligations in tests and must select the identical plan.

## Ledger projection

Selected actions are projected in the causal order of their first covered obligation, then action
ID. One debit entry is appended per positive-cost selected action. Extending a history may append
entries but never rewrites an already committed entry supplied as a ledger prefix. A mismatched
prefix is a typed state failure; no replacement ledger is returned.
