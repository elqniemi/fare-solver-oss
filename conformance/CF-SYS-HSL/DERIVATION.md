# CF-SYS-HSL hand derivations

These outcomes are calculated directly from the v1 taxonomy and schema contracts. The
fixture-backed transport evaluator is not used to derive any amount or selected plan.

## `ab-day-with-abc-single`

Taxonomy: J-03, P-02, P-17, W-01. Canonical event order is the order in `events.json`.

1. Arithmetic: journeys 1–3 select the AB zone row (320 each) and journey 4 the ABC row (440);
   the AB day ticket is 800 and the ABC day ticket 1250. Covers: 800 + 440 = 1240,
   320 + 320 + 320 + 440 = 1400, 1250, and 800 + 1250 = 2050. The minimum is 1240.
2. Product/entitlement: AB_DAY covers the three A/B journeys of service day 2026-06-10 and grants
   an entitlement from 07:00+03:00 to the 04:30+03:00 boundary; zone C is outside that
   entitlement, so journey 4 is priced as ABC_SINGLE.
3. Ledger and settlement: debits 800 and 440 plus the AB_DAY grant; collect 1240.
4. Period totals: the policy declares no accumulator, so no period total is reported; the
   service-day window governs day-ticket validity only.
5. Objective/adversarial check: the ABC day ticket loses by exactly 10 units (1250 against 1240).
   Journeys are 150, 150 and 180 minutes apart, so every 90-minute transfer window has expired and
   no boarding chains into another.

## `ab-single`

Taxonomy: C-05, J-03, P-02, W-01. Canonical event order is the order in `events.json`.

1. Arithmetic: AB zone row = 320; no transfer or cap benefit applies.
2. Product/entitlement: AB_SINGLE covers zones A and B.
3. Ledger and settlement: One 320-unit debit and cap_progress=320; collect 320.
4. Period totals: HSL service-day cap total is 320.
5. Objective/adversarial check: Only the AB product matches.

## `ab-transfer`

Taxonomy: C-05, J-03, P-02, W-01. Canonical event order is the order in `events.json`.

1. Arithmetic: 60 minutes is inside 90; 320 + 0 = 320.
2. Product/entitlement: AB_SINGLE and its transfer cover both boardings.
3. Ledger and settlement: One 320-unit debit and cap_progress=320; collect 320.
4. Period totals: HSL service-day cap total is 320.
5. Objective/adversarial check: Free reuse dominates a second 320 purchase.

## `adversarial-abc-day-upgrade`

Taxonomy: J-03, P-02, P-17, W-01. Canonical event order is the order in `events.json`.

1. Arithmetic: three A/B journeys select the AB zone row (320 each) and three A/B/C journeys the
   ABC row (440 each). Covers: ABC day ticket 1250; AB day ticket plus three ABC singles
   800 + 1320 = 2120; all singles 960 + 1320 = 2280. The minimum is 1250.
2. Product/entitlement: ABC_DAY covers all six journeys of service day 2026-06-10 and grants an
   entitlement from 07:00+03:00 to the 04:30+03:00 boundary.
3. Ledger and settlement: one 1250 debit plus the ABC_DAY grant; collect 1250.
4. Period totals: the policy declares no accumulator, so no period total is reported.
5. Objective/adversarial check: the plan that wins `ab-day-with-abc-single` costs 870 more here.
   Each further ABC journey adds 440 to the AB day-ticket plan and nothing to the ABC day ticket,
   so the crossover sits between the first and second ABC journey. Journeys are at least 150
   minutes apart, so no 90-minute transfer window survives to the next boarding.

## `adversarial-cap-grant`

Taxonomy: C-05, J-03, P-02, W-01. Canonical event order is the order in `events.json`.

1. Arithmetic: 320 + 320 = 640; min(320,800-640)=160; fourth charge 0; total 800.
2. Product/entitlement: The clipped third AB_SINGLE grants DAY_COVERAGE for the fourth journey.
3. Ledger and settlement: Debits 320,320,160 plus cap_reached and grant; collect 800.
4. Period totals: HSL service-day cap total stays 800.
5. Objective/adversarial check: Transfer windows have expired between journeys, so only the cap changes price.

## `offline-two-days`

C-05, J-03, P-02 and W-01 use the same policy and frozen IR as `adversarial-cap-grant`.

1. The repeated event 1 counts once. Ordering by occurrence restores 1–3 on June 10,
   the overnight boarding at 04:00 on June 11, then events 4–6 on June 11.
2. On the first day, 08:00, 10:00 and 12:00 are separated by 120 minutes, beyond the
   90-minute transfer window. The AB row costs 320. The remaining cap after two singles
   is 800 − 320 − 320 = 160. Clip only the third debit each day.
3. At noon each cap reaches 800 and grants DAY_COVERAGE until the next Helsinki 04:30.
   At 04:00 the grant covers the ride without buying a single. No 90-minute window
   opens, so at 04:45 the passenger needs a new AB_SINGLE. The following boardings at
   10:00 and 12:00 are far enough apart for two more purchases. The second cap, grant
   and entitlement carry ordinal 2 and cite event 6.
4. The two independent service-day totals are 800 and 800. The provisional settlement
   is 1600 EUR minor units over seven accepted facts and ten ledger entries.

## `overlapping-zone-transfers`

The P-02, J-03, W-01 and P-17 policy is shared with `ab-day-with-abc-single`.
The AB boarding at 07:00 precedes two ABC boardings at 08:20 and 09:40. Each adjacent
gap is 80 minutes. A single ticket cannot cover a 160-minute span.

1. An ABC ticket at 07:00 can reach 08:20 but expires at 08:30. Another ABC ticket
   costs 440, so using the earliest transfer opportunity would cost 440 + 440 = 880.
2. Buying AB first costs 320. Starting an ABC ticket at 08:20 costs 440 and covers
   the 09:40 boarding through the 09:50 exclusive boundary. The total is 760.
3. At least one ABC fare is required, and the cheapest additional single costs 320.
   The AB day ticket alone costs 800 and has no zone C, and the ABC day ticket costs
   1250. Two debits for 320 and 440 attain the lower bound. No grant or cap applies.

## `cap-before-transfer`

C-05, J-03, P-02 and W-01 use the policy of `adversarial-cap-grant`.

1. The 14:00 and 03:00 validations are thirteen hours apart. Each needs its own
   AB_SINGLE. Both are in the Helsinki service day beginning June 10, with 640
   paid toward the 800 cap.
2. At 04:20, the 03:00 single still permits a free transfer. Taking it would
   leave the 04:40 boarding uncovered. The 03:00 ticket expires at 04:30,
   when the service day also ends. A new ticket after 04:30 costs 320, so
   that plan costs 640 + 320 = 960.
3. Buy a single at 04:20. The cap clips it to 800 − 640 = 160. It grants day
   coverage until 04:30 and its own transfer until 05:50. At 04:40 the
   passenger transfers on this single. The next day has no debit.
4. Either 04:20 or 04:40 needs a purchase, and 160 is the lowest available
   additional price. Three debits, one cap entry and one grant establish the
   optimum of 800 EUR minor units.

## `overlapping-pass-single`

J-03, P-02, P-17 and W-01 use the policy of `ab-day-with-abc-single`.

1. The 08:00 AB and 08:15 ABC rides are within the 90-minute window. The
   later AB rides at 10:00, noon and 14:00 are each beyond the previous
   single's validity. The three later rides alone cost 960 in singles.
2. The ABC day ticket costs 1250. A 440 ABC_SINGLE and three later AB
   singles cost 1400. AB_DAY plus ABC_SINGLE costs 800 + 440 = 1240
   and is optimal. A day pass for AB alone cannot cover C.
3. Both products can cover the first ride. The canonical action IDs put
   `AB_DAY` after `ABC_SINGLE` at that start. Assign AB_DAY to the 08:00
   boarding and ABC_SINGLE to the 08:15 boarding. Debit 800 and issue
   the day pass at 08:00. Debit 440 at 08:15. The last three boardings
   use the pass, which expires at 04:30 the next morning.
