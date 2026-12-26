# Exact M1 boarding choices

The M1 engine can reduce uncapped histories using the
[solver objective](solver.md#objective). It checks the original per-obligation
candidate bound before reducing any choices. A committed ledger prefix requires
the ordinary whole-history search. Spend caps have their own
[selection rules](policy-ir.md#spend-caps-with-single-ticket-transfers).

## Forced purchases

When the certificate allows one candidate per boarding and the generated
covers concatenate to the entire ordered history, every candidate is mandatory.
Selecting them directly has the same result as a search with a single path.
This includes zero-cost tickets with exclusive boardings. Reserve one unit
of fuel per candidate plus the root. A gap or overlap requires the ordinary
solver checks.

## Equal coverage

With strictly positive prices, two partial plans covering the same obligations
have identical useful continuations. Any action that covers a remaining
obligation is absent from both. Every other action would add a positive
charge without improving coverage.

Total price and charge count add across a prefix and its continuation. Ties in
both imply equal-length sequences because every selected action has positive
cost. Merging the same sorted sequence into two equal-length sorted sequences
preserves their lexicographic order. This applies in turn to priorities, product
IDs, rule IDs and action IDs. Only the better prefix can win.

The same reduction holds when **all** candidates are free and have the same
priority. Cost and charge count are zero. Every priority sequence consists
of copies of one value, so the shorter sequence wins. This makes action count
the first tie-break, rules out redundant tickets and gives equal-length
sequences for the remaining ID comparisons. Products and rules can differ.
For example, suppose 17 boardings fit within one transfer window and each
ticket covers up to four consecutive boardings. At least five tickets are
needed. Starts 0, 1, 5, 9 and 13 are the earliest ties for a single product.

Mixed free and paid candidates or free candidates with different priorities
retain the ordinary search. A redundant free ticket can improve a priority
sequence in these cases.

## Bounded search

For histories of up to 128 obligations the engine can represent coverage as
an integer with one bit per obligation. Start with the empty plan at mask zero.
Visit masks in increasing numeric order. At each mask, try every candidate for
the first uncovered obligation in canonical order, retaining the best plan for
each resulting mask. Adding an uncovered bit strictly increases the mask, so
all predecessors precede their result. A complete plan bounds the remaining
search by price. The full mask is last and contains the exact optimum.

When a single pending mask remains, all continuations share its winning prefix.
Keep that prefix once and compare only subsequent choices. The equal-coverage
argument also applies when merging a common prefix into tied continuations.

For example, consider 128 boardings with one ticket at each boarding covering
that boarding and up to three consecutive later ones. Every reachable mask is
a prefix. The optimum needs exactly 32 tickets, since no ticket covers more
than four boardings and starts 0, 4, …, 124 attain the bound.

The root and every attempted candidate consume one unit of fuel, including
attempts that merge into an existing mask or exceed a complete price. Keep at
most 1,024 pending masks with at most 128 actions each. If another pending mask
would exceed that bound, discard the frontier and run the ordinary exact search
on the full request using only the remaining fuel, including its root. Failure
or overflow returns no partial selection.

## Independent parts

With strictly positive prices, a minimum-cost plan never needs two actions
with identical coverage. Keep the minimum tuple of price, priority, product ID,
rule ID and action ID. Replacing one with a better alternative preserves
feasibility.

Split between consecutive obligations only when no action spans the boundary.
Count the full span from the first covered index to the last, including any gaps.
Transfers and passes can span calendar boundaries.

Each complete plan for a part covers the same obligations. The equal-coverage
argument proves that the sorted union of local optima is the global optimum.

Every part draws from one shared node budget, including its root. Failure of any
part or overflow of the combined amount fails the entire request.
