# Independent M1 boarding choices

The M1 engine can reduce an uncapped history of strictly positive prices before
invoking the [exact solver](solver.md). It checks the original per-obligation
candidate bound first. A committed prefix, zero price or cap requires the ordinary
whole-history search.

For identical coverage, keep the minimum tuple of price, priority, product ID, rule ID
and action ID. A minimum-cost plan never needs two positive charges for the same
coverage. Replacing one with a better alternative preserves feasibility.

Split between consecutive obligations only when no action spans the boundary.
Count the full span from the first covered index to the last, including any gaps.
Transfers and passes can span calendar boundaries.

Total price and charge count add across independent parts. Ties in both imply
equal-length sequences because every selected action has positive cost. Merging
the same sorted sequence into two equal-length sorted sequences preserves their
lexicographic order. This applies in turn to priorities, product IDs, rule IDs and
action IDs. The sorted union of the local optima is therefore the global optimum.

Every part draws from one shared node budget, including its root. Failure of any
part or overflow of the combined amount fails the entire request.
