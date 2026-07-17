//! Deterministic time and calendar primitives for W-01..W-12.
//!
//! This pure kernel crate uses only explicit instants and embedded, versioned timezone data. It
//! performs no I/O, never reads the OS timezone database, and obtains no implicit current time.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::error::Error;
use std::fmt::{self, Display, Formatter};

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
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Instant {
    unix_seconds: i64,
    source_offset: UtcOffset,
}

impl Instant {
    /// Construct an instant from Unix seconds and the offset carried by the input.
    #[must_use]
    pub const fn from_unix_seconds(unix_seconds: i64, source_offset: UtcOffset) -> Self {
        Self {
            unix_seconds,
            source_offset,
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
        let local_seconds = date_time_to_epoch(LocalDateTime { date, time })?;
        let unix_seconds = local_seconds
            .checked_sub(i64::from(offset.seconds()))
            .ok_or(TimeError::ArithmeticOverflow)?;
        Ok(Self::from_unix_seconds(unix_seconds, offset))
    }

    /// Return seconds since the Unix epoch.
    #[must_use]
    pub const fn unix_seconds(self) -> i64 {
        self.unix_seconds
    }

    /// Return the offset explicitly carried by the parsed source timestamp.
    #[must_use]
    pub const fn source_offset(self) -> UtcOffset {
        self.source_offset
    }
}

/// A Gregorian calendar date.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct LocalDate {
    /// Proleptic Gregorian year.
    pub year: i32,
    /// Month in `1..=12`.
    pub month: u8,
    /// Day in `1..=31`, validated against the month and year.
    pub day: u8,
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
}

/// A wall-clock time with one-second precision.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct LocalTime {
    /// Hour in `0..=23`.
    pub hour: u8,
    /// Minute in `0..=59`.
    pub minute: u8,
    /// Second in `0..=59`.
    pub second: u8,
}

impl LocalTime {
    /// Construct a validated local time. Leap seconds are rejected.
    ///
    /// # Errors
    ///
    /// Returns [`TimeError::ComponentOutOfRange`] when any component is invalid.
    pub fn new(hour: u8, minute: u8, second: u8) -> Result<Self, TimeError> {
        if hour < 24 && minute < 60 && second < 60 {
            Ok(Self {
                hour,
                minute,
                second,
            })
        } else {
            Err(TimeError::ComponentOutOfRange)
        }
    }

    fn seconds_since_midnight(self) -> i64 {
        i64::from(self.hour) * 3_600 + i64::from(self.minute) * 60 + i64::from(self.second)
    }
}

/// A local date and time without an implied timezone or offset.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct LocalDateTime {
    /// Calendar date.
    pub date: LocalDate,
    /// Wall-clock time.
    pub time: LocalTime,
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
    /// Returns [`TimeError::ArithmeticOverflow`] if subtraction exceeds `i64`.
    pub fn duration_seconds(self) -> Result<i64, TimeError> {
        self.end
            .unix_seconds()
            .checked_sub(self.start.unix_seconds())
            .ok_or(TimeError::ArithmeticOverflow)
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
    /// Checked integer arithmetic overflowed.
    ArithmeticOverflow,
    /// The selected embedded tzdb version is unavailable.
    UnknownTzdbVersion(String),
    /// The selected timezone is unavailable in the embedded dataset.
    UnknownTimeZone(String),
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
            Self::ArithmeticOverflow => formatter.write_str("time arithmetic overflow"),
            Self::UnknownTzdbVersion(version) => {
                write!(formatter, "unknown tzdb version: {version}")
            }
            Self::UnknownTimeZone(zone) => write!(formatter, "unknown embedded timezone: {zone}"),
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ZoneData {
    name: &'static str,
    initial_offset: i32,
    transitions: &'static [Transition],
}

const HELSINKI_TRANSITIONS: &[Transition] = &[
    Transition {
        at_utc: 1_711_846_800,
        offset_after: 10_800,
    },
    Transition {
        at_utc: 1_729_990_800,
        offset_after: 7_200,
    },
    Transition {
        at_utc: 1_743_296_400,
        offset_after: 10_800,
    },
    Transition {
        at_utc: 1_761_440_400,
        offset_after: 7_200,
    },
    Transition {
        at_utc: 1_774_746_000,
        offset_after: 10_800,
    },
    Transition {
        at_utc: 1_792_890_000,
        offset_after: 7_200,
    },
    Transition {
        at_utc: 1_806_195_600,
        offset_after: 10_800,
    },
    Transition {
        at_utc: 1_824_944_400,
        offset_after: 7_200,
    },
];

const VERSIONED_2024_TRANSITIONS: &[Transition] = &[];
const VERSIONED_2026_TRANSITIONS: &[Transition] = &[Transition {
    at_utc: 946_684_800,
    offset_after: 7_200,
}];

const ZONES_2024A: &[ZoneData] = &[
    ZoneData {
        name: "Etc/UTC",
        initial_offset: 0,
        transitions: &[],
    },
    ZoneData {
        name: "Europe/Helsinki",
        initial_offset: 7_200,
        transitions: HELSINKI_TRANSITIONS,
    },
    ZoneData {
        name: "Test/Versioned",
        initial_offset: 3_600,
        transitions: VERSIONED_2024_TRANSITIONS,
    },
];

const ZONES_2026A: &[ZoneData] = &[
    ZoneData {
        name: "Etc/UTC",
        initial_offset: 0,
        transitions: &[],
    },
    ZoneData {
        name: "Europe/Helsinki",
        initial_offset: 7_200,
        transitions: HELSINKI_TRANSITIONS,
    },
    ZoneData {
        name: "Test/Versioned",
        initial_offset: 3_600,
        transitions: VERSIONED_2026_TRANSITIONS,
    },
];

/// A selected immutable embedded timezone database release.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TimeZoneDatabase {
    version: &'static str,
    zones: &'static [ZoneData],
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
                zones: ZONES_2024A,
            }),
            "2026a" => Ok(Self {
                version: "2026a",
                zones: ZONES_2026A,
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
    /// Returns a typed error when the zone is absent or its stored offset is invalid.
    pub fn offset_at(self, zone: &str, instant: Instant) -> Result<UtcOffset, TimeError> {
        let data = self.zone(zone)?;
        let mut offset = data.initial_offset;
        for transition in data.transitions {
            if instant.unix_seconds() < transition.at_utc {
                break;
            }
            offset = transition.offset_after;
        }
        UtcOffset::from_seconds(offset)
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
        let offset = self.offset_at(zone, instant)?;
        let local_seconds = instant
            .unix_seconds()
            .checked_add(i64::from(offset.seconds()))
            .ok_or(TimeError::ArithmeticOverflow)?;
        epoch_to_date_time(local_seconds)
    }

    /// Resolve a local wall time to an instant, explicitly handling repeated times.
    ///
    /// # Errors
    ///
    /// Returns a typed error for unknown zones, invalid local values, transition gaps, rejected
    /// ambiguities, or checked-arithmetic overflow.
    pub fn local_to_instant(
        self,
        zone: &str,
        local: LocalDateTime,
        ambiguous: AmbiguousTime,
    ) -> Result<Instant, TimeError> {
        let data = self.zone(zone)?;
        let local_seconds = date_time_to_epoch(local)?;
        let offsets = possible_offsets(data);
        let mut matches = Vec::new();
        for offset_seconds in offsets {
            let unix_seconds = local_seconds
                .checked_sub(i64::from(offset_seconds))
                .ok_or(TimeError::ArithmeticOverflow)?;
            let source_offset = UtcOffset::from_seconds(offset_seconds)?;
            let candidate = Instant::from_unix_seconds(unix_seconds, source_offset);
            if self.offset_at(zone, candidate)? == source_offset {
                matches.push(candidate);
            }
        }
        matches.sort_unstable();
        match matches.as_slice() {
            [] => Err(TimeError::NonexistentLocalTime),
            [instant] => Ok(*instant),
            [earlier, later] => match ambiguous {
                AmbiguousTime::Earlier => Ok(*earlier),
                AmbiguousTime::Later => Ok(*later),
                AmbiguousTime::Reject => Err(TimeError::AmbiguousLocalTime),
            },
            _ => Err(TimeError::AmbiguousLocalTime),
        }
    }

    fn zone(self, zone: &str) -> Result<&'static ZoneData, TimeError> {
        self.zones
            .iter()
            .find(|candidate| candidate.name == zone)
            .ok_or_else(|| TimeError::UnknownTimeZone(zone.to_owned()))
    }
}

/// W-01 service-day calendar with a policy-defined local start time.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServiceDayCalendar {
    tzdb: TimeZoneDatabase,
    zone: String,
    start_time: LocalTime,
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
    ) -> Result<Self, TimeError> {
        let zone = zone.into();
        tzdb.zone(&zone)?;
        Ok(Self {
            tzdb,
            zone,
            start_time,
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
        let start = self.tzdb.local_to_instant(
            &self.zone,
            LocalDateTime {
                date: service_date,
                time: self.start_time,
            },
            AmbiguousTime::Earlier,
        )?;
        let end = self.tzdb.local_to_instant(
            &self.zone,
            LocalDateTime {
                date: next_date,
                time: self.start_time,
            },
            AmbiguousTime::Earlier,
        )?;
        Ok(Interval { start, end })
    }

    /// Determine the service date containing an instant.
    ///
    /// # Errors
    ///
    /// Returns a typed timezone or checked-calendar-arithmetic error.
    pub fn service_date_at(&self, instant: Instant) -> Result<LocalDate, TimeError> {
        let local = self.tzdb.instant_to_local(&self.zone, instant)?;
        if local.time < self.start_time {
            add_days(local.date, -1)
        } else {
            Ok(local.date)
        }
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

fn possible_offsets(zone: &ZoneData) -> Vec<i32> {
    let mut offsets = vec![zone.initial_offset];
    for transition in zone.transitions {
        if !offsets.contains(&transition.offset_after) {
            offsets.push(transition.offset_after);
        }
    }
    offsets.sort_unstable();
    offsets
}

fn parse_date(input: &str) -> Result<LocalDate, TimeError> {
    let mut components = input.split('-');
    let year = parse_component::<i32>(components.next())?;
    let month = parse_component::<u8>(components.next())?;
    let day = parse_component::<u8>(components.next())?;
    if components.next().is_some() {
        return Err(TimeError::InvalidFormat);
    }
    LocalDate::new(year, month, day)
}

fn parse_time_and_offset(input: &str) -> Result<(&str, UtcOffset), TimeError> {
    if let Some(time) = input.strip_suffix('Z') {
        return Ok((time, UtcOffset::from_seconds(0)?));
    }
    let offset_position = input
        .char_indices()
        .skip(1)
        .find_map(|(index, character)| matches!(character, '+' | '-').then_some(index))
        .ok_or(TimeError::MissingOffset)?;
    let (time, offset_text) = input.split_at(offset_position);
    let sign = if offset_text.starts_with('-') { -1 } else { 1 };
    let unsigned = offset_text
        .strip_prefix(['+', '-'])
        .ok_or(TimeError::InvalidFormat)?;
    let (hour_text, minute_text) = unsigned.split_once(':').ok_or(TimeError::InvalidFormat)?;
    let hours = hour_text
        .parse::<i32>()
        .map_err(|_| TimeError::InvalidFormat)?;
    let minutes = minute_text
        .parse::<i32>()
        .map_err(|_| TimeError::InvalidFormat)?;
    if hours > 23 || minutes > 59 || hour_text.len() != 2 || minute_text.len() != 2 {
        return Err(TimeError::OffsetOutOfRange);
    }
    let seconds = sign * (hours * 3_600 + minutes * 60);
    Ok((time, UtcOffset::from_seconds(seconds)?))
}

fn parse_time(input: &str) -> Result<LocalTime, TimeError> {
    let mut components = input.split(':');
    let hour = parse_component::<u8>(components.next())?;
    let minute = parse_component::<u8>(components.next())?;
    let second_text = components.next().ok_or(TimeError::InvalidFormat)?;
    if components.next().is_some() || second_text.contains('.') {
        return Err(TimeError::InvalidFormat);
    }
    let second = second_text
        .parse::<u8>()
        .map_err(|_| TimeError::InvalidFormat)?;
    LocalTime::new(hour, minute, second)
}

fn parse_component<T>(component: Option<&str>) -> Result<T, TimeError>
where
    T: std::str::FromStr,
{
    component
        .ok_or(TimeError::InvalidFormat)?
        .parse::<T>()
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

fn epoch_to_date_time(seconds: i64) -> Result<LocalDateTime, TimeError> {
    let days = seconds.div_euclid(SECONDS_PER_DAY);
    let seconds_in_day = seconds.rem_euclid(SECONDS_PER_DAY);
    let date = civil_from_days(days)?;
    let hour = u8::try_from(seconds_in_day / 3_600).map_err(|_| TimeError::ArithmeticOverflow)?;
    let minute =
        u8::try_from((seconds_in_day % 3_600) / 60).map_err(|_| TimeError::ArithmeticOverflow)?;
    let second = u8::try_from(seconds_in_day % 60).map_err(|_| TimeError::ArithmeticOverflow)?;
    Ok(LocalDateTime {
        date,
        time: LocalTime::new(hour, minute, second)?,
    })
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

    const MIDNIGHT: LocalTime = LocalTime {
        hour: 0,
        minute: 0,
        second: 0,
    };

    #[test]
    fn rejects_offset_less_timestamp() {
        assert_eq!(
            Instant::parse_rfc3339("2026-07-17T12:00:00"),
            Err(TimeError::MissingOffset)
        );
    }

    #[test]
    fn parses_equivalent_explicit_offsets_to_same_instant() {
        let utc = Instant::parse_rfc3339("2026-07-17T09:00:00Z");
        let eastern = Instant::parse_rfc3339("2026-07-17T12:00:00+03:00");
        assert_eq!(
            utc.map(Instant::unix_seconds),
            eastern.map(Instant::unix_seconds)
        );
    }

    #[test]
    fn service_days_keep_dst_lengths() -> Result<(), TimeError> {
        let calendar = ServiceDayCalendar::new(
            TimeZoneDatabase::load("2026a")?,
            "Europe/Helsinki",
            MIDNIGHT,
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
        let local = LocalDateTime {
            date: LocalDate::new(2001, 1, 1)?,
            time: MIDNIGHT,
        };
        let old = TimeZoneDatabase::load("2024a")?.local_to_instant(
            "Test/Versioned",
            local,
            AmbiguousTime::Reject,
        )?;
        let revised = TimeZoneDatabase::load("2026a")?.local_to_instant(
            "Test/Versioned",
            local,
            AmbiguousTime::Reject,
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
        let repeated = LocalDateTime {
            date: LocalDate::new(2026, 10, 25)?,
            time: LocalTime::new(3, 30, 0)?,
        };
        assert_eq!(
            tzdb.local_to_instant("Europe/Helsinki", repeated, AmbiguousTime::Reject),
            Err(TimeError::AmbiguousLocalTime)
        );
        let earlier = tzdb.local_to_instant("Europe/Helsinki", repeated, AmbiguousTime::Earlier)?;
        let later = tzdb.local_to_instant("Europe/Helsinki", repeated, AmbiguousTime::Later)?;
        assert_eq!(later.unix_seconds() - earlier.unix_seconds(), 3_600);
        Ok(())
    }
}
