//! Deterministic time and calendar primitives for W-01..W-12.
//!
//! This pure kernel crate uses only explicit instants and embedded, versioned timezone data. It
//! performs no I/O, never reads the OS timezone database, and obtains no implicit current time.

#![forbid(unsafe_code)]

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::hash::{Hash, Hasher};
use std::sync::{LazyLock, OnceLock};

const SECONDS_PER_DAY: i64 = 86_400;

/// A UTC offset in whole seconds.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct UtcOffset {
    seconds: i32,
}

impl UtcOffset {
    /// Construct an offset after validating the IANA-supported range of ±24 hours, exclusive.
    ///
    /// # Errors
    ///
    /// Returns [`TimeError::OffsetOutOfRange`] when the offset reaches or exceeds 24 hours.
    pub fn from_seconds(seconds: i32) -> Result<Self, TimeError> {
        if (-86_399..=86_399).contains(&seconds) {
            Ok(Self { seconds })
        } else {
            Err(TimeError::OffsetOutOfRange)
        }
    }

    /// Return the signed offset in seconds east of UTC.
    #[must_use]
    pub const fn seconds(self) -> i32 {
        self.seconds
    }
}

/// An absolute instant paired with the explicit offset supplied by its source.
///
/// Equality, ordering, and hashing use only the absolute timestamp. The source offset is retained
/// as input metadata and never changes an instant's identity.
#[derive(Clone, Copy, Debug)]
pub struct Instant {
    unix_seconds: i64,
    nanosecond: u32,
    source_offset: UtcOffset,
}

impl Instant {
    /// Construct an instant from Unix seconds and the offset carried by the input.
    #[must_use]
    pub const fn from_unix_seconds(unix_seconds: i64, source_offset: UtcOffset) -> Self {
        Self {
            unix_seconds,
            nanosecond: 0,
            source_offset,
        }
    }

    /// Construct an instant from Unix seconds, nanoseconds, and the offset carried by the input.
    ///
    /// # Errors
    ///
    /// Returns [`TimeError::ComponentOutOfRange`] when `nanosecond` is not below one billion.
    pub const fn from_unix_timestamp(
        unix_seconds: i64,
        nanosecond: u32,
        source_offset: UtcOffset,
    ) -> Result<Self, TimeError> {
        if nanosecond < 1_000_000_000 {
            Ok(Self {
                unix_seconds,
                nanosecond,
                source_offset,
            })
        } else {
            Err(TimeError::ComponentOutOfRange)
        }
    }

    /// Parse an RFC 3339 timestamp. An explicit `Z` or numeric UTC offset is mandatory.
    ///
    /// # Errors
    ///
    /// Returns a typed format, range, missing-offset, or overflow error for invalid input.
    pub fn parse_rfc3339(input: &str) -> Result<Self, TimeError> {
        let (date_text, time_and_offset) = input.split_once('T').ok_or(TimeError::InvalidFormat)?;
        let date = parse_date(date_text)?;
        let (time_text, offset) = parse_time_and_offset(time_and_offset)?;
        let time = parse_time(time_text)?;
        let local_seconds = date_time_to_epoch(LocalDateTime::new(date, time))?;
        let unix_seconds = local_seconds
            .checked_sub(i64::from(offset.seconds()))
            .ok_or(TimeError::ArithmeticOverflow)?;
        Self::from_unix_timestamp(unix_seconds, time.nanosecond(), offset)
    }

    /// Return seconds since the Unix epoch.
    #[must_use]
    pub const fn unix_seconds(self) -> i64 {
        self.unix_seconds
    }

    /// Return the fractional nanosecond within the Unix second.
    #[must_use]
    pub const fn nanosecond(self) -> u32 {
        self.nanosecond
    }

    /// Return the offset explicitly carried by the parsed source timestamp.
    #[must_use]
    pub const fn source_offset(self) -> UtcOffset {
        self.source_offset
    }
}

impl PartialEq for Instant {
    fn eq(&self, other: &Self) -> bool {
        (self.unix_seconds, self.nanosecond) == (other.unix_seconds, other.nanosecond)
    }
}

impl Eq for Instant {}

impl PartialOrd for Instant {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Instant {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.unix_seconds, self.nanosecond).cmp(&(other.unix_seconds, other.nanosecond))
    }
}

impl Hash for Instant {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.unix_seconds.hash(state);
        self.nanosecond.hash(state);
    }
}

/// A Gregorian calendar date.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct LocalDate {
    year: i32,
    month: u8,
    day: u8,
}

impl LocalDate {
    /// Construct a validated Gregorian date.
    ///
    /// # Errors
    ///
    /// Returns [`TimeError::ComponentOutOfRange`] when the month or day is invalid.
    pub fn new(year: i32, month: u8, day: u8) -> Result<Self, TimeError> {
        let date = Self { year, month, day };
        validate_date(date)?;
        Ok(date)
    }

    /// Return the proleptic Gregorian year.
    #[must_use]
    pub const fn year(self) -> i32 {
        self.year
    }

    /// Return the month in `1..=12`.
    #[must_use]
    pub const fn month(self) -> u8 {
        self.month
    }

    /// Return the validated day of the month.
    #[must_use]
    pub const fn day(self) -> u8 {
        self.day
    }
}

/// A wall-clock time with nanosecond precision.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct LocalTime {
    hour: u8,
    minute: u8,
    second: u8,
    nanosecond: u32,
}

impl LocalTime {
    /// Midnight with no fractional second.
    pub const MIDNIGHT: Self = Self {
        hour: 0,
        minute: 0,
        second: 0,
        nanosecond: 0,
    };

    /// Construct a validated local time. Leap seconds are rejected.
    ///
    /// # Errors
    ///
    /// Returns [`TimeError::ComponentOutOfRange`] when any component is invalid.
    pub const fn new(hour: u8, minute: u8, second: u8) -> Result<Self, TimeError> {
        Self::from_hms_nano(hour, minute, second, 0)
    }

    /// Construct a validated local time with nanosecond precision. Leap seconds are rejected.
    ///
    /// # Errors
    ///
    /// Returns [`TimeError::ComponentOutOfRange`] when any component is invalid.
    pub const fn from_hms_nano(
        hour: u8,
        minute: u8,
        second: u8,
        nanosecond: u32,
    ) -> Result<Self, TimeError> {
        if hour < 24 && minute < 60 && second < 60 && nanosecond < 1_000_000_000 {
            Ok(Self {
                hour,
                minute,
                second,
                nanosecond,
            })
        } else {
            Err(TimeError::ComponentOutOfRange)
        }
    }

    /// Return the hour in `0..=23`.
    #[must_use]
    pub const fn hour(self) -> u8 {
        self.hour
    }

    /// Return the minute in `0..=59`.
    #[must_use]
    pub const fn minute(self) -> u8 {
        self.minute
    }

    /// Return the second in `0..=59`.
    #[must_use]
    pub const fn second(self) -> u8 {
        self.second
    }

    /// Return the fractional nanosecond within the second.
    #[must_use]
    pub const fn nanosecond(self) -> u32 {
        self.nanosecond
    }

    fn seconds_since_midnight(self) -> i64 {
        i64::from(self.hour) * 3_600 + i64::from(self.minute) * 60 + i64::from(self.second)
    }
}

/// A local date and time without an implied timezone or offset.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct LocalDateTime {
    date: LocalDate,
    time: LocalTime,
}

impl LocalDateTime {
    /// Construct a local date-time from validated components.
    #[must_use]
    pub const fn new(date: LocalDate, time: LocalTime) -> Self {
        Self { date, time }
    }

    /// Return the calendar date.
    #[must_use]
    pub const fn date(self) -> LocalDate {
        self.date
    }

    /// Return the wall-clock time.
    #[must_use]
    pub const fn time(self) -> LocalTime {
        self.time
    }
}

/// How to resolve a repeated local wall time during a backward DST transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AmbiguousTime {
    /// Select the chronologically earlier matching instant.
    Earlier,
    /// Select the chronologically later matching instant.
    Later,
    /// Reject the ambiguous local time.
    Reject,
}

/// How to resolve a local wall time skipped by a forward timezone transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NonexistentTime {
    /// Reject the nonexistent wall time.
    Reject,
    /// Move forward by the transition gap, preserving minutes, seconds, and nanoseconds.
    ShiftForward,
    /// Move backward by the transition gap, preserving minutes, seconds, and nanoseconds.
    ShiftBackward,
}

/// Explicit resolution for repeated and skipped local wall times.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LocalTimeResolution {
    ambiguous: AmbiguousTime,
    nonexistent: NonexistentTime,
}

impl LocalTimeResolution {
    /// Reject both repeated and skipped local wall times.
    pub const REJECT: Self = Self::new(AmbiguousTime::Reject, NonexistentTime::Reject);

    /// Construct an explicit transition-resolution policy.
    #[must_use]
    pub const fn new(ambiguous: AmbiguousTime, nonexistent: NonexistentTime) -> Self {
        Self {
            ambiguous,
            nonexistent,
        }
    }

    /// Return the repeated-time policy.
    #[must_use]
    pub const fn ambiguous(self) -> AmbiguousTime {
        self.ambiguous
    }

    /// Return the skipped-time policy.
    #[must_use]
    pub const fn nonexistent(self) -> NonexistentTime {
        self.nonexistent
    }
}

/// Explicit behavior when a target month does not contain the source day.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MonthClamp {
    /// Use the target month's final day.
    ClampToLastDay,
    /// Carry excess days into the following month.
    OverflowToNext,
}

/// A half-open interval `[start, end)` of absolute instants.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Interval {
    /// Inclusive start.
    pub start: Instant,
    /// Exclusive end.
    pub end: Instant,
}

impl Interval {
    /// Return the exact interval length in seconds.
    ///
    /// # Errors
    ///
    /// Returns [`TimeError::NonIntegralSecondDuration`] when the exact duration contains a
    /// fractional second, or [`TimeError::ArithmeticOverflow`] when it exceeds `i64` seconds.
    pub fn duration_seconds(self) -> Result<i64, TimeError> {
        let nanoseconds = self.duration_nanoseconds()?;
        if nanoseconds % 1_000_000_000 != 0 {
            return Err(TimeError::NonIntegralSecondDuration);
        }
        i64::try_from(nanoseconds / 1_000_000_000).map_err(|_| TimeError::ArithmeticOverflow)
    }

    /// Return the exact interval length in nanoseconds.
    ///
    /// # Errors
    ///
    /// Returns [`TimeError::ArithmeticOverflow`] if the scaled result exceeds `i128`.
    pub fn duration_nanoseconds(self) -> Result<i128, TimeError> {
        let start = i128::from(self.start.unix_seconds())
            .checked_mul(1_000_000_000)
            .and_then(|value| value.checked_add(i128::from(self.start.nanosecond())))
            .ok_or(TimeError::ArithmeticOverflow)?;
        let end = i128::from(self.end.unix_seconds())
            .checked_mul(1_000_000_000)
            .and_then(|value| value.checked_add(i128::from(self.end.nanosecond())))
            .ok_or(TimeError::ArithmeticOverflow)?;
        end.checked_sub(start).ok_or(TimeError::ArithmeticOverflow)
    }
}

/// Errors produced by deterministic time parsing and calendar evaluation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TimeError {
    /// Input did not match the accepted RFC 3339 or calendar syntax.
    InvalidFormat,
    /// Timestamp omitted its mandatory UTC offset.
    MissingOffset,
    /// A date or time component lies outside its legal range.
    ComponentOutOfRange,
    /// A UTC offset lies outside the supported range.
    OffsetOutOfRange,
    /// RFC 3339 used `-00:00`, which declares that the local offset is unknown.
    UnknownLocalOffset,
    /// A fractional second exceeds the exact nanosecond precision supported by this crate.
    SubsecondPrecisionOutOfRange,
    /// Checked integer arithmetic overflowed.
    ArithmeticOverflow,
    /// An exact duration contains a fractional second.
    NonIntegralSecondDuration,
    /// The selected embedded tzdb version is unavailable.
    UnknownTzdbVersion(String),
    /// The selected timezone is unavailable in the embedded dataset.
    UnknownTimeZone(String),
    /// Committed timezone bytes failed their internal integrity checks.
    InvalidEmbeddedTzdb,
    /// The requested instant lies outside the exact embedded data horizon for a timezone.
    TzdbHorizonExceeded {
        /// Requested timezone name.
        zone: String,
        /// Requested Unix second.
        requested: i64,
        /// Inclusive first supported Unix second, when bounded.
        valid_from: Option<i64>,
        /// Exclusive final supported Unix second, when bounded.
        valid_until: Option<i64>,
    },
    /// A local time falls in a forward-transition gap.
    NonexistentLocalTime,
    /// A repeated local time requires an explicit earlier/later choice.
    AmbiguousLocalTime,
}

impl Display for TimeError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFormat => formatter.write_str("invalid date or timestamp format"),
            Self::MissingOffset => formatter.write_str("timestamp requires an explicit UTC offset"),
            Self::ComponentOutOfRange => formatter.write_str("date or time component out of range"),
            Self::OffsetOutOfRange => formatter.write_str("UTC offset out of range"),
            Self::UnknownLocalOffset => {
                formatter.write_str("timestamp declares an unknown local offset")
            }
            Self::SubsecondPrecisionOutOfRange => {
                formatter.write_str("fractional second exceeds nanosecond precision")
            }
            Self::ArithmeticOverflow => formatter.write_str("time arithmetic overflow"),
            Self::NonIntegralSecondDuration => {
                formatter.write_str("duration is not an integral number of seconds")
            }
            Self::UnknownTzdbVersion(version) => {
                write!(formatter, "unknown tzdb version: {version}")
            }
            Self::UnknownTimeZone(zone) => write!(formatter, "unknown embedded timezone: {zone}"),
            Self::InvalidEmbeddedTzdb => {
                formatter.write_str("embedded timezone database is invalid")
            }
            Self::TzdbHorizonExceeded {
                zone,
                requested,
                valid_from,
                valid_until,
            } => write!(
                formatter,
                "timezone {zone} has no exact data for Unix second {requested}; supported range is {valid_from:?}..{valid_until:?}"
            ),
            Self::NonexistentLocalTime => formatter.write_str("local time does not exist"),
            Self::AmbiguousLocalTime => formatter.write_str("local time is ambiguous"),
        }
    }
}

impl Error for TimeError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Transition {
    at_utc: i64,
    offset_after: i32,
}

struct ZoneData {
    name: &'static str,
    initial_offset: i32,
    valid_from_utc: i64,
    valid_until_utc: i64,
    packed: &'static [u8],
    rules: OnceLock<ZoneRules>,
}

struct ZoneRules {
    transitions: Vec<Transition>,
    offsets: Vec<i32>,
}

impl ZoneData {
    // Decode only the zones used by the policy. Each pack record is exactly 12 bytes.
    fn rules(&self) -> &ZoneRules {
        self.rules.get_or_init(|| {
            let mut offsets = vec![self.initial_offset];
            let transitions = self
                .packed
                .chunks_exact(12)
                .map(|bytes| {
                    let at_utc = i64::from_be_bytes([
                        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6],
                        bytes[7],
                    ]);
                    let offset_after =
                        i32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
                    if !offsets.contains(&offset_after) {
                        offsets.push(offset_after);
                    }
                    Transition {
                        at_utc,
                        offset_after,
                    }
                })
                .collect();
            offsets.sort_unstable();
            ZoneRules {
                transitions,
                offsets,
            }
        })
    }

    fn offset_at(&self, instant: Instant) -> Result<UtcOffset, TimeError> {
        let seconds = instant.unix_seconds();
        ensure_in_horizon(self, seconds)?;
        let transitions = &self.rules().transitions;
        let end = transitions.partition_point(|transition| transition.at_utc <= seconds);
        let offset = transitions[..end]
            .last()
            .map_or(self.initial_offset, |t| t.offset_after);
        UtcOffset::from_seconds(offset)
    }

    fn instant_to_local(&self, instant: Instant) -> Result<LocalDateTime, TimeError> {
        let offset = self.offset_at(instant)?;
        let local_seconds = instant
            .unix_seconds()
            .checked_add(i64::from(offset.seconds()))
            .ok_or(TimeError::ArithmeticOverflow)?;
        epoch_to_date_time(local_seconds, instant.nanosecond())
    }

    fn local_to_instant(
        &self,
        local: LocalDateTime,
        resolution: LocalTimeResolution,
    ) -> Result<Instant, TimeError> {
        let local_seconds = date_time_to_epoch(local)?;
        // Offsets are distinct and ascending. UTC = local - offset,
        // so the first match is the latest instant in a repeated hour.
        let (mut earlier, mut later) = (None, None);
        for &offset_seconds in &self.rules().offsets {
            let unix_seconds = local_seconds
                .checked_sub(i64::from(offset_seconds))
                .ok_or(TimeError::ArithmeticOverflow)?;
            let source_offset = UtcOffset::from_seconds(offset_seconds)?;
            let candidate = Instant::from_unix_timestamp(
                unix_seconds,
                local.time().nanosecond(),
                source_offset,
            )?;
            if self.offset_at(candidate)? == source_offset {
                if later.is_some() {
                    return Err(TimeError::AmbiguousLocalTime);
                }
                later = earlier.replace(candidate);
            }
        }
        match (earlier, later) {
            (None, _) => {
                resolve_nonexistent(self, local_seconds, local.time().nanosecond(), resolution)
            }
            (Some(only), None) => Ok(only),
            (Some(first), Some(last)) => match resolution.ambiguous() {
                AmbiguousTime::Earlier => Ok(first),
                AmbiguousTime::Later => Ok(last),
                AmbiguousTime::Reject => Err(TimeError::AmbiguousLocalTime),
            },
        }
    }
}

struct PackCursor(&'static [u8]);

impl PackCursor {
    fn take(&mut self, length: usize) -> Result<&'static [u8], TimeError> {
        let (bytes, rest) = self
            .0
            .split_at_checked(length)
            .ok_or(TimeError::InvalidEmbeddedTzdb)?;
        self.0 = rest;
        Ok(bytes)
    }

    fn read<const N: usize>(&mut self) -> Result<[u8; N], TimeError> {
        self.take(N)?
            .try_into()
            .map_err(|_| TimeError::InvalidEmbeddedTzdb)
    }

    fn read_string(&mut self) -> Result<&'static str, TimeError> {
        let length = usize::from(u16::from_be_bytes(self.read()?));
        std::str::from_utf8(self.take(length)?).map_err(|_| TimeError::InvalidEmbeddedTzdb)
    }
}

enum ZoneEntry {
    Zone(ZoneData),
    Alias(&'static str),
}

type ZoneIndex = BTreeMap<&'static str, ZoneEntry>;

fn index_pack(pack: &'static [u8]) -> Result<ZoneIndex, TimeError> {
    let mut cursor = PackCursor(pack);
    if cursor.read()? != *b"FSTZDB1\0" {
        return Err(TimeError::InvalidEmbeddedTzdb);
    }
    let mut zones = ZoneIndex::new();
    for _ in 0..u32::from_be_bytes(cursor.read()?) {
        let name = cursor.read_string()?;
        let entry = match cursor.read()? {
            [0] => {
                let initial_offset = i32::from_be_bytes(cursor.read()?);
                let valid_from_utc = i64::from_be_bytes(cursor.read()?);
                let valid_until_utc = i64::from_be_bytes(cursor.read()?);
                if valid_from_utc >= valid_until_utc {
                    return Err(TimeError::InvalidEmbeddedTzdb);
                }
                let length = usize::try_from(u32::from_be_bytes(cursor.read()?))
                    .map_err(|_| TimeError::InvalidEmbeddedTzdb)?
                    .checked_mul(12)
                    .ok_or(TimeError::InvalidEmbeddedTzdb)?;
                ZoneEntry::Zone(ZoneData {
                    name,
                    initial_offset,
                    valid_from_utc,
                    valid_until_utc,
                    packed: cursor.take(length)?,
                    rules: OnceLock::new(),
                })
            }
            [1] => ZoneEntry::Alias(cursor.read_string()?),
            _ => return Err(TimeError::InvalidEmbeddedTzdb),
        };
        zones.insert(name, entry);
    }
    Ok(zones)
}

static TZDATA_2024A: LazyLock<Result<ZoneIndex, TimeError>> =
    LazyLock::new(|| index_pack(include_bytes!("../tzdb/tzdata2024a.bin")));
static TZDATA_2026A: LazyLock<Result<ZoneIndex, TimeError>> =
    LazyLock::new(|| index_pack(include_bytes!("../tzdb/tzdata2026a.bin")));

/// A selected immutable subset of an embedded timezone database release.
///
/// Each zone carries an explicit exact-data horizon. Queries outside that horizon fail rather
/// than extending the last known offset.
#[derive(Clone, Copy)]
pub struct TimeZoneDatabase {
    version: &'static str,
    zones: &'static ZoneIndex,
}

// Cache initialization is not part of a database's identity.
impl PartialEq for TimeZoneDatabase {
    fn eq(&self, other: &Self) -> bool {
        self.version == other.version
    }
}

impl Eq for TimeZoneDatabase {}

impl fmt::Debug for TimeZoneDatabase {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("TimeZoneDatabase")
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

impl TimeZoneDatabase {
    /// Select an embedded timezone database by exact version.
    ///
    /// # Errors
    ///
    /// Returns [`TimeError::UnknownTzdbVersion`] for an unembedded release.
    pub fn load(version: &str) -> Result<Self, TimeError> {
        match version {
            "2024a" => Ok(Self {
                version: "2024a",
                zones: TZDATA_2024A.as_ref().map_err(Clone::clone)?,
            }),
            "2026a" => Ok(Self {
                version: "2026a",
                zones: TZDATA_2026A.as_ref().map_err(Clone::clone)?,
            }),
            _ => Err(TimeError::UnknownTzdbVersion(version.to_owned())),
        }
    }

    /// Return all embedded tzdb versions in deterministic order.
    #[must_use]
    pub const fn embedded_versions() -> &'static [&'static str] {
        &["2024a", "2026a"]
    }

    /// Return the selected release identifier.
    #[must_use]
    pub const fn version(self) -> &'static str {
        self.version
    }

    /// Determine the timezone's offset at an absolute instant.
    ///
    /// # Errors
    ///
    /// Returns a typed error when the zone is absent, the instant is outside its exact-data
    /// horizon, or its stored offset is invalid.
    pub fn offset_at(self, zone: &str, instant: Instant) -> Result<UtcOffset, TimeError> {
        self.zone(zone)?.offset_at(instant)
    }

    /// Convert an absolute instant to a local wall time using the selected tzdb release.
    ///
    /// # Errors
    ///
    /// Returns a typed unknown-zone, component, or checked-arithmetic error.
    pub fn instant_to_local(
        self,
        zone: &str,
        instant: Instant,
    ) -> Result<LocalDateTime, TimeError> {
        self.zone(zone)?.instant_to_local(instant)
    }

    /// Resolve a local wall time to an instant using explicit transition behavior.
    ///
    /// # Errors
    ///
    /// Returns a typed error for unknown zones, invalid local values, transition gaps, rejected
    /// ambiguities, or checked-arithmetic overflow.
    pub fn local_to_instant(
        self,
        zone: &str,
        local: LocalDateTime,
        resolution: LocalTimeResolution,
    ) -> Result<Instant, TimeError> {
        self.zone(zone)?.local_to_instant(local, resolution)
    }

    fn zone(self, mut zone: &str) -> Result<&'static ZoneData, TimeError> {
        for _ in 0..=16 {
            match self.zones.get(zone) {
                Some(ZoneEntry::Zone(data)) => return Ok(data),
                Some(ZoneEntry::Alias(target)) => zone = target,
                None => return Err(TimeError::UnknownTimeZone(zone.to_owned())),
            }
        }
        Err(TimeError::InvalidEmbeddedTzdb)
    }
}

/// W-01 service-day calendar with a policy-defined local start time.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServiceDayCalendar {
    tzdb: TimeZoneDatabase,
    zone: String,
    start_time: LocalTime,
    transition_resolution: LocalTimeResolution,
}

impl ServiceDayCalendar {
    /// Construct a service-day calendar from explicit timezone inputs.
    ///
    /// # Errors
    ///
    /// Returns [`TimeError::UnknownTimeZone`] when the zone is not embedded.
    pub fn new(
        tzdb: TimeZoneDatabase,
        zone: impl Into<String>,
        start_time: LocalTime,
        transition_resolution: LocalTimeResolution,
    ) -> Result<Self, TimeError> {
        let zone = zone.into();
        tzdb.zone(&zone)?;
        Ok(Self {
            tzdb,
            zone,
            start_time,
            transition_resolution,
        })
    }

    /// Resolve the exact half-open service-day interval for a service date.
    ///
    /// # Errors
    ///
    /// Returns a typed calendar, timezone-transition, or checked-arithmetic error.
    pub fn bounds(&self, service_date: LocalDate) -> Result<Interval, TimeError> {
        validate_date(service_date)?;
        let next_date = add_days(service_date, 1)?;
        let zone = self.tzdb.zone(&self.zone)?;
        let start = self.start_of(zone, service_date)?;
        let end = self.start_of(zone, next_date)?;
        Ok(Interval { start, end })
    }

    /// Determine the service date containing an instant.
    ///
    /// # Errors
    ///
    /// Returns a typed timezone or checked-calendar-arithmetic error.
    pub fn service_date_at(&self, instant: Instant) -> Result<LocalDate, TimeError> {
        let zone = self.tzdb.zone(&self.zone)?;
        let local = zone.instant_to_local(instant)?;
        if instant < self.start_of(zone, local.date())? {
            add_days(local.date(), -1)
        } else {
            Ok(local.date())
        }
    }

    fn start_of(&self, zone: &ZoneData, service_date: LocalDate) -> Result<Instant, TimeError> {
        zone.local_to_instant(
            LocalDateTime::new(service_date, self.start_time),
            self.transition_resolution,
        )
    }
}

/// An immutable, deterministically ordered set of policy holiday dates.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct HolidayCalendar {
    dates: BTreeSet<LocalDate>,
}

impl HolidayCalendar {
    /// Construct a calendar, rejecting invalid dates.
    ///
    /// # Errors
    ///
    /// Returns [`TimeError::ComponentOutOfRange`] when any date is invalid.
    pub fn new(dates: impl IntoIterator<Item = LocalDate>) -> Result<Self, TimeError> {
        let mut validated = BTreeSet::new();
        for date in dates {
            validate_date(date)?;
            validated.insert(date);
        }
        Ok(Self { dates: validated })
    }

    /// Return whether the date is declared a holiday.
    #[must_use]
    pub fn contains(&self, date: LocalDate) -> bool {
        self.dates.contains(&date)
    }

    /// Iterate through holiday dates in chronological order.
    #[must_use]
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &LocalDate> {
        self.dates.iter()
    }
}

/// Add calendar months using an explicit missing-day rule.
///
/// # Errors
///
/// Returns a typed component or checked-arithmetic error when the result is unrepresentable.
pub fn add_months(
    date: LocalDate,
    months: i32,
    clamping: MonthClamp,
) -> Result<LocalDate, TimeError> {
    validate_date(date)?;
    let month_index = i64::from(date.year)
        .checked_mul(12)
        .and_then(|value| value.checked_add(i64::from(date.month) - 1))
        .and_then(|value| value.checked_add(i64::from(months)))
        .ok_or(TimeError::ArithmeticOverflow)?;
    let target_year =
        i32::try_from(month_index.div_euclid(12)).map_err(|_| TimeError::ArithmeticOverflow)?;
    let target_month =
        u8::try_from(month_index.rem_euclid(12) + 1).map_err(|_| TimeError::ArithmeticOverflow)?;
    let target_days = days_in_month(target_year, target_month)?;
    if date.day <= target_days {
        return LocalDate::new(target_year, target_month, date.day);
    }
    match clamping {
        MonthClamp::ClampToLastDay => LocalDate::new(target_year, target_month, target_days),
        MonthClamp::OverflowToNext => {
            let first = LocalDate::new(target_year, target_month, 1)?;
            add_days(first, i64::from(date.day) - 1)
        }
    }
}

/// Add calendar years using an explicit leap-day rule.
///
/// # Errors
///
/// Returns a typed component or checked-arithmetic error when the result is unrepresentable.
pub fn add_years(
    date: LocalDate,
    years: i32,
    clamping: MonthClamp,
) -> Result<LocalDate, TimeError> {
    let months = years.checked_mul(12).ok_or(TimeError::ArithmeticOverflow)?;
    add_months(date, months, clamping)
}

fn ensure_in_horizon(zone: &ZoneData, unix_seconds: i64) -> Result<(), TimeError> {
    let before_start = unix_seconds < zone.valid_from_utc;
    let at_or_after_end = unix_seconds >= zone.valid_until_utc;
    if before_start || at_or_after_end {
        Err(TimeError::TzdbHorizonExceeded {
            zone: zone.name.to_owned(),
            requested: unix_seconds,
            valid_from: Some(zone.valid_from_utc),
            valid_until: Some(zone.valid_until_utc),
        })
    } else {
        Ok(())
    }
}

fn resolve_nonexistent(
    zone: &ZoneData,
    local_seconds: i64,
    nanosecond: u32,
    resolution: LocalTimeResolution,
) -> Result<Instant, TimeError> {
    if resolution.nonexistent() == NonexistentTime::Reject {
        return Err(TimeError::NonexistentLocalTime);
    }

    let mut offset_before = zone.initial_offset;
    for transition in &zone.rules().transitions {
        let offset_after = transition.offset_after;
        if offset_after > offset_before {
            let gap_start = transition
                .at_utc
                .checked_add(i64::from(offset_before))
                .ok_or(TimeError::ArithmeticOverflow)?;
            let gap_end = transition
                .at_utc
                .checked_add(i64::from(offset_after))
                .ok_or(TimeError::ArithmeticOverflow)?;
            if (gap_start..gap_end).contains(&local_seconds) {
                let (unix_seconds, selected_offset) = match resolution.nonexistent() {
                    NonexistentTime::Reject => return Err(TimeError::NonexistentLocalTime),
                    NonexistentTime::ShiftForward => (
                        local_seconds
                            .checked_sub(i64::from(offset_before))
                            .ok_or(TimeError::ArithmeticOverflow)?,
                        offset_after,
                    ),
                    NonexistentTime::ShiftBackward => (
                        local_seconds
                            .checked_sub(i64::from(offset_after))
                            .ok_or(TimeError::ArithmeticOverflow)?,
                        offset_before,
                    ),
                };
                ensure_in_horizon(zone, unix_seconds)?;
                return Instant::from_unix_timestamp(
                    unix_seconds,
                    nanosecond,
                    UtcOffset::from_seconds(selected_offset)?,
                );
            }
        }
        offset_before = offset_after;
    }
    Err(TimeError::NonexistentLocalTime)
}

fn parse_date(input: &str) -> Result<LocalDate, TimeError> {
    let bytes = input.as_bytes();
    if bytes.len() != 10
        || bytes.get(4) != Some(&b'-')
        || bytes.get(7) != Some(&b'-')
        || !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit())
    {
        return Err(TimeError::InvalidFormat);
    }
    let year = input
        .get(0..4)
        .ok_or(TimeError::InvalidFormat)?
        .parse::<i32>()
        .map_err(|_| TimeError::InvalidFormat)?;
    let month = parse_two_digits(input.get(5..7))?;
    let day = parse_two_digits(input.get(8..10))?;
    LocalDate::new(year, month, day)
}

fn parse_time_and_offset(input: &str) -> Result<(&str, UtcOffset), TimeError> {
    if let Some(time) = input.strip_suffix('Z') {
        return Ok((time, UtcOffset::from_seconds(0)?));
    }
    let Some(offset_position) = input.len().checked_sub(6) else {
        return Err(TimeError::MissingOffset);
    };
    if !matches!(input.as_bytes().get(offset_position), Some(b'+' | b'-')) {
        return if input.bytes().any(|byte| matches!(byte, b'+' | b'-')) {
            Err(TimeError::InvalidFormat)
        } else {
            Err(TimeError::MissingOffset)
        };
    }
    let (time, offset_text) = input.split_at(offset_position);
    let bytes = offset_text.as_bytes();
    if bytes.len() != 6
        || bytes.get(3) != Some(&b':')
        || !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 0 | 3) || byte.is_ascii_digit())
    {
        return Err(TimeError::InvalidFormat);
    }
    let hours = parse_two_digits(offset_text.get(1..3))?;
    let minutes = parse_two_digits(offset_text.get(4..6))?;
    if hours > 23 || minutes > 59 {
        return Err(TimeError::OffsetOutOfRange);
    }
    if offset_text == "-00:00" {
        return Err(TimeError::UnknownLocalOffset);
    }
    let sign = if offset_text.starts_with('-') { -1 } else { 1 };
    let seconds = sign * (i32::from(hours) * 3_600 + i32::from(minutes) * 60);
    Ok((time, UtcOffset::from_seconds(seconds)?))
}

fn parse_time(input: &str) -> Result<LocalTime, TimeError> {
    let (whole_seconds, fraction) = match input.split_once('.') {
        Some((whole_seconds, fraction)) => (whole_seconds, Some(fraction)),
        None => (input, None),
    };
    let bytes = whole_seconds.as_bytes();
    if bytes.len() != 8
        || bytes.get(2) != Some(&b':')
        || bytes.get(5) != Some(&b':')
        || !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 2 | 5) || byte.is_ascii_digit())
    {
        return Err(TimeError::InvalidFormat);
    }
    let hour = parse_two_digits(whole_seconds.get(0..2))?;
    let minute = parse_two_digits(whole_seconds.get(3..5))?;
    let second = parse_two_digits(whole_seconds.get(6..8))?;
    let nanosecond = match fraction {
        None => 0,
        Some(value) if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) => {
            return Err(TimeError::InvalidFormat);
        }
        Some(value) if value.len() > 9 => {
            return Err(TimeError::SubsecondPrecisionOutOfRange);
        }
        Some(value) => {
            let parsed = value.parse::<u32>().map_err(|_| TimeError::InvalidFormat)?;
            parsed
                * 10_u32.pow(9 - u32::try_from(value.len()).map_err(|_| TimeError::InvalidFormat)?)
        }
    };
    LocalTime::from_hms_nano(hour, minute, second, nanosecond)
}

fn parse_two_digits(component: Option<&str>) -> Result<u8, TimeError> {
    let component = component.ok_or(TimeError::InvalidFormat)?.as_bytes();
    if component.len() != 2 || !component.iter().all(u8::is_ascii_digit) {
        return Err(TimeError::InvalidFormat);
    }
    std::str::from_utf8(component)
        .map_err(|_| TimeError::InvalidFormat)?
        .parse::<u8>()
        .map_err(|_| TimeError::InvalidFormat)
}

fn validate_date(date: LocalDate) -> Result<(), TimeError> {
    let maximum = days_in_month(date.year, date.month)?;
    if date.day == 0 || date.day > maximum {
        Err(TimeError::ComponentOutOfRange)
    } else {
        Ok(())
    }
}

fn days_in_month(year: i32, month: u8) -> Result<u8, TimeError> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Ok(31),
        4 | 6 | 9 | 11 => Ok(30),
        2 if is_leap_year(year) => Ok(29),
        2 => Ok(28),
        _ => Err(TimeError::ComponentOutOfRange),
    }
}

const fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn date_time_to_epoch(value: LocalDateTime) -> Result<i64, TimeError> {
    validate_date(value.date)?;
    LocalTime::new(value.time.hour, value.time.minute, value.time.second)?;
    days_from_civil(value.date.year, value.date.month, value.date.day)
        .checked_mul(SECONDS_PER_DAY)
        .and_then(|seconds| seconds.checked_add(value.time.seconds_since_midnight()))
        .ok_or(TimeError::ArithmeticOverflow)
}

fn epoch_to_date_time(seconds: i64, nanosecond: u32) -> Result<LocalDateTime, TimeError> {
    let days = seconds.div_euclid(SECONDS_PER_DAY);
    let seconds_in_day = seconds.rem_euclid(SECONDS_PER_DAY);
    let date = civil_from_days(days)?;
    let hour = u8::try_from(seconds_in_day / 3_600).map_err(|_| TimeError::ArithmeticOverflow)?;
    let minute =
        u8::try_from((seconds_in_day % 3_600) / 60).map_err(|_| TimeError::ArithmeticOverflow)?;
    let second = u8::try_from(seconds_in_day % 60).map_err(|_| TimeError::ArithmeticOverflow)?;
    Ok(LocalDateTime::new(
        date,
        LocalTime::from_hms_nano(hour, minute, second, nanosecond)?,
    ))
}

fn add_days(date: LocalDate, days: i64) -> Result<LocalDate, TimeError> {
    validate_date(date)?;
    let epoch_day = days_from_civil(date.year, date.month, date.day)
        .checked_add(days)
        .ok_or(TimeError::ArithmeticOverflow)?;
    civil_from_days(epoch_day)
}

// Howard Hinnant's public-domain proleptic Gregorian algorithms, expressed with checked edges.
fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let adjusted_year = i64::from(year) - i64::from(month <= 2);
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    let shifted_month = i64::from(month) + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn civil_from_days(days: i64) -> Result<LocalDate, TimeError> {
    let shifted = days
        .checked_add(719_468)
        .ok_or(TimeError::ArithmeticOverflow)?;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    LocalDate::new(
        i32::try_from(year).map_err(|_| TimeError::ArithmeticOverflow)?,
        u8::try_from(month).map_err(|_| TimeError::ArithmeticOverflow)?,
        u8::try_from(day).map_err(|_| TimeError::ArithmeticOverflow)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_offset_less_timestamp() {
        assert_eq!(
            Instant::parse_rfc3339("2026-07-17T12:00:00"),
            Err(TimeError::MissingOffset)
        );
    }

    #[test]
    fn parses_equivalent_explicit_offsets_to_same_instant() {
        let utc = Instant::parse_rfc3339("2026-07-17T09:00:00Z")
            .unwrap_or_else(|error| panic!("valid UTC timestamp: {error}"));
        let eastern = Instant::parse_rfc3339("2026-07-17T12:00:00+03:00")
            .unwrap_or_else(|error| panic!("valid offset timestamp: {error}"));
        assert_eq!(utc, eastern);
        assert_eq!(utc.cmp(&eastern), Ordering::Equal);
        assert_ne!(utc.source_offset(), eastern.source_offset());
    }

    #[test]
    fn parses_fractional_seconds_exactly() -> Result<(), TimeError> {
        let short = Instant::parse_rfc3339("2026-07-17T09:00:00.1Z")?;
        let padded = Instant::parse_rfc3339("2026-07-17T09:00:00.100000000Z")?;
        let later = Instant::parse_rfc3339("2026-07-17T09:00:00.100000001Z")?;
        assert_eq!(short.nanosecond(), 100_000_000);
        assert_eq!(short, padded);
        assert!(short < later);
        assert_eq!(
            TimeZoneDatabase::load("2026a")?
                .instant_to_local("Etc/UTC", short)?
                .time()
                .nanosecond(),
            100_000_000
        );
        assert_eq!(
            Instant::parse_rfc3339("2026-07-17T09:00:00.1000000000Z"),
            Err(TimeError::SubsecondPrecisionOutOfRange)
        );
        Ok(())
    }

    #[test]
    fn rejects_noncanonical_rfc3339_shapes_and_offsets() {
        for malformed in [
            "2026-7-17T09:00:00Z",
            "2026-07-7T09:00:00Z",
            "2026-07-17T9:00:00Z",
            "2026-07-17T09:0:00Z",
            "2026-07-17T09:00:0Z",
            "2026-07-17T09:00:00.Z",
            "2026-07-17T09:00:00+-1:00",
            "2026-07-17T09:00:00+00:-1",
            "2026-07-17T09:00:00+1:00",
        ] {
            assert_eq!(
                Instant::parse_rfc3339(malformed),
                Err(TimeError::InvalidFormat),
                "{malformed}"
            );
        }
        assert_eq!(
            Instant::parse_rfc3339("2026-07-17T09:00:00+24:00"),
            Err(TimeError::OffsetOutOfRange)
        );
        assert_eq!(
            Instant::parse_rfc3339("2026-07-17T09:00:00-00:00"),
            Err(TimeError::UnknownLocalOffset)
        );
    }

    #[test]
    fn service_days_keep_dst_lengths() -> Result<(), TimeError> {
        let calendar = ServiceDayCalendar::new(
            TimeZoneDatabase::load("2026a")?,
            "Europe/Helsinki",
            LocalTime::MIDNIGHT,
            LocalTimeResolution::REJECT,
        )?;
        let spring = calendar.bounds(LocalDate::new(2026, 3, 29)?)?;
        let autumn = calendar.bounds(LocalDate::new(2026, 10, 25)?)?;
        assert_eq!(spring.duration_seconds()?, 23 * 3_600);
        assert_eq!(autumn.duration_seconds()?, 25 * 3_600);
        Ok(())
    }

    #[test]
    fn month_end_clamping_is_explicit() -> Result<(), TimeError> {
        let january_31 = LocalDate::new(2026, 1, 31)?;
        assert_eq!(
            add_months(january_31, 1, MonthClamp::ClampToLastDay)?,
            LocalDate::new(2026, 2, 28)?
        );
        assert_eq!(
            add_months(january_31, 1, MonthClamp::OverflowToNext)?,
            LocalDate::new(2026, 3, 3)?
        );
        Ok(())
    }

    #[test]
    fn leap_day_year_arithmetic_is_explicit() -> Result<(), TimeError> {
        let leap_day = LocalDate::new(2024, 2, 29)?;
        assert_eq!(
            add_years(leap_day, 1, MonthClamp::ClampToLastDay)?,
            LocalDate::new(2025, 2, 28)?
        );
        assert_eq!(
            add_years(leap_day, 1, MonthClamp::OverflowToNext)?,
            LocalDate::new(2025, 3, 1)?
        );
        Ok(())
    }

    #[test]
    fn selected_tzdb_version_changes_historical_boundary() -> Result<(), TimeError> {
        // Paraguay adopted permanent UTC-03 after tzdata 2024a was published. In 2024a the
        // compiled rules still move Asuncion back to UTC-04 on 2025-03-23; 2026a records the
        // enacted rule and remains at UTC-03.
        let local = LocalDateTime::new(LocalDate::new(2025, 3, 24)?, LocalTime::MIDNIGHT);
        let old = TimeZoneDatabase::load("2024a")?.local_to_instant(
            "America/Asuncion",
            local,
            LocalTimeResolution::REJECT,
        )?;
        let revised = TimeZoneDatabase::load("2026a")?.local_to_instant(
            "America/Asuncion",
            local,
            LocalTimeResolution::REJECT,
        )?;
        assert_eq!(old.unix_seconds() - revised.unix_seconds(), 3_600);
        Ok(())
    }

    #[test]
    fn holiday_calendar_is_ordered_and_deduplicated() -> Result<(), TimeError> {
        let first = LocalDate::new(2026, 1, 1)?;
        let second = LocalDate::new(2026, 12, 25)?;
        let calendar = HolidayCalendar::new([second, first, first])?;
        assert_eq!(
            calendar.iter().copied().collect::<Vec<_>>(),
            vec![first, second]
        );
        Ok(())
    }

    #[test]
    fn repeated_local_time_requires_resolution() -> Result<(), TimeError> {
        let tzdb = TimeZoneDatabase::load("2026a")?;
        let repeated = LocalDateTime::new(LocalDate::new(2026, 10, 25)?, LocalTime::new(3, 30, 0)?);
        assert_eq!(
            tzdb.local_to_instant("Europe/Helsinki", repeated, LocalTimeResolution::REJECT),
            Err(TimeError::AmbiguousLocalTime)
        );
        let earlier = tzdb.local_to_instant(
            "Europe/Helsinki",
            repeated,
            LocalTimeResolution::new(AmbiguousTime::Earlier, NonexistentTime::Reject),
        )?;
        let later = tzdb.local_to_instant(
            "Europe/Helsinki",
            repeated,
            LocalTimeResolution::new(AmbiguousTime::Later, NonexistentTime::Reject),
        )?;
        assert_eq!(later.unix_seconds() - earlier.unix_seconds(), 3_600);
        Ok(())
    }

    #[test]
    fn service_day_anchor_resolution_is_explicit() -> Result<(), TimeError> {
        let tzdb = TimeZoneDatabase::load("2026a")?;
        let skipped_start = LocalTime::new(3, 30, 0)?;
        let service_date = LocalDate::new(2026, 3, 29)?;
        let rejecting = ServiceDayCalendar::new(
            tzdb,
            "Europe/Helsinki",
            skipped_start,
            LocalTimeResolution::REJECT,
        )?;
        assert_eq!(
            rejecting.bounds(service_date),
            Err(TimeError::NonexistentLocalTime)
        );

        let forward_calendar = ServiceDayCalendar::new(
            tzdb,
            "Europe/Helsinki",
            skipped_start,
            LocalTimeResolution::new(AmbiguousTime::Reject, NonexistentTime::ShiftForward),
        )?;
        let forward = forward_calendar.bounds(service_date)?;
        let backward_calendar = ServiceDayCalendar::new(
            tzdb,
            "Europe/Helsinki",
            skipped_start,
            LocalTimeResolution::new(AmbiguousTime::Reject, NonexistentTime::ShiftBackward),
        )?;
        let backward = backward_calendar.bounds(service_date)?;
        assert_eq!(
            forward.start.unix_seconds() - backward.start.unix_seconds(),
            3_600
        );
        let inside_backward_only = Instant::parse_rfc3339("2026-03-29T00:45:00Z")?;
        assert_eq!(
            backward_calendar.service_date_at(inside_backward_only)?,
            service_date
        );
        assert_eq!(
            forward_calendar.service_date_at(inside_backward_only)?,
            LocalDate::new(2026, 3, 28)?
        );

        let repeated_date = LocalDate::new(2026, 10, 25)?;
        let earlier_calendar = ServiceDayCalendar::new(
            tzdb,
            "Europe/Helsinki",
            skipped_start,
            LocalTimeResolution::new(AmbiguousTime::Earlier, NonexistentTime::Reject),
        )?;
        let earlier = earlier_calendar.bounds(repeated_date)?;
        let later_calendar = ServiceDayCalendar::new(
            tzdb,
            "Europe/Helsinki",
            skipped_start,
            LocalTimeResolution::new(AmbiguousTime::Later, NonexistentTime::Reject),
        )?;
        let later = later_calendar.bounds(repeated_date)?;
        assert_eq!(
            later.start.unix_seconds() - earlier.start.unix_seconds(),
            3_600
        );
        let inside_earlier_only = Instant::parse_rfc3339("2026-10-25T00:45:00Z")?;
        assert_eq!(
            earlier_calendar.service_date_at(inside_earlier_only)?,
            repeated_date
        );
        assert_eq!(
            later_calendar.service_date_at(inside_earlier_only)?,
            LocalDate::new(2026, 10, 24)?
        );
        Ok(())
    }

    #[test]
    fn embedded_transitions_take_effect_at_the_exact_second() -> Result<(), TimeError> {
        for &version in TimeZoneDatabase::embedded_versions() {
            let db = TimeZoneDatabase::load(version)?;
            for name in db.zones.keys() {
                let zone = db.zone(name)?;
                if zone.name != *name {
                    continue;
                }
                let mut previous = zone.initial_offset;
                for change in &zone.rules().transitions {
                    let at = |second| {
                        Instant::from_unix_timestamp(second, 0, UtcOffset::from_seconds(0)?)
                    };
                    if change.at_utc > zone.valid_from_utc {
                        assert_eq!(zone.offset_at(at(change.at_utc - 1)?)?.seconds(), previous);
                    }
                    assert_eq!(
                        zone.offset_at(at(change.at_utc)?)?.seconds(),
                        change.offset_after
                    );
                    previous = change.offset_after;
                }
            }
        }
        Ok(())
    }

    #[test]
    fn bounded_zone_fails_outside_exact_embedded_horizon() -> Result<(), TimeError> {
        let tzdb = TimeZoneDatabase::load("2026a")?;
        let supported = Instant::parse_rfc3339("2028-07-01T00:00:00Z")?;
        assert_eq!(
            tzdb.offset_at("Europe/Helsinki", supported)?,
            UtcOffset::from_seconds(10_800)?
        );

        let outside = Instant::parse_rfc3339("2101-01-01T00:00:00Z")?;
        assert!(matches!(
            tzdb.offset_at("Europe/Helsinki", outside),
            Err(TimeError::TzdbHorizonExceeded { .. })
        ));
        assert!(matches!(
            tzdb.offset_at("Etc/UTC", outside),
            Err(TimeError::TzdbHorizonExceeded { .. })
        ));
        Ok(())
    }

    #[test]
    fn embedded_release_contains_world_policy_zones_and_links() -> Result<(), TimeError> {
        let tzdb = TimeZoneDatabase::load("2026a")?;
        let instant = Instant::parse_rfc3339("2026-07-17T12:00:00Z")?;
        for zone in [
            "Africa/Johannesburg",
            "America/New_York",
            "Asia/Singapore",
            "Australia/Sydney",
            "Europe/Amsterdam",
            "Europe/Berlin",
            "Europe/Helsinki",
            "Europe/London",
            "Pacific/Auckland",
            "US/Eastern",
        ] {
            tzdb.offset_at(zone, instant)?;
        }
        assert_eq!(
            tzdb.offset_at("US/Eastern", instant)?,
            tzdb.offset_at("America/New_York", instant)?
        );
        assert_eq!(
            tzdb.offset_at("Mars/Olympus_Mons", instant),
            Err(TimeError::UnknownTimeZone("Mars/Olympus_Mons".to_owned()))
        );
        Ok(())
    }

    #[test]
    fn fractional_interval_duration_never_rounds() -> Result<(), TimeError> {
        let start = Instant::parse_rfc3339("2026-07-17T09:00:00.900Z")?;
        let end = Instant::parse_rfc3339("2026-07-17T09:00:01.100Z")?;
        let interval = Interval { start, end };
        assert_eq!(interval.duration_nanoseconds()?, 200_000_000);
        assert_eq!(
            interval.duration_seconds(),
            Err(TimeError::NonIntegralSecondDuration)
        );
        Ok(())
    }

    #[test]
    fn validated_calendar_components_have_read_only_accessors() -> Result<(), TimeError> {
        let date = LocalDate::new(2026, 7, 17)?;
        let time = LocalTime::from_hms_nano(12, 34, 56, 789)?;
        let local = LocalDateTime::new(date, time);
        assert_eq!((date.year(), date.month(), date.day()), (2026, 7, 17));
        assert_eq!(
            (time.hour(), time.minute(), time.second(), time.nanosecond()),
            (12, 34, 56, 789)
        );
        assert_eq!((local.date(), local.time()), (date, time));
        Ok(())
    }
}
