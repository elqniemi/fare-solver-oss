# Window evaluation contract

Window evaluation is pure: the policy timezone, embedded tzdb version, transition resolution,
evaluation instant, account boundaries, and eligible events are explicit inputs. Calendar
boundaries use local civil time and are converted with the pinned tzdb. Every fixed or calendar
interval is half-open `[start, end)`. Rolling membership is `(lower, upper]` exactly.

All duration arithmetic is checked at nanosecond precision. Invalid intervals, zero durations,
missing anchors, unsorted account boundaries, out-of-horizon timezone queries, and occupancy
certificate violations are typed failures.

## Window families

- **W-01 service day:** the service date containing `t` begins at the declared local time and
  ends at the same local time on the next civil date. DST changes therefore produce 23-hour or
  25-hour intervals.
- **W-02 calendar week:** the declared local weekday at `00:00` begins a seven-civil-day window.
- **W-03 calendar month:** local day 1 at `00:00` through local day 1 of the next month.
- **W-04 calendar period:** calendar-aligned quarter or year boundaries at local `00:00`.
- **W-05 rolling fixed:** for positive duration `D`, membership at `t` is `(t-D, t]`.
- **W-06 first use:** a positive fixed duration is anchored by an eligible use. After expiry,
  `restart_on_next_use` opens on the next eligible use; `tile_from_anchor` selects the unique
  back-to-back tile derived from the original anchor; after expiry, `dormant` remains closed until
  an explicit activation supplies a new first-use anchor. The initial eligible use opens every
  mode.
- **W-07 set date:** an explicit local epoch recurs by a positive calendar-month period. Each
  recurrence is calculated from the epoch using the declared `clamp_to_last_day` or
  `overflow_to_next` rule; recurrences are not chained from an already-clamped date.
- **W-08 billing cycle:** the unique adjacent pair in an explicit, strictly increasing account
  boundary list contains `t`. No boundary is inferred.
- **W-09 N-of-M:** the evaluation service day and preceding `M-1` service days form the window.
  The result includes the exact eligible-event count and whether it reaches `N`.
- **W-10 nested:** the child interval must be wholly contained by its parent interval.
- **W-11 rolling calendar:** subtract a positive calendar amount from `t` in policy-local civil
  time using the declared clamp rule; membership is `(lower, t]`.
- **W-12 grace and lateness:** the declared straddle rule chooses obligation start, obligation
  end, or an exact split at the boundary. Grace only admits an obligation that starts before the
  boundary and ends no later than `end + grace`. The finalization deadline is
  `end + finalization_lateness`.

## Rolling occupancy certificate

Every rolling evaluator receives a positive `max_eligible_events` certificate. Evaluation counts
eligible events in the exact rolling interval and fails when the count exceeds the certificate.
This certificate is a compiler-supplied resource bound, not an instruction to truncate data.

## Hand-derived fixtures

The files in `crates/windows/tests/golden/` record exact boundaries derived from this contract.
`CF-EDGE-DST` demonstrates 23-hour and 25-hour service days. `CF-EDGE-MONTHCLAMP` demonstrates
month-end clamp, overflow, and leap-year outcomes. Expected values are authored independently of
the evaluator.
