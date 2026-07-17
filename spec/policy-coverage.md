# Policy schema taxonomy coverage

This table is normative for the authored policy schema. JSON pointers are resolved against
`policy.schema.json` by `scripts/check-policy-coverage.py`. J-01 is owned by the canonical event
schema; G-01…G-04 are implementation architecture constraints rather than authored policy fields.

The schema performs structural validation. The policy compiler additionally rejects unresolved
IDs, duplicate IDs, currency mismatches, unsorted or overlapping bands, duplicate OD pairs,
non-total pricing pipelines, inconsistent group bounds, and duplicate or cyclic precedence.
Those graph and cross-field checks cannot be expressed completely in JSON Schema without copying
the compiler into the contract.

Compatibility: this is the initial `1.0` policy schema, so there is no earlier policy-schema
baseline. Changes within schema version `1.0` must remain additive; breaking changes require a new
schema version.

| ID | JSON pointer | Contract surface |
|----|--------------|------------------|
| P-01 | `/$defs/basePrice/properties/price` | Flat price in integer minor units |
| P-02 | `/$defs/basePrice/properties/zone_prices` | Zone-set, count, span, and highest-zone prices |
| P-03 | `/$defs/basePrice/properties/od_entries` | Origin–destination matrix and station groups |
| P-04 | `/$defs/basePrice/properties/distance_pricing` | Distance bands or integer per-unit rates with a declared source |
| P-05 | `/$defs/basePrice/properties/stop_count_bands` | Stop-count bands tied to a declared stop sequence |
| P-06 | `/$defs/serviceModifier/properties/mode_ids` | Mode-specific price modifiers |
| P-07 | `/$defs/serviceModifier/properties/route_ids` | Route and service-class modifiers |
| P-08 | `/$defs/serviceModifier/properties/time_bands` | Local time bands, holidays, and straddle rules |
| P-09 | `/$defs/serviceModifier/properties/directions` | Direction-specific modifiers |
| P-10 | `/$defs/priceSchedule/properties/dynamic_source` | Content-addressed price-epoch indirection |
| P-11 | `/$defs/dynamicSource/properties/quote_validity_seconds` | Event-quote acceptance and validity |
| P-12 | `/$defs/priceSchedule/properties/category_pricing` | Rider categories, overrides, and stacking |
| P-13 | `/$defs/product/properties/group_terms` | Multi-rider group sizing and pricing |
| P-14 | `/$defs/priceSchedule/properties/media_pricing` | Fare-media price overrides |
| P-15 | `/$defs/promotion/properties/imported_entitlement_id` | Explicit imported promotional entitlements |
| P-16 | `/$defs/product/properties/penalty_terms` | Inspection, maximum-fare, and incomplete-journey products |
| P-17 | `/$defs/product/properties/validity_window_id` | Pass validity reusing W-* windows |
| P-18 | `/$defs/product/properties/balance_terms` | Ride bundles, carnets, and stored value |
| P-19 | `/$defs/onReach/properties/tiers` | Frequency and loyalty tiers through cap actions |
| P-20 | `/$defs/clearingRule` | Through fares and post-solve operator clearing |
| P-21 | `/$defs/product/properties/settlement_party_id` | Institutional funding and settlement allocation |
| W-01 | `/$defs/window/properties/start_local_time` | Service-day boundary in policy local time |
| W-02 | `/$defs/window/properties/week_start` | Declared calendar-week start |
| W-03 | `/$defs/window/properties/type` | Calendar-month window discriminator |
| W-04 | `/$defs/window/properties/period` | Calendar quarter and year |
| W-05 | `/$defs/window/properties/duration_seconds` | Fixed-duration rolling window with occupancy bound |
| W-06 | `/$defs/window/properties/expiry_mode` | First-use anchor and explicit expiry mode |
| W-07 | `/$defs/window/properties/anchor_month_day` | Recurring set-date anchor with clamping |
| W-08 | `/$defs/window/properties/boundary_source` | Account billing-cycle boundary source |
| W-09 | `/$defs/window/properties/count_unit` | N-of-M sliding count and occupancy bound |
| W-10 | `/$defs/window/properties/parent_window_id` | Nested and hierarchical windows |
| W-11 | `/$defs/window/properties/calendar_unit` | Rolling calendar periods with clamping |
| W-12 | `/$defs/window/properties/finalization_lateness_seconds` | Grace, lateness, and straddle behavior |
| C-01 | `/$defs/cap/properties/metric` | Spend, count, distance, and duration metrics |
| C-02 | `/$defs/cap/properties/accrual_basis` | Paid/notional basis and charge inclusions |
| C-03 | `/$defs/cap/properties/scope` | Account, slot, credential, and group scope |
| C-04 | `/$defs/cap/properties/nested_accumulation` | Paid/notional inner-to-outer accumulation |
| C-05 | `/$defs/cap/properties/on_reach` | Clip, grant, discount, tier, and block actions |
| C-06 | `/$defs/cap/properties/threshold` | Usage-selected threshold levels |
| C-07 | `/$defs/cap/properties/eligibility` | Separate accrual and benefit scopes |
| C-08 | `/$defs/cap/properties/reversal_mode` | Replay and finalized-period revision behavior |
| C-09 | `/$defs/cap/properties/precedence` | Explicit total order and stacking interaction |
| C-10 | `/$defs/cap/properties/kind` | Deductible inverse-cap discriminator |
| J-02 | `/$defs/journeyRules/properties/leg_reconstruction` | Pairing, single-tap, timeout, and interlining |
| J-03 | `/$defs/journeyRules/properties/transfers` | Transfer anchors, counts, discounts, and restrictions |
| J-04 | `/$defs/journeyRules/properties/out_of_station_interchanges` | Timed declared stop-pair interchange |
| J-05 | `/$defs/journeyRules/properties/incomplete_journey` | Maximum fare, default OD, correction replay |
| J-06 | `/$defs/journeyRules/properties/pricing_basis` | Boarding, linked-journey, or direction obligations |
| J-07 | `/$defs/journeyRules/properties/stopover` | Dwell threshold and journey splitting |
