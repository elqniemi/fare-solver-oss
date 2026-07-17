//! Deterministic transit journey reconstruction for J-01..J-07.
//!
//! Event ordering and evaluation time are supplied explicitly; this crate reads no clocks. The
//! MVP reconstructs paired tap legs, single-tap boarding legs, and timeout closures from the
//! canonical event order defined by `spec/events.md`.

#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt::{self, Display, Formatter};

use timebase::Instant;

/// The crate's semantic API version.
pub const API_VERSION: &str = env!("CARGO_PKG_VERSION");

const IDENTIFIER_MAX_BYTES: usize = 128;

/// Journey-relevant event discriminator from the J-01 vocabulary.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum JourneyEventKind {
    /// Entry into a tap-in/tap-out service.
    TapIn,
    /// Exit from a tap-in/tap-out service.
    TapOut,
    /// Boarding or validation in a single-tap service.
    Validate,
}

impl Display for JourneyEventKind {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::TapIn => "tap_in",
            Self::TapOut => "tap_out",
            Self::Validate => "validate",
        })
    }
}

/// Policy-selected leg-reconstruction mode.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReconstructionMode {
    /// Only tap-in and tap-out events are accepted.
    TapPairing,
    /// Only single-tap validation events are accepted.
    SingleTap,
    /// Both paired and single-tap services are accepted.
    Mixed,
}

impl ReconstructionMode {
    const fn accepts(self, kind: JourneyEventKind) -> bool {
        matches!(
            (self, kind),
            (
                Self::TapPairing,
                JourneyEventKind::TapIn | JourneyEventKind::TapOut
            ) | (Self::SingleTap, JourneyEventKind::Validate)
                | (Self::Mixed, _)
        )
    }
}

impl Display for ReconstructionMode {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::TapPairing => "tap_pairing",
            Self::SingleTap => "single_tap",
            Self::Mixed => "mixed",
        })
    }
}

/// Complete priority table for the event kinds reachable by journey reconstruction.
///
/// Priorities are signed policy values. Equal values are valid because the remaining canonical
/// keys still provide a total order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EventPriorities {
    tap_in: i32,
    tap_out: i32,
    validate: i32,
}

impl EventPriorities {
    /// Construct the complete reachable-event priority table.
    #[must_use]
    pub const fn new(tap_in: i32, tap_out: i32, validate: i32) -> Self {
        Self {
            tap_in,
            tap_out,
            validate,
        }
    }

    /// Return the compiled priority for an event kind.
    #[must_use]
    pub const fn for_kind(self, kind: JourneyEventKind) -> i32 {
        match kind {
            JourneyEventKind::TapIn => self.tap_in,
            JourneyEventKind::TapOut => self.tap_out,
            JourneyEventKind::Validate => self.validate,
        }
    }
}

/// Exact reconstruction rules supplied by the compiled policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReconstructionRules {
    mode: ReconstructionMode,
    timeout_seconds: u64,
    priorities: EventPriorities,
}

impl ReconstructionRules {
    /// Construct rules with an explicit nonzero timeout and complete priority table.
    ///
    /// # Errors
    ///
    /// Returns [`RuleError::ZeroTimeout`] when `timeout_seconds` is zero.
    pub const fn new(
        mode: ReconstructionMode,
        timeout_seconds: u64,
        priorities: EventPriorities,
    ) -> Result<Self, RuleError> {
        if timeout_seconds == 0 {
            Err(RuleError::ZeroTimeout)
        } else {
            Ok(Self {
                mode,
                timeout_seconds,
                priorities,
            })
        }
    }

    /// Return the policy reconstruction mode.
    #[must_use]
    pub const fn mode(self) -> ReconstructionMode {
        self.mode
    }

    /// Return the exact timeout in whole seconds.
    #[must_use]
    pub const fn timeout_seconds(self) -> u64 {
        self.timeout_seconds
    }

    /// Return the complete policy event-priority table.
    #[must_use]
    pub const fn priorities(self) -> EventPriorities {
        self.priorities
    }
}

/// Invalid reconstruction-rule failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuleError {
    /// Policy supplied a zero-second timeout, forbidden by the policy schema.
    ZeroTimeout,
}

impl Display for RuleError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroTimeout => formatter.write_str("journey timeout must be greater than zero"),
        }
    }
}

impl Error for RuleError {}

/// Identifier-bearing field rejected while constructing a journey event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdentifierField {
    /// Globally unique event ID.
    EventId,
    /// Fare-account reference.
    AccountRef,
    /// Source device or upstream-system ID.
    SourceId,
    /// Optional stop reference.
    StopRef,
}

impl Display for IdentifierField {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::EventId => "event_id",
            Self::AccountRef => "account_ref",
            Self::SourceId => "source_id",
            Self::StopRef => "stop_ref",
        })
    }
}

/// Exact reason an identifier differs from the v1 event-schema grammar.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdentifierErrorKind {
    /// Identifier is empty.
    Empty,
    /// Identifier exceeds 128 ASCII bytes.
    TooLong,
    /// First byte is not an ASCII letter.
    InvalidFirstByte,
    /// A later byte is outside `[A-Za-z0-9._:-]`.
    InvalidByte,
}

impl Display for IdentifierErrorKind {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Empty => "is empty",
            Self::TooLong => "exceeds 128 bytes",
            Self::InvalidFirstByte => "must start with an ASCII letter",
            Self::InvalidByte => "contains a byte outside [A-Za-z0-9._:-]",
        })
    }
}

/// Typed canonical-event construction failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct JourneyEventError {
    field: IdentifierField,
    kind: IdentifierErrorKind,
}

impl JourneyEventError {
    /// Return the invalid input field.
    #[must_use]
    pub const fn field(self) -> IdentifierField {
        self.field
    }

    /// Return the exact grammar violation.
    #[must_use]
    pub const fn kind(self) -> IdentifierErrorKind {
        self.kind
    }
}

impl Display for JourneyEventError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} {}", self.field, self.kind)
    }
}

impl Error for JourneyEventError {}

/// Validated immutable subset of a canonical fare event used by J-02 reconstruction.
#[derive(Clone, Debug)]
pub struct JourneyEvent {
    event_id: String,
    account_ref: String,
    kind: JourneyEventKind,
    occurred_at: Instant,
    source_id: String,
    source_sequence: u64,
    stop_ref: Option<String>,
}

impl JourneyEvent {
    /// Construct and validate one journey-relevant canonical event.
    ///
    /// The schema version and detail discriminator are represented by this Rust type and
    /// [`JourneyEventKind`]. Every identifier is checked against the v1 ASCII grammar.
    ///
    /// # Errors
    ///
    /// Returns a typed [`JourneyEventError`] naming the first invalid identifier field.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        event_id: impl Into<String>,
        account_ref: impl Into<String>,
        kind: JourneyEventKind,
        occurred_at: Instant,
        source_id: impl Into<String>,
        source_sequence: u64,
        stop_ref: Option<String>,
    ) -> Result<Self, JourneyEventError> {
        let event_id = event_id.into();
        validate_identifier(&event_id, IdentifierField::EventId)?;
        let account_ref = account_ref.into();
        validate_identifier(&account_ref, IdentifierField::AccountRef)?;
        let source_id = source_id.into();
        validate_identifier(&source_id, IdentifierField::SourceId)?;
        if let Some(stop) = stop_ref.as_deref() {
            validate_identifier(stop, IdentifierField::StopRef)?;
        }
        Ok(Self {
            event_id,
            account_ref,
            kind,
            occurred_at,
            source_id,
            source_sequence,
            stop_ref,
        })
    }

    /// Return the globally unique event ID.
    #[must_use]
    pub fn event_id(&self) -> &str {
        &self.event_id
    }

    /// Return the event's fare-account reference.
    #[must_use]
    pub fn account_ref(&self) -> &str {
        &self.account_ref
    }

    /// Return the journey event kind.
    #[must_use]
    pub const fn kind(&self) -> JourneyEventKind {
        self.kind
    }

    /// Return the exact occurrence instant.
    #[must_use]
    pub const fn occurred_at(&self) -> Instant {
        self.occurred_at
    }

    /// Return the canonical source ID.
    #[must_use]
    pub fn source_id(&self) -> &str {
        &self.source_id
    }

    /// Return the unsigned source-local sequence.
    #[must_use]
    pub const fn source_sequence(&self) -> u64 {
        self.source_sequence
    }

    /// Return the event stop, when supplied.
    #[must_use]
    pub fn stop_ref(&self) -> Option<&str> {
        self.stop_ref.as_deref()
    }

    fn content_eq(&self, other: &Self) -> bool {
        self.event_id == other.event_id
            && self.account_ref == other.account_ref
            && self.kind == other.kind
            && self.occurred_at == other.occurred_at
            && self.occurred_at.source_offset() == other.occurred_at.source_offset()
            && self.source_id == other.source_id
            && self.source_sequence == other.source_sequence
            && self.stop_ref == other.stop_ref
    }
}

/// How a reconstructed leg ended at the supplied evaluation instant.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LegClosure {
    /// Tap-out paired with a preceding tap-in.
    Paired,
    /// A validation formed an instantaneous single-tap boarding leg.
    SingleTap,
    /// A tap-in closed exactly at its policy timeout deadline.
    Timeout,
    /// A tap-in remains open because evaluation precedes its deadline.
    Open,
}

/// Deterministically reconstructed transit leg.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Leg {
    start_event_id: String,
    end_event_id: Option<String>,
    started_at: Instant,
    ended_at: Option<Instant>,
    origin_stop_ref: Option<String>,
    destination_stop_ref: Option<String>,
    closure: LegClosure,
}

impl Leg {
    /// Return the event that opened or wholly defined this leg.
    #[must_use]
    pub fn start_event_id(&self) -> &str {
        &self.start_event_id
    }

    /// Return the paired tap-out event, when one exists.
    #[must_use]
    pub fn end_event_id(&self) -> Option<&str> {
        self.end_event_id.as_deref()
    }

    /// Return the exact leg start instant.
    #[must_use]
    pub const fn started_at(&self) -> Instant {
        self.started_at
    }

    /// Return the exact leg end, absent only for an open leg.
    #[must_use]
    pub const fn ended_at(&self) -> Option<Instant> {
        self.ended_at
    }

    /// Return the tap-in or validation stop, when supplied.
    #[must_use]
    pub fn origin_stop_ref(&self) -> Option<&str> {
        self.origin_stop_ref.as_deref()
    }

    /// Return the paired tap-out stop, when supplied.
    #[must_use]
    pub fn destination_stop_ref(&self) -> Option<&str> {
        self.destination_stop_ref.as_deref()
    }

    /// Return how this leg ended at evaluation.
    #[must_use]
    pub const fn closure(&self) -> LegClosure {
        self.closure
    }

    fn single_tap(event: &JourneyEvent) -> Self {
        Self {
            start_event_id: event.event_id.clone(),
            end_event_id: None,
            started_at: event.occurred_at,
            ended_at: Some(event.occurred_at),
            origin_stop_ref: event.stop_ref.clone(),
            destination_stop_ref: None,
            closure: LegClosure::SingleTap,
        }
    }

    fn paired(start: &JourneyEvent, end: &JourneyEvent) -> Self {
        Self {
            start_event_id: start.event_id.clone(),
            end_event_id: Some(end.event_id.clone()),
            started_at: start.occurred_at,
            ended_at: Some(end.occurred_at),
            origin_stop_ref: start.stop_ref.clone(),
            destination_stop_ref: end.stop_ref.clone(),
            closure: LegClosure::Paired,
        }
    }

    fn timeout(start: &JourneyEvent, ended_at: Instant) -> Self {
        Self {
            start_event_id: start.event_id.clone(),
            end_event_id: None,
            started_at: start.occurred_at,
            ended_at: Some(ended_at),
            origin_stop_ref: start.stop_ref.clone(),
            destination_stop_ref: None,
            closure: LegClosure::Timeout,
        }
    }

    fn open(start: &JourneyEvent) -> Self {
        Self {
            start_event_id: start.event_id.clone(),
            end_event_id: None,
            started_at: start.occurred_at,
            ended_at: None,
            origin_stop_ref: start.stop_ref.clone(),
            destination_stop_ref: None,
            closure: LegClosure::Open,
        }
    }
}

/// Loud deterministic-reconstruction failure.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReconstructionError {
    /// The same event ID names different immutable facts.
    EventIdCollision {
        /// Colliding globally unique event ID.
        event_id: String,
    },
    /// Two event IDs claim one account/source/sequence tuple.
    SourceSequenceCollision {
        /// Fare account containing the collision.
        account_ref: String,
        /// Source ID containing the collision.
        source_id: String,
        /// Colliding unsigned source-local sequence.
        source_sequence: u64,
        /// Event accepted first in arrival order.
        first_event_id: String,
        /// Later conflicting event.
        second_event_id: String,
    },
    /// Reconstruction input contains more than one fare account.
    MixedAccounts {
        /// First account observed in arrival order.
        first_account_ref: String,
        /// Conflicting later account.
        second_account_ref: String,
    },
    /// An event occurs after the explicit evaluation instant.
    EventAfterEvaluation {
        /// Future event excluded from reconstruction.
        event_id: String,
    },
    /// Event kind is unreachable under the policy reconstruction mode.
    EventNotAllowed {
        /// Rejected event.
        event_id: String,
        /// Rejected event kind.
        kind: JourneyEventKind,
        /// Policy mode that excludes the event kind.
        mode: ReconstructionMode,
    },
    /// Tap-out has no open tap-in in canonical replay order.
    UnmatchedTapOut {
        /// Unmatched tap-out event.
        event_id: String,
    },
    /// A second tap-in occurs before the open leg closes or times out.
    TapInWhileOpen {
        /// New conflicting tap-in event.
        event_id: String,
        /// Tap-in that already owns the open leg.
        open_event_id: String,
    },
    /// A validation occurs while a paired leg remains open.
    ValidationWhileOpen {
        /// Conflicting validation event.
        event_id: String,
        /// Tap-in that owns the open leg.
        open_event_id: String,
    },
    /// Adding the policy timeout to a tap-in instant exceeds the timestamp domain.
    TimeoutOverflow {
        /// Tap-in whose timeout cannot be represented.
        event_id: String,
    },
}

impl Display for ReconstructionError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::EventIdCollision { event_id } => {
                write!(formatter, "event ID collision for {event_id}")
            }
            Self::SourceSequenceCollision {
                account_ref,
                source_id,
                source_sequence,
                first_event_id,
                second_event_id,
            } => write!(
                formatter,
                "source sequence collision for {account_ref}/{source_id}/{source_sequence}: \
                 {first_event_id} conflicts with {second_event_id}"
            ),
            Self::MixedAccounts {
                first_account_ref,
                second_account_ref,
            } => write!(
                formatter,
                "mixed fare accounts: {first_account_ref} and {second_account_ref}"
            ),
            Self::EventAfterEvaluation { event_id } => {
                write!(formatter, "event {event_id} occurs after evaluation")
            }
            Self::EventNotAllowed {
                event_id,
                kind,
                mode,
            } => write!(
                formatter,
                "event {event_id} of kind {kind} is not allowed in {mode} mode"
            ),
            Self::UnmatchedTapOut { event_id } => {
                write!(formatter, "tap-out {event_id} has no open tap-in")
            }
            Self::TapInWhileOpen {
                event_id,
                open_event_id,
            } => write!(
                formatter,
                "tap-in {event_id} conflicts with open tap-in {open_event_id}"
            ),
            Self::ValidationWhileOpen {
                event_id,
                open_event_id,
            } => write!(
                formatter,
                "validation {event_id} conflicts with open tap-in {open_event_id}"
            ),
            Self::TimeoutOverflow { event_id } => {
                write!(
                    formatter,
                    "timeout for tap-in {event_id} exceeds timestamp range"
                )
            }
        }
    }
}

impl Error for ReconstructionError {}

/// Reconstruct journey legs from an accepted event set at an explicit evaluation instant.
///
/// Arrival order is deliberately ignored. Events are validated and deduplicated before sorting by
/// `(occurred_at, policy_priority, source_id, source_sequence, event_id)`. Exact duplicates are
/// idempotent. A tap-out exactly at its timeout deadline pairs normally; a later event first closes
/// the open leg at the deadline. An open tap-in remains represented as [`LegClosure::Open`] until
/// evaluation reaches that deadline.
///
/// # Errors
///
/// Returns a typed [`ReconstructionError`] for collisions, mixed accounts, future events,
/// mode-incompatible events, invalid state transitions, or timestamp overflow. No partial legs
/// are returned with an error.
pub fn reconstruct_legs(
    arrival_events: &[JourneyEvent],
    evaluation_at: Instant,
    rules: ReconstructionRules,
) -> Result<Vec<Leg>, ReconstructionError> {
    let mut events = validate_and_deduplicate(arrival_events, evaluation_at)?;
    events.sort_by(|left, right| canonical_cmp(left, right, rules.priorities));

    let mut legs = Vec::new();
    let mut open: Option<&JourneyEvent> = None;

    for event in events {
        if !rules.mode.accepts(event.kind) {
            return Err(ReconstructionError::EventNotAllowed {
                event_id: event.event_id.clone(),
                kind: event.kind,
                mode: rules.mode,
            });
        }

        if let Some(start) = open {
            let deadline = timeout_deadline(start, rules.timeout_seconds)?;
            if event.occurred_at > deadline {
                legs.push(Leg::timeout(start, deadline));
                open = None;
            }
        }

        match event.kind {
            JourneyEventKind::TapIn => {
                if let Some(start) = open {
                    return Err(ReconstructionError::TapInWhileOpen {
                        event_id: event.event_id.clone(),
                        open_event_id: start.event_id.clone(),
                    });
                }
                open = Some(event);
            }
            JourneyEventKind::TapOut => {
                let Some(start) = open.take() else {
                    return Err(ReconstructionError::UnmatchedTapOut {
                        event_id: event.event_id.clone(),
                    });
                };
                legs.push(Leg::paired(start, event));
            }
            JourneyEventKind::Validate => {
                if let Some(start) = open {
                    return Err(ReconstructionError::ValidationWhileOpen {
                        event_id: event.event_id.clone(),
                        open_event_id: start.event_id.clone(),
                    });
                }
                legs.push(Leg::single_tap(event));
            }
        }
    }

    if let Some(start) = open {
        let deadline = timeout_deadline(start, rules.timeout_seconds)?;
        if evaluation_at >= deadline {
            legs.push(Leg::timeout(start, deadline));
        } else {
            legs.push(Leg::open(start));
        }
    }

    Ok(legs)
}

fn validate_identifier(identifier: &str, field: IdentifierField) -> Result<(), JourneyEventError> {
    let bytes = identifier.as_bytes();
    let kind = if bytes.is_empty() {
        Some(IdentifierErrorKind::Empty)
    } else if bytes.len() > IDENTIFIER_MAX_BYTES {
        Some(IdentifierErrorKind::TooLong)
    } else if !bytes[0].is_ascii_alphabetic() {
        Some(IdentifierErrorKind::InvalidFirstByte)
    } else if !bytes[1..]
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'.' | b'_' | b':' | b'-'))
    {
        Some(IdentifierErrorKind::InvalidByte)
    } else {
        None
    };

    match kind {
        Some(kind) => Err(JourneyEventError { field, kind }),
        None => Ok(()),
    }
}

fn validate_and_deduplicate(
    arrival_events: &[JourneyEvent],
    evaluation_at: Instant,
) -> Result<Vec<&JourneyEvent>, ReconstructionError> {
    let mut event_id_groups: BTreeMap<&str, Vec<&JourneyEvent>> = BTreeMap::new();
    for event in arrival_events {
        event_id_groups
            .entry(event.event_id.as_str())
            .or_default()
            .push(event);
    }

    let mut events = Vec::with_capacity(event_id_groups.len());
    for (event_id, group) in event_id_groups {
        let representative = group[0];
        if !group.iter().all(|event| representative.content_eq(event)) {
            return Err(ReconstructionError::EventIdCollision {
                event_id: event_id.to_owned(),
            });
        }
        events.push(representative);
    }

    let mut source_groups: BTreeMap<(&str, &str, u64), Vec<&str>> = BTreeMap::new();
    for event in &events {
        source_groups
            .entry((
                event.account_ref.as_str(),
                event.source_id.as_str(),
                event.source_sequence,
            ))
            .or_default()
            .push(event.event_id.as_str());
    }
    for ((account_ref, source_id, source_sequence), event_ids) in source_groups {
        if event_ids.len() > 1 {
            return Err(ReconstructionError::SourceSequenceCollision {
                account_ref: account_ref.to_owned(),
                source_id: source_id.to_owned(),
                source_sequence,
                first_event_id: event_ids[0].to_owned(),
                second_event_id: event_ids[1].to_owned(),
            });
        }
    }

    let accounts = events
        .iter()
        .map(|event| event.account_ref.as_str())
        .collect::<BTreeSet<_>>();
    if let Some((first_account_ref, second_account_ref)) =
        accounts.iter().zip(accounts.iter().skip(1)).next()
    {
        return Err(ReconstructionError::MixedAccounts {
            first_account_ref: (*first_account_ref).to_owned(),
            second_account_ref: (*second_account_ref).to_owned(),
        });
    }

    if let Some(event) = events
        .iter()
        .find(|event| event.occurred_at > evaluation_at)
    {
        return Err(ReconstructionError::EventAfterEvaluation {
            event_id: event.event_id.clone(),
        });
    }

    Ok(events)
}

fn canonical_cmp(
    left: &JourneyEvent,
    right: &JourneyEvent,
    priorities: EventPriorities,
) -> Ordering {
    (
        left.occurred_at,
        priorities.for_kind(left.kind),
        left.source_id.as_str(),
        left.source_sequence,
        left.event_id.as_str(),
    )
        .cmp(&(
            right.occurred_at,
            priorities.for_kind(right.kind),
            right.source_id.as_str(),
            right.source_sequence,
            right.event_id.as_str(),
        ))
}

fn timeout_deadline(
    start: &JourneyEvent,
    timeout_seconds: u64,
) -> Result<Instant, ReconstructionError> {
    let unix_seconds = i128::from(start.occurred_at.unix_seconds())
        .checked_add(i128::from(timeout_seconds))
        .and_then(|value| i64::try_from(value).ok())
        .ok_or_else(|| ReconstructionError::TimeoutOverflow {
            event_id: start.event_id.clone(),
        })?;
    Instant::from_unix_timestamp(
        unix_seconds,
        start.occurred_at.nanosecond(),
        start.occurred_at.source_offset(),
    )
    .map_err(|_| ReconstructionError::TimeoutOverflow {
        event_id: start.event_id.clone(),
    })
}
