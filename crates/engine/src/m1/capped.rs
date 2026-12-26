//! C-05 and J-03. Each service day can issue one grant, and each paid single
//! can extend across the cutoff. See `spec/policy-ir.md` for the state equivalence.

use std::collections::BTreeMap;

use super::{
    matches_event, price, rule_id, service_date, Cap, Choice, EngineError, Event, IrPolicy,
    Matcher, Product, Ride, Transfer, FUEL,
};

// A purchase priced once for the entire period must not hide a cheaper
// zone choice. Broader rows cannot set the price of an eligible subset.
pub(super) fn one_price(policy: &IrPolicy, product: &Product) -> bool {
    let Some(schedule) = policy
        .price_schedules
        .iter()
        .find(|p| p.id == product.price_schedule_id)
    else {
        return false;
    };
    if schedule.base.kind == "flat" {
        return true;
    }
    let allowed = &product.eligibility.zone_ids;
    let rows = &schedule.base.zone_prices;
    let Some(full) = rows
        .iter()
        .filter(|row| allowed.iter().all(|id| row.zone_ids.contains(id)))
        .min_by_key(|row| row.zone_ids.len())
    else {
        return false;
    };
    rows.iter().all(|row| {
        row.price.amount_minor == full.price.amount_minor
            || (!allowed.is_empty()
                && (row.zone_ids.len() > full.zone_ids.len()
                    || row.zone_ids.iter().all(|id| !allowed.contains(id))))
    })
}

pub(super) struct Offer<'a> {
    cap: &'a Cap,
    single: &'a Product,
    grant: &'a Product,
    transfer: Option<&'a Transfer>,
    rule: String,
}

#[derive(Clone, Copy, Default, Eq, Ord, PartialEq, PartialOrd)]
struct State {
    // None distinguishes a new day from a zero threshold reached by a purchase.
    paid: Option<i64>,
    ticket: Option<(usize, u32)>,
}

#[derive(Clone, Default, Eq, Ord, PartialEq, PartialOrd)]
struct Path {
    total: i128,
    purchases: usize,
    steps: Vec<(usize, Choice)>,
}

impl Path {
    fn extend(mut self, next: &mut BTreeMap<State, Self>, state: State, choice: Choice) {
        if let Choice::Buy { amount, .. } = choice {
            // The state budget bounds this sum by FUEL * i64::MAX, within i128.
            self.total += i128::from(amount);
            self.purchases += 1;
        }
        self.steps.push((self.steps.len(), choice));
        match next.entry(state) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(self);
            }
            std::collections::btree_map::Entry::Occupied(mut slot) => {
                if self < *slot.get() {
                    slot.insert(self);
                }
            }
        }
    }
}

impl<'a> Offer<'a> {
    pub fn new(policy: &'a IrPolicy) -> Result<Self, EngineError> {
        let unsupported = || {
            EngineError::new(
                "OUT_OF_PROFILE",
                "expected one spend cap with full day coverage",
            )
        };
        let [cap] = policy.caps.as_slice() else {
            return Err(unsupported());
        };
        let [a, b] = policy.products.as_slice() else {
            return Err(unsupported());
        };
        let (single, grant) = if a.id == cap.on_reach.product_id {
            (b, a)
        } else {
            (a, b)
        };
        let includes = |allowed: &[String], required: &[String]| {
            allowed.is_empty()
                || (!required.is_empty() && required.iter().all(|id| allowed.contains(id)))
        };
        let covers = |scope: &Matcher| {
            (scope.product_ids.is_empty() || scope.product_ids.contains(&single.id))
                && includes(&scope.mode_ids, &single.eligibility.mode_ids)
                && includes(&scope.zone_ids, &single.eligibility.zone_ids)
        };
        if single.kind != "single"
            || grant.kind != "pass"
            || grant.id != cap.on_reach.product_id
            || grant.validity_window_id.as_ref() != Some(&cap.window_id)
            || cap.threshold.value < 0
            || !covers(&cap.eligibility.accrual_scope)
            || !covers(&cap.eligibility.benefit_scope)
            || !covers(&grant.eligibility)
        {
            return Err(unsupported());
        }
        let transfer = match policy.transfers.as_slice() {
            [] => None,
            [t] if t.unrestricted_free() && one_price(policy, single) => Some(t),
            _ => return Err(unsupported()),
        };
        let cert = &policy.resource_certificate;
        if cert.max_candidates_per_obligation < 2
            || transfer.is_some_and(|t| t.maximum_transfers >= cert.max_transfer_state_entries)
        {
            return Err(EngineError::new(
                "POLICY_INVALID",
                "invalid cap resource certificate",
            ));
        }
        Ok(Self {
            cap,
            single,
            grant,
            transfer,
            rule: rule_id(policy, &single.id),
        })
    }

    pub fn choose(
        &self,
        policy: &IrPolicy,
        events: &[&Event<'_>],
    ) -> Result<Vec<(usize, Choice)>, EngineError> {
        let schedule = policy
            .price_schedules
            .iter()
            .find(|s| s.id == self.single.price_schedule_id);
        let mut paths = BTreeMap::from([(State::default(), Path::default())]);
        let mut previous = None;
        let mut fuel = FUEL;
        let limit = self.cap.threshold.value;
        for (index, event) in events.iter().enumerate() {
            let day = service_date(policy, &self.cap.window_id, event.instant)?;
            let single = matches_event(&self.single.eligibility, event)
                .then(|| price(policy, schedule, events, &[index]))
                .transpose()?;
            let benefit = matches_event(&self.cap.eligibility.benefit_scope, event)
                && matches_event(&self.grant.eligibility, event);
            let mut next = BTreeMap::new();
            for (mut state, path) in paths {
                fuel = fuel.checked_sub(1).ok_or_else(|| {
                    EngineError::new("FUEL_EXHAUSTED", "cap state budget exhausted")
                })?;
                if previous != Some(day) {
                    state.paid = None;
                }
                let granted = state.paid == Some(limit);
                let mut free = (granted && benefit).then_some(Choice::Grant);
                if let (Some((anchor, left)), Some(rule)) = (state.ticket, self.transfer) {
                    if !rule.contains(events[anchor], event)? {
                        state.ticket = None;
                    } else if single.is_some() {
                        free = Some(Choice::Transfer);
                        state.ticket = (left > 1).then_some((anchor, left - 1));
                    }
                }
                let Some(fare) = single.filter(|_| !granted) else {
                    if let Some(choice) = free {
                        path.extend(&mut next, state, choice);
                    }
                    continue;
                };
                if let Some(choice) = free {
                    path.clone().extend(&mut next, state, choice);
                }
                let paid = state.paid.unwrap_or(0);
                if fare < 0 {
                    return Err(EngineError::new("POLICY_INVALID", "negative single fare"));
                }
                // Initially zero, spend stays in 0..=limit by construction.
                let amount = fare.min(limit - paid);
                let ticket = self
                    .transfer
                    .filter(|t| t.maximum_transfers > 0)
                    .map(|t| (index, t.maximum_transfers));
                path.extend(
                    &mut next,
                    State {
                        paid: Some(paid + amount),
                        ticket,
                    },
                    Choice::Buy {
                        amount,
                        clipped: amount < fare,
                    },
                );
            }
            paths = next;
            if paths.is_empty() {
                break;
            }
            previous = Some(day);
        }
        paths
            .into_values()
            .min()
            .map(|path| path.steps)
            .ok_or_else(|| EngineError::new("INFEASIBLE", "no eligible single or grant"))
    }

    pub fn rides<'b>(&'b self, choices: &'b [(usize, Choice)]) -> impl Iterator<Item = Ride<'b>> {
        choices.iter().map(|(index, choice)| Ride {
            product_id: if *choice == Choice::Grant {
                &self.grant.id
            } else {
                &self.single.id
            },
            rule_id: &self.rule,
            covers: std::slice::from_ref(index),
            choice: *choice,
        })
    }
}
