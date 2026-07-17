//! Golden, boundary, failure, and arrival-permutation tests for J-02 reconstruction.

use std::error::Error;

use serde::Deserialize;
use timebase::{Instant, UtcOffset};
use transit_journey::{
    reconstruct_legs, EventPriorities, IdentifierErrorKind, IdentifierField, JourneyEvent,
    JourneyEventKind, Leg, LegClosure, ReconstructionError, ReconstructionMode,
    ReconstructionRules, RuleError,
};

const GOLDEN_FIXTURE: &str = include_str!("fixtures/CF-J02/journey-reconstruction.json");

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Fixture {
    format_version: String,
    taxonomy_id: String,
    event_priorities: FixturePriorities,
    cases: Vec<FixtureCase>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixturePriorities {
    tap_in: i32,
    tap_out: i32,
    validate: i32,
}

impl FixturePriorities {
    const fn into_domain(self) -> EventPriorities {
        EventPriorities::new(self.tap_in, self.tap_out, self.validate)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureCase {
    name: String,
    mode: String,
    timeout_seconds: u64,
    evaluation_at: String,
    arrival_events: Vec<FixtureEvent>,
    expected_legs: Vec<ExpectedLeg>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureEvent {
    schema_version: String,
    event_id: String,
    account_ref: String,
    event_type: String,
    occurred_at: String,
    source: FixtureSource,
    service: FixtureService,
    event_data: FixtureEventData,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureSource {
    source_id: String,
    source_sequence: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureService {
    stop_ref: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureEventData {
    kind: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExpectedLeg {
    start_event_id: String,
    end_event_id: Option<String>,
    started_at: String,
    ended_at: Option<String>,
    origin_stop_ref: Option<String>,
    destination_stop_ref: Option<String>,
    closure: String,
}

#[test]
fn hand_derived_golden_cases_match_exactly() -> Result<(), Box<dyn Error>> {
    let fixture: Fixture = serde_json::from_str(GOLDEN_FIXTURE)?;
    assert_eq!(fixture.format_version, "1");
    assert_eq!(fixture.taxonomy_id, "J-02");
    assert_eq!(fixture.cases.len(), 4);

    for case in &fixture.cases {
        let rules = fixture_rules(case, fixture.event_priorities)?;
        let events = case
            .arrival_events
            .iter()
            .map(fixture_event)
            .collect::<Result<Vec<_>, _>>()?;
        let evaluation_at = Instant::parse_rfc3339(&case.evaluation_at)?;
        let legs = reconstruct_legs(&events, evaluation_at, rules)?;
        assert_expected_legs(&case.name, &legs, &case.expected_legs)?;

        if case.name == "out-of-order-replay" {
            let mut canonical_arrival = events.clone();
            canonical_arrival.reverse();
            let canonical_legs = reconstruct_legs(&canonical_arrival, evaluation_at, rules)?;
            assert_eq!(legs, canonical_legs);
        }
    }
    Ok(())
}

#[test]
fn property_legs_are_invariant_under_every_arrival_permutation() -> Result<(), Box<dyn Error>> {
    let priorities = EventPriorities::new(10, 20, 30);
    let rules = ReconstructionRules::new(ReconstructionMode::Mixed, 3_600, priorities)?;
    let evaluation_at = instant("2026-03-11T12:00:00Z")?;
    let mut events = vec![
        event(
            "evt_a_in",
            "acct_property",
            JourneyEventKind::TapIn,
            "2026-03-11T08:00:00Z",
            "gate_a",
            1,
            "stop_a",
        )?,
        event(
            "evt_a_out",
            "acct_property",
            JourneyEventKind::TapOut,
            "2026-03-11T08:10:00Z",
            "gate_a",
            2,
            "stop_b",
        )?,
        event(
            "evt_bus",
            "acct_property",
            JourneyEventKind::Validate,
            "2026-03-11T09:00:00Z",
            "validator_b",
            9,
            "stop_c",
        )?,
        event(
            "evt_c_in",
            "acct_property",
            JourneyEventKind::TapIn,
            "2026-03-11T10:00:00Z",
            "gate_c",
            4,
            "stop_d",
        )?,
        event(
            "evt_c_out",
            "acct_property",
            JourneyEventKind::TapOut,
            "2026-03-11T10:20:00Z",
            "gate_c",
            5,
            "stop_e",
        )?,
        event(
            "evt_tram",
            "acct_property",
            JourneyEventKind::Validate,
            "2026-03-11T11:00:00Z",
            "validator_d",
            3,
            "stop_f",
        )?,
    ];
    let expected = reconstruct_legs(&events, evaluation_at, rules)?;
    let mut checked = 0_u16;
    assert_every_permutation(
        &mut events,
        0,
        evaluation_at,
        rules,
        &expected,
        &mut checked,
    )?;
    assert_eq!(checked, 720);
    Ok(())
}

#[test]
fn property_validation_failures_are_invariant_under_arrival_permutation(
) -> Result<(), Box<dyn Error>> {
    let rules = ReconstructionRules::new(
        ReconstructionMode::SingleTap,
        3_600,
        EventPriorities::new(10, 20, 30),
    )?;
    let evaluation_at = instant("2026-03-11T12:00:00Z")?;
    assert_event_id_collision_permutations(evaluation_at, rules)?;
    assert_source_collision_permutations(evaluation_at, rules)?;
    assert_mixed_account_permutations(evaluation_at, rules)?;
    assert_future_event_permutations(evaluation_at, rules)?;
    Ok(())
}

fn assert_event_id_collision_permutations(
    evaluation_at: Instant,
    rules: ReconstructionRules,
) -> Result<(), Box<dyn Error>> {
    let mut events = vec![
        event(
            "evt_collision",
            "acct_a",
            JourneyEventKind::Validate,
            "2026-03-11T08:00:00Z",
            "source_a",
            1,
            "stop_a",
        )?,
        event(
            "evt_collision",
            "acct_a",
            JourneyEventKind::Validate,
            "2026-03-11T08:00:00Z",
            "source_a",
            1,
            "stop_b",
        )?,
    ];
    assert_error_for_every_permutation(
        &mut events,
        0,
        evaluation_at,
        rules,
        &ReconstructionError::EventIdCollision {
            event_id: "evt_collision".to_owned(),
        },
    );
    Ok(())
}

fn assert_source_collision_permutations(
    evaluation_at: Instant,
    rules: ReconstructionRules,
) -> Result<(), Box<dyn Error>> {
    let mut events = vec![
        event(
            "evt_z",
            "acct_a",
            JourneyEventKind::Validate,
            "2026-03-11T08:00:00Z",
            "source_a",
            2,
            "stop_a",
        )?,
        event(
            "evt_a",
            "acct_a",
            JourneyEventKind::Validate,
            "2026-03-11T09:00:00Z",
            "source_a",
            2,
            "stop_b",
        )?,
    ];
    assert_error_for_every_permutation(
        &mut events,
        0,
        evaluation_at,
        rules,
        &ReconstructionError::SourceSequenceCollision {
            account_ref: "acct_a".to_owned(),
            source_id: "source_a".to_owned(),
            source_sequence: 2,
            first_event_id: "evt_a".to_owned(),
            second_event_id: "evt_z".to_owned(),
        },
    );
    Ok(())
}

fn assert_mixed_account_permutations(
    evaluation_at: Instant,
    rules: ReconstructionRules,
) -> Result<(), Box<dyn Error>> {
    let mut events = vec![
        event(
            "evt_z",
            "acct_z",
            JourneyEventKind::Validate,
            "2026-03-11T08:00:00Z",
            "source_z",
            1,
            "stop_a",
        )?,
        event(
            "evt_a",
            "acct_a",
            JourneyEventKind::Validate,
            "2026-03-11T09:00:00Z",
            "source_a",
            1,
            "stop_b",
        )?,
    ];
    assert_error_for_every_permutation(
        &mut events,
        0,
        evaluation_at,
        rules,
        &ReconstructionError::MixedAccounts {
            first_account_ref: "acct_a".to_owned(),
            second_account_ref: "acct_z".to_owned(),
        },
    );
    Ok(())
}

fn assert_future_event_permutations(
    evaluation_at: Instant,
    rules: ReconstructionRules,
) -> Result<(), Box<dyn Error>> {
    let mut events = vec![
        event(
            "evt_z_future",
            "acct_a",
            JourneyEventKind::Validate,
            "2026-03-11T13:00:00Z",
            "source_z",
            1,
            "stop_a",
        )?,
        event(
            "evt_a_future",
            "acct_a",
            JourneyEventKind::Validate,
            "2026-03-11T14:00:00Z",
            "source_a",
            1,
            "stop_b",
        )?,
    ];
    assert_error_for_every_permutation(
        &mut events,
        0,
        evaluation_at,
        rules,
        &ReconstructionError::EventAfterEvaluation {
            event_id: "evt_a_future".to_owned(),
        },
    );
    Ok(())
}

#[test]
fn canonical_priority_and_source_order_break_timestamp_ties() -> Result<(), Box<dyn Error>> {
    let at = instant("2026-03-12T08:00:00Z")?;
    let evaluation_at = instant("2026-03-12T09:00:00Z")?;
    let rules = ReconstructionRules::new(
        ReconstructionMode::TapPairing,
        3_600,
        EventPriorities::new(10, 20, 30),
    )?;
    let tap_out = event_at(
        "evt_tie_out",
        "acct_tie",
        JourneyEventKind::TapOut,
        at,
        "source_a",
        2,
        "stop_b",
    )?;
    let tap_in = event_at(
        "evt_tie_in",
        "acct_tie",
        JourneyEventKind::TapIn,
        at,
        "source_z",
        9,
        "stop_a",
    )?;

    let legs = reconstruct_legs(&[tap_out, tap_in], evaluation_at, rules)?;
    assert_eq!(legs.len(), 1);
    assert_eq!(legs[0].start_event_id(), "evt_tie_in");
    assert_eq!(legs[0].end_event_id(), Some("evt_tie_out"));

    let single_rules = ReconstructionRules::new(
        ReconstructionMode::SingleTap,
        3_600,
        EventPriorities::new(10, 20, 30),
    )?;
    let alpha_later = event_at(
        "evt_source_a_2",
        "acct_source",
        JourneyEventKind::Validate,
        at,
        "source_a",
        2,
        "stop_a",
    )?;
    let beta = event_at(
        "evt_source_b_1",
        "acct_source",
        JourneyEventKind::Validate,
        at,
        "source_b",
        1,
        "stop_b",
    )?;
    let alpha_earlier = event_at(
        "evt_source_a_1",
        "acct_source",
        JourneyEventKind::Validate,
        at,
        "source_a",
        1,
        "stop_c",
    )?;
    let legs = reconstruct_legs(
        &[beta, alpha_later, alpha_earlier],
        evaluation_at,
        single_rules,
    )?;
    let event_ids = legs.iter().map(Leg::start_event_id).collect::<Vec<_>>();
    assert_eq!(
        event_ids,
        ["evt_source_a_1", "evt_source_a_2", "evt_source_b_1"]
    );
    Ok(())
}

#[test]
fn exact_duplicates_are_idempotent_and_collisions_are_typed() -> Result<(), Box<dyn Error>> {
    let rules = ReconstructionRules::new(
        ReconstructionMode::SingleTap,
        3_600,
        EventPriorities::new(10, 20, 30),
    )?;
    let evaluation_at = instant("2026-03-13T09:00:00Z")?;
    let original = event(
        "evt_duplicate",
        "acct_duplicate",
        JourneyEventKind::Validate,
        "2026-03-13T08:00:00Z",
        "source_duplicate",
        1,
        "stop_a",
    )?;
    let legs = reconstruct_legs(&[original.clone(), original.clone()], evaluation_at, rules)?;
    assert_eq!(legs.len(), 1);

    let changed = event(
        "evt_duplicate",
        "acct_duplicate",
        JourneyEventKind::Validate,
        "2026-03-13T08:00:00Z",
        "source_duplicate",
        1,
        "stop_b",
    )?;
    assert_eq!(
        reconstruct_legs(&[original.clone(), changed], evaluation_at, rules),
        Err(ReconstructionError::EventIdCollision {
            event_id: "evt_duplicate".to_owned(),
        })
    );

    let source_collision = event(
        "evt_source_collision",
        "acct_duplicate",
        JourneyEventKind::Validate,
        "2026-03-13T08:10:00Z",
        "source_duplicate",
        1,
        "stop_c",
    )?;
    assert_eq!(
        reconstruct_legs(&[original, source_collision], evaluation_at, rules),
        Err(ReconstructionError::SourceSequenceCollision {
            account_ref: "acct_duplicate".to_owned(),
            source_id: "source_duplicate".to_owned(),
            source_sequence: 1,
            first_event_id: "evt_duplicate".to_owned(),
            second_event_id: "evt_source_collision".to_owned(),
        })
    );
    Ok(())
}

#[test]
fn invalid_state_and_time_inputs_fail_loudly() -> Result<(), Box<dyn Error>> {
    let priorities = EventPriorities::new(10, 20, 30);
    let pairing = ReconstructionRules::new(ReconstructionMode::TapPairing, 3_600, priorities)?;
    let evaluation_at = instant("2026-03-14T09:00:00Z")?;
    let tap_out = event(
        "evt_unmatched",
        "acct_failure",
        JourneyEventKind::TapOut,
        "2026-03-14T08:00:00Z",
        "gate_failure",
        1,
        "stop_a",
    )?;
    assert_eq!(
        reconstruct_legs(&[tap_out], evaluation_at, pairing),
        Err(ReconstructionError::UnmatchedTapOut {
            event_id: "evt_unmatched".to_owned(),
        })
    );

    let validation = event(
        "evt_wrong_mode",
        "acct_failure",
        JourneyEventKind::Validate,
        "2026-03-14T08:00:00Z",
        "validator_failure",
        2,
        "stop_a",
    )?;
    assert_eq!(
        reconstruct_legs(&[validation], evaluation_at, pairing),
        Err(ReconstructionError::EventNotAllowed {
            event_id: "evt_wrong_mode".to_owned(),
            kind: JourneyEventKind::Validate,
            mode: ReconstructionMode::TapPairing,
        })
    );

    let future = event(
        "evt_future",
        "acct_failure",
        JourneyEventKind::TapIn,
        "2026-03-14T10:00:00Z",
        "gate_failure",
        3,
        "stop_a",
    )?;
    assert_eq!(
        reconstruct_legs(&[future], evaluation_at, pairing),
        Err(ReconstructionError::EventAfterEvaluation {
            event_id: "evt_future".to_owned(),
        })
    );

    let maximum = Instant::from_unix_seconds(i64::MAX, UtcOffset::from_seconds(0)?);
    let overflow = event_at(
        "evt_overflow",
        "acct_failure",
        JourneyEventKind::TapIn,
        maximum,
        "gate_failure",
        4,
        "stop_a",
    )?;
    assert_eq!(
        reconstruct_legs(&[overflow], maximum, pairing),
        Err(ReconstructionError::TimeoutOverflow {
            event_id: "evt_overflow".to_owned(),
        })
    );
    Ok(())
}

#[test]
fn open_leg_closes_at_deadline_and_deadline_tap_out_pairs() -> Result<(), Box<dyn Error>> {
    let rules = ReconstructionRules::new(
        ReconstructionMode::TapPairing,
        1_800,
        EventPriorities::new(10, 20, 30),
    )?;
    let tap_in = event(
        "evt_boundary_in",
        "acct_boundary",
        JourneyEventKind::TapIn,
        "2026-03-15T08:00:00Z",
        "gate_boundary",
        1,
        "stop_a",
    )?;
    let open = reconstruct_legs(
        std::slice::from_ref(&tap_in),
        instant("2026-03-15T08:29:59Z")?,
        rules,
    )?;
    assert_eq!(open[0].closure(), LegClosure::Open);
    assert_eq!(open[0].ended_at(), None);

    let timed_out = reconstruct_legs(
        std::slice::from_ref(&tap_in),
        instant("2026-03-15T08:30:00Z")?,
        rules,
    )?;
    assert_eq!(timed_out[0].closure(), LegClosure::Timeout);
    assert_eq!(
        timed_out[0].ended_at(),
        Some(instant("2026-03-15T08:30:00Z")?)
    );

    let tap_out = event(
        "evt_boundary_out",
        "acct_boundary",
        JourneyEventKind::TapOut,
        "2026-03-15T08:30:00Z",
        "gate_boundary",
        2,
        "stop_b",
    )?;
    let paired = reconstruct_legs(&[tap_in, tap_out], instant("2026-03-15T09:00:00Z")?, rules)?;
    assert_eq!(paired[0].closure(), LegClosure::Paired);
    Ok(())
}

#[test]
fn event_and_rule_validation_are_typed() -> Result<(), Box<dyn Error>> {
    assert_eq!(
        ReconstructionRules::new(
            ReconstructionMode::TapPairing,
            0,
            EventPriorities::new(10, 20, 30),
        ),
        Err(RuleError::ZeroTimeout)
    );
    let error = JourneyEvent::new(
        "1invalid",
        "acct_valid",
        JourneyEventKind::TapIn,
        instant("2026-03-16T08:00:00Z")?,
        "source_valid",
        1,
        Some("stop_a".to_owned()),
    )
    .err()
    .ok_or("invalid event unexpectedly succeeded")?;
    assert_eq!(error.field(), IdentifierField::EventId);
    assert_eq!(error.kind(), IdentifierErrorKind::InvalidFirstByte);
    Ok(())
}

fn fixture_rules(
    case: &FixtureCase,
    priorities: FixturePriorities,
) -> Result<ReconstructionRules, Box<dyn Error>> {
    let mode = match case.mode.as_str() {
        "tap_pairing" => ReconstructionMode::TapPairing,
        "single_tap" => ReconstructionMode::SingleTap,
        "mixed" => ReconstructionMode::Mixed,
        other => return Err(format!("unknown fixture mode {other}").into()),
    };
    Ok(ReconstructionRules::new(
        mode,
        case.timeout_seconds,
        priorities.into_domain(),
    )?)
}

fn fixture_event(value: &FixtureEvent) -> Result<JourneyEvent, Box<dyn Error>> {
    if value.schema_version != "1" {
        return Err(format!("unsupported fixture schema {}", value.schema_version).into());
    }
    if value.event_type != value.event_data.kind {
        return Err(format!("fixture discriminator mismatch for {}", value.event_id).into());
    }
    let kind = match value.event_type.as_str() {
        "tap_in" => JourneyEventKind::TapIn,
        "tap_out" => JourneyEventKind::TapOut,
        "validate" => JourneyEventKind::Validate,
        other => return Err(format!("unsupported fixture event type {other}").into()),
    };
    Ok(JourneyEvent::new(
        value.event_id.clone(),
        value.account_ref.clone(),
        kind,
        instant(&value.occurred_at)?,
        value.source.source_id.clone(),
        value.source.source_sequence,
        Some(value.service.stop_ref.clone()),
    )?)
}

fn assert_expected_legs(
    case_name: &str,
    actual: &[Leg],
    expected: &[ExpectedLeg],
) -> Result<(), Box<dyn Error>> {
    assert_eq!(actual.len(), expected.len(), "{case_name}");
    for (actual, expected) in actual.iter().zip(expected) {
        assert_eq!(
            actual.start_event_id(),
            expected.start_event_id,
            "{case_name}"
        );
        assert_eq!(
            actual.end_event_id(),
            expected.end_event_id.as_deref(),
            "{case_name}"
        );
        assert_eq!(
            actual.started_at(),
            instant(&expected.started_at)?,
            "{case_name}"
        );
        let ended_at = expected.ended_at.as_deref().map(instant).transpose()?;
        assert_eq!(actual.ended_at(), ended_at, "{case_name}");
        assert_eq!(
            actual.origin_stop_ref(),
            expected.origin_stop_ref.as_deref(),
            "{case_name}"
        );
        assert_eq!(
            actual.destination_stop_ref(),
            expected.destination_stop_ref.as_deref(),
            "{case_name}"
        );
        let closure = match expected.closure.as_str() {
            "paired" => LegClosure::Paired,
            "single_tap" => LegClosure::SingleTap,
            "timeout" => LegClosure::Timeout,
            "open" => LegClosure::Open,
            other => return Err(format!("unknown fixture closure {other}").into()),
        };
        assert_eq!(actual.closure(), closure, "{case_name}");
    }
    Ok(())
}

fn assert_every_permutation(
    events: &mut [JourneyEvent],
    start: usize,
    evaluation_at: Instant,
    rules: ReconstructionRules,
    expected: &[Leg],
    checked: &mut u16,
) -> Result<(), ReconstructionError> {
    if start == events.len() {
        let actual = reconstruct_legs(events, evaluation_at, rules)?;
        assert_eq!(actual, expected);
        *checked += 1;
        return Ok(());
    }

    for swap_index in start..events.len() {
        events.swap(start, swap_index);
        assert_every_permutation(events, start + 1, evaluation_at, rules, expected, checked)?;
        events.swap(start, swap_index);
    }
    Ok(())
}

fn assert_error_for_every_permutation(
    events: &mut [JourneyEvent],
    start: usize,
    evaluation_at: Instant,
    rules: ReconstructionRules,
    expected: &ReconstructionError,
) {
    if start == events.len() {
        assert_eq!(
            reconstruct_legs(events, evaluation_at, rules),
            Err(expected.clone())
        );
        return;
    }

    for swap_index in start..events.len() {
        events.swap(start, swap_index);
        assert_error_for_every_permutation(events, start + 1, evaluation_at, rules, expected);
        events.swap(start, swap_index);
    }
}

fn event(
    event_id: &str,
    account_ref: &str,
    kind: JourneyEventKind,
    occurred_at: &str,
    source_id: &str,
    source_sequence: u64,
    stop_ref: &str,
) -> Result<JourneyEvent, Box<dyn Error>> {
    event_at(
        event_id,
        account_ref,
        kind,
        instant(occurred_at)?,
        source_id,
        source_sequence,
        stop_ref,
    )
}

#[allow(clippy::too_many_arguments)]
fn event_at(
    event_id: &str,
    account_ref: &str,
    kind: JourneyEventKind,
    occurred_at: Instant,
    source_id: &str,
    source_sequence: u64,
    stop_ref: &str,
) -> Result<JourneyEvent, Box<dyn Error>> {
    Ok(JourneyEvent::new(
        event_id,
        account_ref,
        kind,
        occurred_at,
        source_id,
        source_sequence,
        Some(stop_ref.to_owned()),
    )?)
}

fn instant(value: &str) -> Result<Instant, timebase::TimeError> {
    Instant::parse_rfc3339(value)
}
