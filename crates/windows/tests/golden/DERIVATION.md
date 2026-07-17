# Window fixture derivations

All instants use tzdb `2026a`. Helsinki is UTC+02 before the 2026-03-29 transition, UTC+03
after it, and returns to UTC+02 on 2026-10-25.

- W-01 and CF-EDGE-DST: consecutive local midnights span 23 hours on 29 March and 25 hours on
  25 October. Subtracting the applicable offsets gives the recorded UTC boundaries.
- W-02: Monday 13 July through Monday 20 July is UTC+03, so local midnight is 21:00Z.
- W-03: July local midnights are UTC+03, giving 30 June 21:00Z through 31 July 21:00Z.
- W-04: both New Year boundaries are UTC+02, giving 22:00Z on the preceding UTC date.
- W-05: 24 hours is exactly 86,400 seconds; subtracting it from noon on 17 July gives noon on
  16 July. The lower endpoint is excluded.
- W-06: 60-hour displacement from the original anchor lies in tile number 2. Restart and
  explicit dormant activation use the event at 12:00 as a fresh anchor.
- W-07 and CF-EDGE-MONTHCLAMP: February 2026 has 28 days and February 2028 has 29. Day 31 clamps
  to the final day; overflow carries two excess days in 2026 and one in 2028 into March.
- W-08: the supplied adjacent account boundaries are 1 July and 1 August.
- W-09: seven UTC service days ending after 17 July begin on 11 July. Eight eligible instants
  satisfy threshold 8.
- W-10: both child endpoints lie within the parent endpoints.
- W-11: subtracting one calendar month from 31 March clamps to 28 February 2026.
- W-12: the obligation starts before midnight and ends 30 minutes after it, inside one hour of
  grace. One day of lateness after the base end is 3 July 00:00Z. Under obligation-end governance,
  the base start is included and the base end is excluded.

For CF-EDGE-DST, Helsinki skips local 03:00 through 03:59 on 29 March 2026. The declared
`shift_forward` rule maps local 03:30 to local 04:30, which is 01:30Z. W-07 recurrence, W-09
service-day start, and W-11 calendar subtraction therefore share that exact shifted boundary.
On 25 October, local 03:30 occurs first at 00:30Z with UTC+03 and again at 01:30Z with UTC+02;
W-11 records both explicit ambiguity choices.
