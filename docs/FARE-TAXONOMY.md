# Fare Taxonomy and Cap Window Semantics

**Status:** Normative. Every ID in this document (`P-*`, `W-*`, `C-*`, `J-*`, `G-*`) is a coverage
requirement. The policy schema must be able to express it, the compiler must certify it, the solver
must solve it exactly, and the conformance suite must contain at least one golden-vector family for
it (`CF-<id>`). A taxonomy item is "done" only when all four hold.

This document exists so that "solve every type of public transit fare system" is a checkable claim,
not a slogan. When a real-world system is found that cannot be expressed, the fix is a new taxonomy
ID here first, then schema, then compiler, then solver, then conformance — in that order.

---

## 1. Pricing dimensions (P-*)

How the base price of an obligation is determined. Dimensions compose: a real tariff is typically a
product of several (e.g., zone × time-of-day × rider category).

| ID | Dimension | Definition | Real-world examples | Required policy primitives |
|----|-----------|------------|---------------------|---------------------------|
| P-01 | Flat fare | Fixed price per boarding or per journey regardless of geography | NYC subway, most single-operator buses | flat product, per-boarding vs per-journey scope |
| P-02 | Zone-based | Price from the set of zones touched, zone count, or zone span; includes concentric rings and honeycomb layouts | HSL Helsinki (AB/BC/ABC…), Berlin ABC, London zones 1–9 | zone registry, `zones_touched`/`zone_count`/`zone_span` matchers, highest-zone selection |
| P-03 | Origin–destination matrix | Explicit price per (origin, destination) station/stop pair | UK rail, Japanese rail, BART OD tables | OD matrix table (compressed), station groups |
| P-04 | Distance-based | Price from measured distance: continuous per-km, distance bands, network distance vs. straight-line; requires tap-in/tap-out | Singapore MRT/bus, Sydney Opal, Dutch OV (per km) | distance bands, per-unit rate with rounding rule, distance source declaration (event-supplied, network table, straight-line) |
| P-05 | Stop/station-count | Price from the number of stops or stations traveled | Some Japanese and Korean bus systems, historical trams | stop-count bands, stop sequence tables |
| P-06 | Mode-based | Price differs by mode or mode combination; supplements for premium modes | Ferry supplements (HSL Suomenlinna is flat but others differ), express bus premiums | mode matchers, mode supplements as additive products |
| P-07 | Route/service-class | Specific routes, express variants, night services, first class carry different prices or supplements | Express surcharges, night-bus premiums, 1st-class supplements | route matchers, service-class attribute, supplement products |
| P-08 | Time-of-day / calendar | Peak/off-peak/shoulder pricing, day-of-week, public-holiday calendars, seasonal tariffs | Sydney Opal off-peak, London peak fares, WMATA peak | time bands in policy tz, holiday calendar objects, band selection at obligation time (tap-in time governs unless declared otherwise) |
| P-09 | Direction-based | Price depends on direction of travel (often combined with peak) | Peak-direction commuter rail | direction attribute on legs, directional matchers |
| P-10 | Dynamic / surge / demand-responsive | Price varies with operator-published demand signals. **Determinism rule:** dynamic prices are *data*, never solver logic. They enter as signed, content-addressed **price epochs** referenced by the policy, or as authoritative quoted prices attached to the triggering event. Given the same events + epochs, output is identical forever | Metro systems piloting demand pricing; micromobility surge | price schedule indirection, price-epoch digest pinning, event-attached quotes |
| P-11 | Market / yield-managed | Advance-purchase tiers, quota-based buckets (rail-style). Quota state is operator-side; the solver sees the resulting priced offer as an event-attached quote | UK advance tickets, long-distance rail | quoted-price events, offer validity windows |
| P-12 | Rider-category pricing | Adult/child/youth/senior/student/disabled/veteran/low-income categories; category-specific prices and eligibility; stacking rules when multiple categories apply | Universal | rider category registry, per-category price overrides, stacking precedence (best-of, additive, forbidden) |
| P-13 | Group and multi-rider | Group products, family day tickets, companion-travels-free, per-slot pricing in one account | BVG group day ticket, family caps | rider slots, quantity pricing, group product min/max sizes |
| P-14 | Media-based | Price differs by fare medium: cash vs. smartcard vs. open-loop vs. app | Many US agencies (cash premium), London (Oyster vs paper) | fare-media matchers on products and prices |
| P-15 | Promotions / vouchers / credits | Time-boxed discounts, promo entitlements, granted credits; must be explicit imported events, never inferred | Free-transfer promos, new-rider credit | imported-entitlement events, credit ledger entries, promo validity |
| P-16 | Penalties / inspection / maximum fares | Penalty fares, incomplete-journey maximum charges, unresolved tap-in default fares | TfL max fare on missing tap-out, inspection penalties | incomplete-journey rules, penalty products, max-fare defaults per mode/OD |
| P-17 | Passes and period products | Day/multi-day/week/month/annual passes; validity anchored per W-* taxonomy; renewal and anniversary semantics | Monthly passes everywhere, D-Ticket (calendar month) | pass products with window-typed validity (reuses W-*), auto-renew as explicit events |
| P-18 | Bundles / carnets / stored value | N-ride bundles, punch cards, stored-value discounts (pay-per-use at a discounted rate) | Paris carnet, decremented ride bundles | bounded product balances, per-use decrement, stored-value price tables |
| P-19 | Frequency / loyalty | Post-hoc discounts by usage: nth ride free, spend tiers, monthly rebates. Expressed as caps/tiers (C-*) with discount actions | "Every 10th ride free" schemes | count accumulators, tiered discount actions |
| P-20 | Multi-operator / alliance fares | Combined fares across operators, through-fares cheaper than the sum, alliance transfer pricing; passenger optimization first, revenue clearing after | German Verkehrsverbund, Swiss alliances | operator/network scoping, through-fare products, clearing rules (post-solve) |
| P-21 | Negotiated / institutional | Employer, school, social-services schemes: category + funding source; price to passenger may be zero with third-party settlement | Employer transit benefits | funded rider categories, settlement-party attribute on ledger allocations |

**Composition rule:** every product price is resolved through an ordered pipeline:
`base (P-01..P-05) → service modifiers (P-06..P-09) → dynamic epoch (P-10/P-11) → rider/media/group
modifiers (P-12..P-14) → promos (P-15)`. The compiler certifies that the pipeline is total (every
reachable obligation has a resolvable price or an explicit rejection) and unambiguous
(deterministic selection when several rules match, via declared precedence then canonical ID).

---

## 2. Cap window taxonomy (W-*)

Windows define *when* accumulation periods start and end. They apply to caps, pass validity,
transfer allowances, and accumulators alike. All windows are computed in the policy timezone with
the pinned tzdb version; all boundaries are half-open `[start, end)`.

| ID | Window type | Semantics | Examples |
|----|-------------|-----------|----------|
| W-01 | Service day | Operator day starting at a local time offset (e.g., 04:30). DST days are 23h/25h long — never normalized | Daily caps nearly everywhere |
| W-02 | Calendar week | ISO or policy-declared week start day, in policy tz | Oyster Monday–Sunday weekly cap |
| W-03 | Calendar month | 1st 00:00 local → 1st of next month. Month lengths differ; never approximated as 30 days | D-Ticket, monthly caps |
| W-04 | Calendar quarter / year | As W-03 with longer periods | Annual passes, yearly spend tiers |
| W-05 | Rolling window (sliding) | At evaluation time `t`, the constraint applies to eligible amounts in `(t − D, t]`, continuously sliding. The cap must hold for **every** `t`, not just event times | "€X per any 24 hours", rolling 30-day caps |
| W-06 | Anchored at first use (strict window from first purchase/validation) | Window opens at the first eligible event and lasts fixed duration `D`. On expiry, policy declares one of: `restart_on_next_use` (next eligible event opens a fresh window), `tile_from_anchor` (windows tile back-to-back from the original anchor), `dormant` (accumulator resets, no window until next first-use) | Amsterdam GVB day ticket from first check-in; "7 days from first ride" caps |
| W-07 | Anchored at a set date | Fixed epoch declared in policy (date + local time), recurring with declared period (e.g., monthly on the 15th). Month-end clamping is explicit: anchor day 31 in a 30-day month clamps per declared rule (`clamp_to_last_day` or `overflow_to_next`) | Fiscal-period caps, benefit periods starting the 15th |
| W-08 | Account billing cycle | Boundaries supplied per account as explicit cycle events or account context (each account has its own cycle date); solver treats them as data | Postpaid transit accounts, subscription anniversaries |
| W-09 | N-of-M sliding count | Constraint over any M consecutive service days/weeks: "after N charged journeys in any M-day span, further journeys are free/discounted" | "8 journeys in any 7 days" schemes |
| W-10 | Nested / hierarchical windows | A window bounded by another (daily cap inside weekly cap inside monthly cap). Interaction is explicit via C-04 accumulation rules | Oyster daily + weekly; day/week/month ladders |
| W-11 | Rolling calendar period | `(t − 1 calendar month, t]` — differs from W-05 fixed-duration because month lengths vary; boundary computed by calendar arithmetic with clamping | "One calendar month back" fair-use caps |
| W-12 | Grace and lateness windows | Every window type carries a finalization lateness window (late taps replay) and optional grace extension (journey begun before boundary completes under the old window) | Journey straddling day boundary; late gate uploads |

**Mandatory edge-case semantics (each is a conformance family):**

- DST spring-forward and fall-back days for every window type (23h and 25h service days; windows
  anchored inside the skipped/repeated hour).
- Month-length clamping for W-03/W-07/W-11 (anchor day 29/30/31; leap years).
- Journeys straddling window boundaries: the governing time is declared per rule
  (`obligation_start`, `obligation_end`, or `split`), never implicit.
- Timestamps must carry UTC offsets; window math happens in policy tz via the pinned tzdb.
- Rolling windows (W-05, W-09, W-11) make solver state depend on event history inside the window.
  The complexity certificate must bound window occupancy (max eligible events per window derived
  from declared minimum event spacing or explicit policy bounds). Policies where occupancy cannot
  be bounded for real-time budgets compile only to the Extended Reconciliation Profile.

---

## 3. Cap behavior dimensions (C-*)

What accumulates, per whom, and what happens at the threshold. Every cap = (window: W-*, behavior:
C-* choices, eligibility scope).

| ID | Dimension | Options (all explicit in schema, no defaults for money-relevant choices) |
|----|-----------|--------------------------------------------------------------------------|
| C-01 | Accumulation metric | `spend` (minor units), `journey_count`, `boarding_count`, `distance`, `duration` — or several caps combined |
| C-02 | Accrual basis | Which charges count: eligible-product spend at `paid` value or `notional` (pre-discount) value; penalties included/excluded; supplements included/excluded |
| C-03 | Cap scope | `fare_account`, `rider_slot`, `credential`; group caps (family cap across slots) with per-slot sub-caps |
| C-04 | Nested accumulation | When an inner cap clips a charge, the outer cap accrues the `paid` or `notional` amount — declared per cap pair (Oyster weekly accrues capped daily totals) |
| C-05 | On-reach action | `clip` (charge only up to cap), `grant_product` (day-pass-equivalent entitlement for the rest of the window), `discount_percent` thereafter, `tier` (progressive: first N at full, next M at x%, rest free), `block` (regulatory spend limit: further obligations rejected — non-transit verticals) |
| C-06 | Cap level selection | Cap threshold may depend on usage within the window (e.g., zone-dependent daily cap: highest zone span traveled selects the cap level). Selection is re-evaluated on replay |
| C-07 | Eligibility scope | Products/modes/operators/zones/rider categories/media whose charges accrue and which obligations the reached-cap benefit covers (accrual scope and benefit scope may differ) |
| C-08 | Reversal interaction | Refunds/reversals decrement accumulators via deterministic replay; a cap "un-reaches" if the window is not final; finalized windows produce revision entries instead |
| C-09 | Precedence and stacking | Total order across caps sharing eligible charges; whether reaching one cap suspends accrual of another; compiler rejects undeclared or cyclic precedence |
| C-10 | Deductible (inverse cap) | Accumulator that must be *reached* before coverage starts (full price until threshold, then discounted/free). Needed for generalization (G-*) and some loyalty schemes |

---

## 4. Journey and transfer semantics (J-*)

| ID | Item | Content |
|----|------|---------|
| J-01 | Event vocabulary | tap_in, tap_out, validate (single-tap), onboard inspection, preselected-zone purchase, purchase, reversal, correction, imported entitlement, cycle-boundary (W-08), price-epoch reference |
| J-02 | Leg reconstruction | Deterministic state machine per policy: tap-in/tap-out pairing, single-tap systems, timeout-based leg closure, interlining |
| J-03 | Transfer windows | Time-limited free/discounted/reuse transfers; anchor at first validation vs. last boarding (declared); max transfer count; direction/route-change restrictions (no return-trip on single) |
| J-04 | Out-of-station interchange | Declared stop pairs where exit+entry within a time limit continues one journey |
| J-05 | Incomplete journeys | Missing tap-out → max fare or default OD per declared rule; later correction events re-solve and refund via ledger adjustment |
| J-06 | Journey vs. boarding pricing | Whether obligations are per boarding, per linked journey, or per direction — declared, since it changes obligation generation |
| J-07 | Stopover rules | Max dwell inside a journey before it splits into two |

---

## 5. Real-world coverage matrix (conformance scenario families)

Each system becomes a conformance family proving a composition of primitives. This list is the
acceptance test for "solves every type of public transit fare system":

| Family | System archetype | Exercises |
|--------|------------------|-----------|
| CF-SYS-HSL | Helsinki HSL | P-02 zones, timed singles (J-03), W-01 daily semantics, upgrades |
| CF-SYS-TFL | London Oyster/contactless | P-02+P-08 peak, W-01 daily cap + W-02 Mon–Sun weekly cap, C-04 nesting, C-06 zone-dependent cap levels, P-16 max fares, J-04 OSI, Hopper transfer (J-03) |
| CF-SYS-OPAL | Sydney Opal | P-04 distance, P-08 off-peak, W-01/W-02 caps, transfer discounts, C-01 journey-count reward (P-19) |
| CF-SYS-OMNY | New York OMNY | P-01 flat, W-06/W-02 weekly fare cap anchored variants, P-14 media |
| CF-SYS-SG | Singapore | P-04 continuous distance with rounding, multi-leg distance accumulation across transfers |
| CF-SYS-NL | Netherlands OVpay | P-04 per-km with check-in/out on every mode, J-05 incomplete journeys, multi-operator (P-20) clearing |
| CF-SYS-DE | Germany D-Ticket + Verbund | P-17 calendar-month pass (W-03), P-20 alliance zones, P-12 categories |
| CF-SYS-JP | Japanese rail IC | P-03 OD matrix at scale, stored value (P-18), operator interchange |
| CF-SYS-BART | BART-style | P-03 OD, P-08 surcharges, media differential |
| CF-SYS-GVB | Amsterdam-style | W-06 first-use anchored day/multi-day products |
| CF-SYS-SURGE | Demand-priced metro (synthetic) | P-10 price epochs, epoch rollover mid-journey, replay determinism |
| CF-SYS-COUNT | Stop-count system (synthetic) | P-05 stop bands |
| CF-SYS-GROUP | Group/family travel | P-13 slots, C-03 family cap with per-slot sub-caps |
| CF-SYS-BILL | Postpaid billing-cycle account | W-08 per-account cycles, W-07 set-date anchor with clamping |
| CF-SYS-NOFM | N-of-M scheme (synthetic) | W-09, C-05 tier action |

Plus per-primitive micro-families `CF-P01…CF-P21`, `CF-W01…CF-W12`, `CF-C01…CF-C10`,
`CF-J01…CF-J07`, and edge-case families `CF-EDGE-DST`, `CF-EDGE-MONTHCLAMP`, `CF-EDGE-STRADDLE`,
`CF-EDGE-REPLAY` (late/duplicate/reversal events), `CF-EDGE-TIEBREAK` (equal-cost plans).

---

## 6. Generalization hooks (G-*)

The kernel must stay domain-neutral so non-transit cap systems are verticals, not forks. See
`docs/GENERALIZATION.md`. Kernel-relevant IDs:

| ID | Requirement |
|----|-------------|
| G-01 | Core crates (`money`, `time`, `windows`, `caps`, `solver`, `explanation`) contain zero transit vocabulary; transit lives in `transit-*` crates. Enforced by dependency lint in CI |
| G-02 | Obligations are abstract "usage units with attributes"; zones/modes/stops are attribute schemas registered by the vertical |
| G-03 | C-05 includes `block` and C-10 deductibles for regulated-spend and insurance-style verticals |
| G-04 | A second vertical (road tolling / EV charging demo) must compile and solve using only kernel + a new attribute schema, as the M4 proof |
