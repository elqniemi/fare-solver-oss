//! Candidate windows for free, first-validation transfers (J-03).

use std::collections::BTreeSet;

use super::{EngineError, Event, IrPolicy, PriceSchedule, Transfer};
use timebase::Interval;

pub(super) struct Transfers<'a> {
    rule: Option<&'a Transfer>,
    pub on_purchase: Option<&'a Transfer>,
    overlap: bool,
    pub bound: usize,
}

impl Transfer {
    pub(super) fn contains(
        &self,
        first: &Event<'_>,
        later: &Event<'_>,
    ) -> Result<bool, EngineError> {
        let gap = Interval {
            start: first.instant,
            end: later.instant,
        };
        let elapsed = gap
            .duration_nanoseconds()
            .map_err(|error| EngineError::new("ARITHMETIC_OVERFLOW", error.to_string()))?;
        Ok((0..i128::from(self.duration_seconds) * 1_000_000_000).contains(&elapsed))
    }
}

impl<'a> Transfers<'a> {
    pub fn new(policy: &'a IrPolicy, events: &[&Event<'_>]) -> Result<Self, EngineError> {
        let invalid =
            || EngineError::new("POLICY_INVALID", "invalid transfer resource certificate");
        let cert = &policy.resource_certificate;
        let products = cert.max_candidates_per_obligation as usize;
        let rule = policy.transfers.first().filter(|t| {
            t.maximum_transfers > 0
                && t.discount.kind == "set_price"
                && t.discount.price.amount_minor == 0
        });
        let mut result = Self {
            rule,
            on_purchase: None,
            overlap: false,
            bound: products,
        };
        let Some(t) = rule else { return Ok(result) };
        // With one capped single and one grant the paid choices are forced.
        // Only a purchase can open a transfer, so defer grouping until the
        // ledger knows whether the boarding used an existing grant.
        if policy.caps.len() == 1 && policy.products.len() == 2 && !t.route_change_required {
            result.on_purchase = result.rule.take();
            return Ok(result);
        }
        if !policy.caps.is_empty()
            || t.route_change_required
            || (policy.products.len() == 1 && cert.zone_price_entry_count <= 1)
        {
            return Ok(result);
        }
        // No two eligible validations can overlap if even adjacent ones are too far apart.
        for pair in events.windows(2) {
            if t.contains(pair[0], pair[1])? {
                let rows = cert.zone_price_entry_count as usize;
                if products < policy.products.len()
                    || cert.max_transfer_state_entries <= t.maximum_transfers
                    || policy
                        .price_schedules
                        .iter()
                        .any(|s| s.base.zone_prices.len() > rows)
                {
                    return Err(invalid());
                }
                // One covering window per possible anchor, product and zone row.
                result.bound = products
                    .checked_mul(cert.max_transfer_state_entries as usize)
                    .and_then(|b| b.checked_mul(rows.max(1)))
                    .ok_or_else(invalid)?;
                result.overlap = true;
                break;
            }
        }
        Ok(result)
    }

    pub fn singles(
        &self,
        events: &[&Event<'_>],
        eligible: &[usize],
        schedule: Option<&PriceSchedule>,
        mut add: impl FnMut(Vec<usize>) -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        let Some(rule) = self.rule else {
            return eligible.iter().try_for_each(|&i| add(vec![i]));
        };
        let mut windows = BTreeSet::new();
        let mut emit = |indices: &[usize]| {
            let mut rest = indices;
            while let Some((&start, next)) = rest.split_first() {
                let mut covers = vec![start];
                for &i in next.iter().take(rule.maximum_transfers as usize) {
                    if !rule.contains(events[start], events[i])? {
                        break;
                    }
                    if rule.route_change_required && events[i].route == events[start].route {
                        break;
                    }
                    covers.push(i);
                }
                if self.overlap {
                    windows.insert(covers);
                    rest = next;
                } else {
                    rest = &rest[covers.len()..];
                    add(covers)?;
                }
            }
            Ok::<_, EngineError>(())
        };
        if let Some(rows) = schedule
            .map(|s| &s.base.zone_prices)
            .filter(|r| self.overlap && !r.is_empty())
        {
            for row in rows {
                let valid: Vec<_> = eligible
                    .iter()
                    .copied()
                    .filter(|&i| {
                        events[i]
                            .zones
                            .iter()
                            .all(|z| row.zone_ids.iter().any(|id| id == z))
                    })
                    .collect();
                emit(&valid)?;
            }
        } else {
            emit(eligible)?;
        }
        windows.into_iter().try_for_each(add)
    }
}
