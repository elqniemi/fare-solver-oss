//! J-01 replay order and the borrowed fields used by M1 pricing.

use std::collections::{BTreeMap, BTreeSet};

use fare_solver_proto_smoke::v1::{fare_event::Detail, FareEvent};
use serde_json::Value;
use timebase::Instant;

use crate::EngineError;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Input<'a> {
    Json(&'a Value),
    Protobuf(&'a FareEvent),
}

#[derive(PartialEq)]
pub(super) enum Kind<'a> {
    Fare,
    Reversal(Option<&'a str>),
    Imported,
}

pub(super) struct Event<'a> {
    input: Input<'a>,
    pub id: &'a str,
    pub kind: Kind<'a>,
    pub occurred_at: &'a str,
    pub instant: Instant,
    source_id: &'a str,
    source_sequence: u64,
    pub zones: Vec<&'a str>,
    pub mode: Option<&'a str>,
    pub route: Option<&'a str>,
}

impl Event<'_> {
    pub fn imported_entitlement(&self) -> Result<(&str, &str, &str, &str), EngineError> {
        let fields = match self.input {
            Input::Json(value) => {
                let data = value
                    .get("event_data")
                    .ok_or_else(|| invalid("event_data is absent"))?;
                (
                    text(data, "/event_data/entitlement_ref")?,
                    text(data, "/event_data/product_ref")?,
                    text(data, "/event_data/valid_from")?,
                    text(data, "/event_data/valid_until")?,
                )
            }
            Input::Protobuf(event) => {
                let Some(Detail::ImportedEntitlement(data)) = &event.detail else {
                    return Err(invalid("event_data is absent"));
                };
                (
                    data.entitlement_ref.as_str(),
                    data.product_ref.as_str(),
                    data.valid_from.as_str(),
                    data.valid_until.as_str(),
                )
            }
        };
        let (_, _, from, until) = fields;
        if instant(from)? >= instant(until)? {
            return Err(invalid("entitlement validity must be a nonempty interval"));
        }
        Ok(fields)
    }
}

fn invalid(message: impl Into<String>) -> EngineError {
    EngineError::new("EVENT_INVALID", message)
}

fn text<'a>(value: &'a Value, pointer: &str) -> Result<&'a str, EngineError> {
    let key = pointer.rsplit('/').next().unwrap_or(pointer);
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| EngineError::new("INVALID_ARGUMENT", format!("{pointer} must be a string")))
}

fn instant(at: &str) -> Result<Instant, EngineError> {
    Instant::parse_rfc3339(at).map_err(|error| invalid(error.to_string()))
}

fn json_zones(value: Option<&Value>) -> Result<Vec<&str>, EngineError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let bad = || invalid("zone_refs must be a nonempty ordered set of identifiers");
    let ids = value
        .as_array()
        .filter(|ids| !ids.is_empty())
        .ok_or_else(bad)?;
    let mut zones = Vec::with_capacity(ids.len());
    for value in ids {
        let id = value.as_str().filter(|s| !s.is_empty()).ok_or_else(bad)?;
        if zones.last().is_some_and(|prev| *prev >= id) {
            return Err(bad());
        }
        zones.push(id);
    }
    Ok(zones)
}

impl<'a> Input<'a> {
    fn parse(self, event_id: &'a str) -> Result<Event<'a>, EngineError> {
        let unsupported = || EngineError::new("OUT_OF_PROFILE", "expected a single-tap M1 event");
        match self {
            Self::Json(value) => {
                let kind = text(value, "/event_type")?;
                let data = &value["event_data"];
                if value["schema_version"] != "1" || data["kind"] != kind {
                    return Err(invalid("expected a v1 event with matching detail"));
                }
                let occurred_at = text(value, "/occurred_at")?;
                let instant = instant(occurred_at)?;
                let source = value
                    .get("source")
                    .ok_or_else(|| invalid("event source is required"))?;
                let service = &value["service"];
                if value.get("quoted_price").is_some()
                    || (kind != "imported_entitlement" && value.get("rider_slot_refs").is_some())
                    || service.get("distance").is_some()
                    || service.get("stop_sequence").is_some()
                {
                    return Err(unsupported());
                }
                Ok(Event {
                    input: self,
                    id: event_id,
                    occurred_at,
                    instant,
                    kind: match kind {
                        "validate" => Kind::Fare,
                        "reversal" => Kind::Reversal(data["target_event_id"].as_str()),
                        "imported_entitlement" => Kind::Imported,
                        _ => return Err(unsupported()),
                    },
                    source_id: text(source, "/source/source_id")?,
                    source_sequence: source
                        .get("source_sequence")
                        .and_then(Value::as_u64)
                        .ok_or_else(|| invalid("source_sequence must be an integer"))?,
                    zones: json_zones(service.get("zone_refs"))?,
                    mode: service["mode"].as_str(),
                    route: service["route_ref"].as_str(),
                })
            }
            Self::Protobuf(event) => {
                let source = event
                    .source
                    .as_ref()
                    .ok_or_else(|| invalid("event source is required"))?;
                let service = event.service.as_ref();
                if event.quoted_price.is_some()
                    || (!event.rider_slot_refs.is_empty()
                        && !matches!(event.detail, Some(Detail::ImportedEntitlement(_))))
                    || service.is_some_and(|s| s.distance.is_some() || s.stop_sequence.is_some())
                {
                    return Err(unsupported());
                }
                Ok(Event {
                    input: self,
                    id: event_id,
                    occurred_at: &event.occurred_at,
                    instant: instant(&event.occurred_at)?,
                    kind: match &event.detail {
                        Some(Detail::Validate(_)) => Kind::Fare,
                        Some(Detail::Reversal(data)) => Kind::Reversal(Some(&data.target_event_id)),
                        Some(Detail::ImportedEntitlement(_)) => Kind::Imported,
                        _ => return Err(unsupported()),
                    },
                    source_id: &source.source_id,
                    source_sequence: source.source_sequence,
                    zones: service
                        .into_iter()
                        .flat_map(|s| &s.zone_refs)
                        .map(String::as_str)
                        .collect(),
                    mode: service.and_then(|s| s.mode.as_deref()),
                    route: service.and_then(|s| s.route_ref.as_deref()),
                })
            }
        }
    }
}

pub(super) fn canonical_events<'a>(
    submitted: impl Iterator<Item = Input<'a>>,
) -> Result<Vec<Event<'a>>, EngineError> {
    // Compare complete submissions before projecting fields. Credentials and other
    // unpriced facts still participate in collision detection.
    let mut by_id = BTreeMap::new();
    for input in submitted {
        let id = match input {
            Input::Json(value) => text(value, "/event_id")?,
            Input::Protobuf(event) => &event.event_id,
        };
        if by_id.insert(id, input).is_some_and(|prior| prior != input) {
            return Err(EngineError::new(
                "EVENT_ID_COLLISION",
                format!("event {id} was submitted with different bytes"),
            ));
        }
    }
    if by_id.is_empty() {
        return Err(invalid("event history is empty"));
    }
    let mut events = Vec::with_capacity(by_id.len());
    let mut sources = BTreeSet::new();
    let mut account = None;
    for (id, input) in by_id {
        let current = match input {
            Input::Json(value) => text(value, "/account_ref")?,
            Input::Protobuf(event) => &event.account_ref,
        };
        if *account.get_or_insert(current) != current {
            return Err(invalid("all events must have the same account_ref"));
        }
        let event = input.parse(id)?;
        if !sources.insert((event.source_id, event.source_sequence)) {
            return Err(invalid("source sequence conflict"));
        }
        events.push(event);
    }
    events.sort_unstable_by_key(|e| (e.instant, e.source_id, e.source_sequence, e.id));
    Ok(events)
}
