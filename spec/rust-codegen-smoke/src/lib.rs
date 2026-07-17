//! Compile-only smoke target for generated fare-solver protobuf bindings.

#![forbid(unsafe_code)]

/// Version 1 public contract generated from `spec/proto`.
#[allow(clippy::doc_markdown, clippy::must_use_candidate)]
pub mod v1 {
    include!(concat!(env!("OUT_DIR"), "/fare_solver.v1.rs"));
}

#[cfg(test)]
mod tests {
    use super::v1::{fare_event, EventSource, EventType, FareEvent, TapInData};

    #[test]
    fn generated_event_types_are_usable() {
        let event = FareEvent {
            schema_version: "1".to_owned(),
            event_id: "evt_test_codegen".to_owned(),
            account_ref: "acct_test_codegen".to_owned(),
            event_type: EventType::TapIn.into(),
            occurred_at: "2026-03-10T08:15:00Z".to_owned(),
            source: Some(EventSource {
                source_id: "source_test_codegen".to_owned(),
                source_sequence: 1,
            }),
            detail: Some(fare_event::Detail::TapIn(TapInData {
                validator_ref: None,
            })),
            ..FareEvent::default()
        };

        assert_eq!(event.event_type(), EventType::TapIn);
    }
}
